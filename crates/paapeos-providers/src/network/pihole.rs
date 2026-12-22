//! A DNS filter served by Pi-hole 6, through the REST API of its FTL
//! engine under `/api`.
//!
//! Written from the API's OpenAPI description in the FTL repository
//! (`src/api/docs/content/specs/*.yaml`, API 6.0 as shipped with FTL v6.9)
//! and docs.pi-hole.net/api, and tried against Pi-hole 2026.12.0 (FTL
//! v6.9.1):
//!
//! - `POST /api/auth` `{password}` answers `session.sid`, sent back as
//!   `X-FTL-SID`; `DELETE /api/auth` ends the session. Sessions are a
//!   limited resource (16 seats by default), so each operation signs in
//!   and out, and one signs in at a time: a fourth password being checked
//!   within a second answers 429. Without `token_file` (a Pi-hole without a password) no
//!   session is needed. An application password works as the password;
//!   changing lists and records with one needs `webserver.api.app_sudo`.
//! - `GET /api/dns/blocking` (`blocking`, `timer` in seconds) and
//!   `POST /api/dns/blocking` `{blocking, timer}`;
//! - `GET /api/stats/summary` (`queries.total`, `queries.blocked`) and
//!   `GET /api/stats/top_domains?blocked=true&count=N`;
//! - local records are the `dns.hosts` setting, items `"IP NAME"`: read
//!   with `GET /api/config/dns/hosts`, changed with `PUT` and `DELETE`
//!   `/api/config/dns/hosts/{item}`;
//! - `GET /api/domains` and `POST /api/domains/{allow|deny}/exact`,
//!   `DELETE /api/domains/{allow|deny}/exact/{name}`;
//! - `GET /api/config/dhcp/active` and `GET /api/dhcp/leases`;
//!   `GET /api/queries` for the opt-in query log.

use super::send;
use crate::http::{base, expect, json, secret, text};
use async_trait::async_trait;
use paapeos_core::network::{
    DnsFilter, FilterStatus, Lease, ListKind, LocalRecord, NameCount, NameRule, Protection,
    QueryEntry,
};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::{Client, Method, RequestBuilder, Url};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::Mutex;

const PROVIDER: &str = "pihole";
const SID_HEADER: &str = "X-FTL-SID";

/// A Pi-hole 6 server.
pub struct PiHole {
    client: Client,
    url: String,
    password_file: Option<PathBuf>,
    /// One sign-in at a time: Pi-hole counts the passwords it is checking,
    /// right ones too until they are checked, and refuses the fourth.
    signing_in: Mutex<()>,
}

/// A signed-in session, or none when the server has no password.
struct Session(Option<String>);

impl PiHole {
    /// A server at `url`; `password_file` holds its password or an
    /// application password.
    pub fn new(client: Client, url: &str, password_file: Option<PathBuf>) -> PiHole {
        PiHole {
            client,
            url: base(url),
            password_file,
            signing_in: Mutex::new(()),
        }
    }

    async fn sign_in(&self) -> ProviderResult<Session> {
        let Some(file) = &self.password_file else {
            return Ok(Session(None));
        };
        let password = secret(file, "Pi-hole password").await?;
        let _one = self.signing_in.lock().await;
        let body = json(
            self.client
                .post(format!("{}/api/auth", self.url))
                .json(&json!({ "password": password })),
            PROVIDER,
        )
        .await?;
        match body.pointer("/session/valid").and_then(Value::as_bool) {
            Some(true) => Ok(Session(text(&body, "/session/sid"))),
            _ => Err(ProviderError::Unauthorized(format!(
                "{PROVIDER}: the password was refused"
            ))),
        }
    }

    async fn sign_out(&self, session: Session) {
        if let Some(sid) = session.0 {
            // Best effort: an unused session expires by itself.
            let _ = self
                .client
                .delete(format!("{}/api/auth", self.url))
                .header(SID_HEADER, sid)
                .send()
                .await;
        }
    }

    fn request(&self, session: &Session, method: Method, url: Url) -> RequestBuilder {
        let request = self.client.request(method, url);
        match &session.0 {
            Some(sid) => request.header(SID_HEADER, sid),
            None => request,
        }
    }

    /// `/api` followed by `segments`, each percent-encoded as one segment.
    fn url(&self, segments: &[&str], query: &[(&str, &str)]) -> ProviderResult<Url> {
        let mut url = Url::parse(&format!("{}/api", self.url))
            .map_err(|_| ProviderError::Invalid(format!("{PROVIDER}: invalid url")))?;
        url.path_segments_mut()
            .map_err(|()| ProviderError::Invalid(format!("{PROVIDER}: invalid url")))?
            .extend(segments);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(url)
    }

    async fn get(
        &self,
        session: &Session,
        segments: &[&str],
        query: &[(&str, &str)],
    ) -> ProviderResult<Value> {
        let url = self.url(segments, query)?;
        json(self.request(session, Method::GET, url), PROVIDER).await
    }

    /// Signs in, runs `work`, signs out whatever happened.
    async fn session<T, F, Fut>(&self, work: F) -> ProviderResult<T>
    where
        F: FnOnce(Session) -> Fut,
        Fut: std::future::Future<Output = (Session, ProviderResult<T>)>,
    {
        let session = self.sign_in().await?;
        let (session, result) = work(session).await;
        self.sign_out(session).await;
        result
    }
}

fn invalid(what: &str) -> ProviderError {
    ProviderError::Invalid(format!("{PROVIDER}: unexpected response, no {what}"))
}

/// Reads `GET /api/dns/blocking` and `GET /api/stats/summary`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when a field the API always sends is missing.
pub fn parse_status(blocking: &Value, summary: &Value) -> ProviderResult<FilterStatus> {
    let state = text(blocking, "/blocking").ok_or_else(|| invalid("blocking"))?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let timer = blocking
        .get("timer")
        .and_then(Value::as_f64)
        .map(|seconds| seconds.max(0.0).ceil() as u64);
    let (protection, resumes_in_seconds) = match (state.as_str(), timer) {
        ("enabled", _) => (Protection::On, None),
        ("disabled", Some(seconds)) => (Protection::Paused, Some(seconds)),
        ("disabled", None) => (Protection::Off, None),
        _ => (Protection::Unknown, None),
    };
    let count = |pointer: &str| {
        summary
            .pointer(pointer)
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid(pointer))
    };
    Ok(FilterStatus {
        protection,
        resumes_in_seconds,
        queries: count("/queries/total")?,
        blocked: count("/queries/blocked")?,
    })
}

/// Reads `GET /api/stats/top_domains`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when `domains` is missing.
pub fn parse_top_domains(body: &Value) -> ProviderResult<Vec<NameCount>> {
    Ok(expect(body.get("domains"), PROVIDER, "domains")?
        .iter()
        .filter_map(|item| {
            Some(NameCount {
                name: text(item, "/domain")?,
                count: item.get("count").and_then(Value::as_u64)?,
            })
        })
        .collect())
}

/// Reads `GET /api/config/dns/hosts`: items `"IP NAME [NAME...]"`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the list is missing.
pub fn parse_hosts(body: &Value) -> ProviderResult<Vec<LocalRecord>> {
    Ok(
        expect(body.pointer("/config/dns/hosts"), PROVIDER, "dns.hosts")?
            .iter()
            .filter_map(Value::as_str)
            .flat_map(|item| {
                let mut words = item.split_whitespace();
                let answer = words.next().unwrap_or_default().to_string();
                words
                    .map(|name| LocalRecord {
                        name: name.to_string(),
                        answer: answer.clone(),
                    })
                    .collect::<Vec<_>>()
            })
            .collect(),
    )
}

/// Reads `GET /api/domains`: the exact names on the allow and deny lists.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when `domains` is missing.
pub fn parse_domains(body: &Value) -> ProviderResult<Vec<NameRule>> {
    Ok(expect(body.get("domains"), PROVIDER, "domains")?
        .iter()
        .filter(|item| text(item, "/kind").as_deref() == Some("exact"))
        .filter(|item| item.get("enabled").and_then(Value::as_bool) != Some(false))
        .filter_map(|item| {
            let list = match text(item, "/type")?.as_str() {
                "allow" => ListKind::Allow,
                "deny" => ListKind::Block,
                _ => return None,
            };
            Some(NameRule {
                name: text(item, "/domain")?,
                list,
            })
        })
        .collect())
}

/// Reads `GET /api/dhcp/leases`; an expiry of 0 never ends.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when `leases` is missing.
pub fn parse_leases(body: &Value) -> ProviderResult<Vec<Lease>> {
    Ok(expect(body.get("leases"), PROVIDER, "leases")?
        .iter()
        .filter_map(|item| {
            Some(Lease {
                address: text(item, "/ip")?,
                hardware: text(item, "/hwaddr"),
                host: text(item, "/name").filter(|name| !name.is_empty() && name != "*"),
                expires: item
                    .get("expires")
                    .and_then(Value::as_u64)
                    .filter(|at| *at > 0),
            })
        })
        .collect())
}

/// Whether a query's status says it was blocked.
fn blocked(status: &str) -> bool {
    matches!(
        status,
        "GRAVITY"
            | "REGEX"
            | "DENYLIST"
            | "GRAVITY_CNAME"
            | "REGEX_CNAME"
            | "DENYLIST_CNAME"
            | "SPECIAL_DOMAIN"
    ) || status.starts_with("EXTERNAL_BLOCKED")
}

/// Reads `GET /api/queries`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when `queries` is missing.
pub fn parse_queries(body: &Value) -> ProviderResult<Vec<QueryEntry>> {
    Ok(expect(body.get("queries"), PROVIDER, "queries")?
        .iter()
        .filter_map(|item| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let at = item
                .get("time")
                .and_then(Value::as_f64)
                .map(|at| at.max(0.0) as u64);
            Some(QueryEntry {
                at,
                client: text(item, "/client/name")
                    .filter(|name| !name.is_empty())
                    .or_else(|| text(item, "/client/ip"))?,
                name: text(item, "/domain")?,
                blocked: text(item, "/status").is_some_and(|status| blocked(&status)),
            })
        })
        .collect())
}

fn kind_of(list: ListKind) -> &'static str {
    match list {
        ListKind::Allow => "allow",
        _ => "deny",
    }
}

#[async_trait]
impl DnsFilter for PiHole {
    async fn status(&self) -> ProviderResult<FilterStatus> {
        self.session(|session| async move {
            let result = async {
                let (blocking, summary) = futures::try_join!(
                    self.get(&session, &["dns", "blocking"], &[]),
                    self.get(&session, &["stats", "summary"], &[]),
                )?;
                parse_status(&blocking, &summary)
            }
            .await;
            (session, result)
        })
        .await
    }

    async fn top_blocked(&self, count: usize) -> ProviderResult<Vec<NameCount>> {
        let count = count.to_string();
        self.session(|session| async move {
            let result = self
                .get(
                    &session,
                    &["stats", "top_domains"],
                    &[("blocked", "true"), ("count", &count)],
                )
                .await
                .and_then(|body| parse_top_domains(&body));
            (session, result)
        })
        .await
    }

    async fn records(&self) -> ProviderResult<Vec<LocalRecord>> {
        self.session(|session| async move {
            let result = self
                .get(&session, &["config", "dns", "hosts"], &[])
                .await
                .and_then(|body| parse_hosts(&body));
            (session, result)
        })
        .await
    }

    async fn rules(&self) -> ProviderResult<Vec<NameRule>> {
        self.session(|session| async move {
            let result = self
                .get(&session, &["domains"], &[])
                .await
                .and_then(|body| parse_domains(&body));
            (session, result)
        })
        .await
    }

    async fn pause(&self, duration: Duration) -> ProviderResult<()> {
        self.session(|session| async move {
            let result = async {
                let url = self.url(&["dns", "blocking"], &[])?;
                let body = json!({ "blocking": false, "timer": duration.as_secs().max(1) });
                send(
                    self.request(&session, Method::POST, url).json(&body),
                    PROVIDER,
                )
                .await
            }
            .await;
            (session, result)
        })
        .await
    }

    async fn resume(&self) -> ProviderResult<()> {
        self.session(|session| async move {
            let result = async {
                let url = self.url(&["dns", "blocking"], &[])?;
                let body = json!({ "blocking": true, "timer": null });
                send(
                    self.request(&session, Method::POST, url).json(&body),
                    PROVIDER,
                )
                .await
            }
            .await;
            (session, result)
        })
        .await
    }

    async fn add_record(&self, record: &LocalRecord) -> ProviderResult<()> {
        let item = format!("{} {}", record.answer, record.name);
        self.session(|session| async move {
            let result = async {
                let url = self.url(&["config", "dns", "hosts", &item], &[])?;
                send(self.request(&session, Method::PUT, url), PROVIDER).await
            }
            .await;
            (session, result)
        })
        .await
    }

    async fn remove_record(&self, record: &LocalRecord) -> ProviderResult<()> {
        let item = format!("{} {}", record.answer, record.name);
        self.session(|session| async move {
            let result = async {
                let url = self.url(&["config", "dns", "hosts", &item], &[])?;
                send(self.request(&session, Method::DELETE, url), PROVIDER).await
            }
            .await;
            (session, result)
        })
        .await
    }

    async fn set_rule(&self, name: &str, list: Option<ListKind>) -> ProviderResult<()> {
        self.session(|session| async move {
            let result = async {
                // Off both lists first: a name on one list only.
                for kind in ["allow", "deny"] {
                    let url = self.url(&["domains", kind, "exact", name], &[])?;
                    match send(self.request(&session, Method::DELETE, url), PROVIDER).await {
                        Ok(()) | Err(ProviderError::NotFound(_)) => {}
                        Err(error) => return Err(error),
                    }
                }
                if let Some(list) = list {
                    let url = self.url(&["domains", kind_of(list), "exact"], &[])?;
                    let body = json!({ "domain": name, "comment": "added by paapeOS" });
                    send(
                        self.request(&session, Method::POST, url).json(&body),
                        PROVIDER,
                    )
                    .await?;
                }
                Ok(())
            }
            .await;
            (session, result)
        })
        .await
    }

    async fn leases(&self) -> ProviderResult<Vec<Lease>> {
        self.session(|session| async move {
            let result = async {
                let active = self
                    .get(&session, &["config", "dhcp", "active"], &[])
                    .await?;
                if active
                    .pointer("/config/dhcp/active")
                    .and_then(Value::as_bool)
                    != Some(true)
                {
                    return Err(ProviderError::Unsupported(format!(
                        "{PROVIDER}: its DHCP server is off"
                    )));
                }
                parse_leases(&self.get(&session, &["dhcp", "leases"], &[]).await?)
            }
            .await;
            (session, result)
        })
        .await
    }

    async fn queries(&self, limit: usize) -> ProviderResult<Vec<QueryEntry>> {
        let length = limit.to_string();
        self.session(|session| async move {
            let result = self
                .get(&session, &["queries"], &[("length", &length)])
                .await
                .and_then(|body| parse_queries(&body))
                .map(|mut queries| {
                    queries.truncate(limit);
                    queries
                });
            (session, result)
        })
        .await
    }
}
