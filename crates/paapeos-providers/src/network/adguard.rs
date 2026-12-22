//! A DNS filter served by AdGuard Home, through its HTTP API under
//! `/control`.
//!
//! Written from the API's OpenAPI description, `openapi/openapi.yaml` of
//! the AdGuard Home repository, as released with v1.0.2 (the API has been
//! the same since v0.107.79 for every call used here), and tried against
//! v1.0.3:
//!
//! - `GET /control/status` (`protection_enabled`, and
//!   `protection_disabled_duration` in milliseconds while paused) and
//!   `GET /control/stats` (`num_dns_queries`, `num_blocked_filtering`,
//!   `top_blocked_domains` as one-key objects);
//! - `POST /control/protection` `{enabled, duration}` (milliseconds);
//! - `GET /control/rewrite/list`, `POST /control/rewrite/add` and
//!   `/delete` `{domain, answer}` for local records;
//! - `GET /control/filtering/status` (`user_rules`) and
//!   `POST /control/filtering/set_rules` `{rules}`, which replaces the whole
//!   list: a name is allowed with `@@||name^` and blocked with `||name^`,
//!   and only those two forms are read or written; every other rule the
//!   owner wrote is kept as it is;
//! - `GET /control/dhcp/status` for leases, `GET /control/querylog` for
//!   the opt-in query log.
//!
//! Signs in with HTTP Basic: `options.username` and the password in
//! `token_file`, both or neither.

use super::send;
use crate::http::{base, expect, json, secret, text};
use async_trait::async_trait;
use paapeos_core::model::time;
use paapeos_core::network::{
    DnsFilter, FilterStatus, Lease, ListKind, LocalRecord, NameCount, NameRule, Protection,
    QueryEntry,
};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::{Client, RequestBuilder};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::Mutex;

const PROVIDER: &str = "adguard-home";

/// The user and the password file to sign in with.
#[derive(Debug, Clone)]
pub struct Login {
    /// The user of the web interface.
    pub username: String,
    /// The file that holds its password.
    pub password_file: PathBuf,
}

/// An AdGuard Home server.
pub struct AdGuardHome {
    client: Client,
    url: String,
    login: Option<Login>,
    /// One change of the user rules at a time: the API replaces the whole
    /// list, so two changes at once would lose one.
    rules: Mutex<()>,
}

impl AdGuardHome {
    /// A server at `url`; `login` when it asks for one.
    pub fn new(client: Client, url: &str, login: Option<Login>) -> AdGuardHome {
        AdGuardHome {
            client,
            url: base(url),
            login,
            rules: Mutex::new(()),
        }
    }

    async fn auth(&self, request: RequestBuilder) -> ProviderResult<RequestBuilder> {
        match &self.login {
            Some(login) => {
                let password = secret(&login.password_file, "AdGuard Home password").await?;
                Ok(request.basic_auth(&login.username, Some(password)))
            }
            None => Ok(request),
        }
    }

    async fn get(&self, path: &str) -> ProviderResult<Value> {
        let request = self
            .auth(self.client.get(format!("{}{path}", self.url)))
            .await?;
        json(request, PROVIDER).await
    }

    async fn post(&self, path: &str, body: &Value) -> ProviderResult<()> {
        let request = self
            .auth(self.client.post(format!("{}{path}", self.url)).json(body))
            .await?;
        send(request, PROVIDER).await
    }
}

fn invalid(what: &str) -> ProviderError {
    ProviderError::Invalid(format!("{PROVIDER}: unexpected response, no {what}"))
}

/// Reads `GET /control/status` and `GET /control/stats`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when a field the API always sends is missing.
pub fn parse_status(status: &Value, stats: &Value) -> ProviderResult<FilterStatus> {
    let enabled = status
        .get("protection_enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| invalid("protection_enabled"))?;
    let paused_ms = status
        .get("protection_disabled_duration")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let (protection, resumes_in_seconds) = match (enabled, paused_ms) {
        (true, _) => (Protection::On, None),
        (false, 0) => (Protection::Off, None),
        (false, ms) => (Protection::Paused, Some(ms.div_ceil(1000))),
    };
    let count = |key: &str| {
        stats
            .get(key)
            .and_then(Value::as_u64)
            .ok_or_else(|| invalid(key))
    };
    Ok(FilterStatus {
        protection,
        resumes_in_seconds,
        queries: count("num_dns_queries")?,
        blocked: count("num_blocked_filtering")?,
    })
}

/// Reads `top_blocked_domains` of `GET /control/stats`: a list of objects
/// of one key each, the name, whose value is the count.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the list is missing.
pub fn parse_top_blocked(stats: &Value, count: usize) -> ProviderResult<Vec<NameCount>> {
    Ok(expect(
        stats.get("top_blocked_domains"),
        PROVIDER,
        "top_blocked_domains",
    )?
    .iter()
    .filter_map(Value::as_object)
    .filter_map(|entry| {
        let (name, value) = entry.iter().next()?;
        Some(NameCount {
            name: name.clone(),
            count: value.as_u64().or_else(|| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                value.as_f64().map(|v| v.max(0.0) as u64)
            })?,
        })
    })
    .take(count)
    .collect())
}

/// Reads `GET /control/rewrite/list`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body is not a list.
pub fn parse_rewrites(body: &Value) -> ProviderResult<Vec<LocalRecord>> {
    Ok(expect(Some(body), PROVIDER, "rewrite")?
        .iter()
        .filter(|item| item.get("enabled").and_then(Value::as_bool) != Some(false))
        .filter_map(|item| {
            Some(LocalRecord {
                name: text(item, "/domain")?,
                answer: text(item, "/answer")?,
            })
        })
        .collect())
}

/// The list and the name of a user rule, when it is one of the two forms
/// paapeOS writes: `@@||name^` (allow) or `||name^` (block).
#[must_use]
pub fn read_rule(rule: &str) -> Option<NameRule> {
    let rule = rule.trim();
    let (list, rest) = match rule.strip_prefix("@@") {
        Some(rest) => (ListKind::Allow, rest),
        None => (ListKind::Block, rule),
    };
    let name = rest.strip_prefix("||")?.strip_suffix('^')?;
    paapeos_core::network::address::valid_name(name).then(|| NameRule {
        name: name.to_string(),
        list,
    })
}

/// The rule that puts `name` on `list`.
#[must_use]
pub fn write_rule(name: &str, list: ListKind) -> String {
    match list {
        ListKind::Allow => format!("@@||{name}^"),
        _ => format!("||{name}^"),
    }
}

/// `rules` with `name` taken off both lists, then put on `list` if given.
/// Every other rule is kept, in its place.
#[must_use]
pub fn with_rule(rules: &[String], name: &str, list: Option<ListKind>) -> Vec<String> {
    let mut kept: Vec<String> = rules
        .iter()
        .filter(|rule| read_rule(rule).is_none_or(|rule| rule.name != name))
        .cloned()
        .collect();
    if let Some(list) = list {
        kept.push(write_rule(name, list));
    }
    kept
}

fn user_rules(body: &Value) -> ProviderResult<Vec<String>> {
    Ok(expect(body.get("user_rules"), PROVIDER, "user_rules")?
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect())
}

/// Reads `GET /control/dhcp/status`; `Unsupported` when DHCP is off.
///
/// # Errors
///
/// [`ProviderError::Unsupported`] when its DHCP server is off.
pub fn parse_leases(body: &Value) -> ProviderResult<Vec<Lease>> {
    if body.get("enabled").and_then(Value::as_bool) != Some(true) {
        return Err(ProviderError::Unsupported(format!(
            "{PROVIDER}: its DHCP server is off"
        )));
    }
    let read = |item: &Value| {
        Some(Lease {
            address: text(item, "/ip")?,
            hardware: text(item, "/mac"),
            host: text(item, "/hostname").filter(|host| !host.is_empty()),
            expires: text(item, "/expires").and_then(|at| time::unix(&at)),
        })
    };
    let list = |key: &str| {
        body.get(key)
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(read).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let mut leases = list("static_leases");
    leases.extend(list("leases"));
    Ok(leases)
}

/// Reads `GET /control/querylog`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when `data` is missing.
pub fn parse_queries(body: &Value) -> ProviderResult<Vec<QueryEntry>> {
    Ok(expect(body.get("data"), PROVIDER, "query log")?
        .iter()
        .filter_map(|item| {
            Some(QueryEntry {
                at: text(item, "/time").and_then(|at| time::unix(&at)),
                client: text(item, "/client_info/name")
                    .filter(|name| !name.is_empty())
                    .or_else(|| text(item, "/client"))?,
                name: text(item, "/question/name")?,
                blocked: text(item, "/reason").is_some_and(|reason| reason.starts_with("Filtered")),
            })
        })
        .collect())
}

#[async_trait]
impl DnsFilter for AdGuardHome {
    async fn status(&self) -> ProviderResult<FilterStatus> {
        let (status, stats) =
            futures::try_join!(self.get("/control/status"), self.get("/control/stats"))?;
        parse_status(&status, &stats)
    }

    async fn top_blocked(&self, count: usize) -> ProviderResult<Vec<NameCount>> {
        parse_top_blocked(&self.get("/control/stats").await?, count)
    }

    async fn records(&self) -> ProviderResult<Vec<LocalRecord>> {
        parse_rewrites(&self.get("/control/rewrite/list").await?)
    }

    async fn rules(&self) -> ProviderResult<Vec<NameRule>> {
        let body = self.get("/control/filtering/status").await?;
        Ok(user_rules(&body)?
            .iter()
            .filter_map(|rule| read_rule(rule))
            .collect())
    }

    async fn pause(&self, duration: Duration) -> ProviderResult<()> {
        let milliseconds = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        self.post(
            "/control/protection",
            &json!({ "enabled": false, "duration": milliseconds }),
        )
        .await
    }

    async fn resume(&self) -> ProviderResult<()> {
        self.post("/control/protection", &json!({ "enabled": true }))
            .await
    }

    async fn add_record(&self, record: &LocalRecord) -> ProviderResult<()> {
        self.post(
            "/control/rewrite/add",
            &json!({ "domain": record.name, "answer": record.answer }),
        )
        .await
    }

    async fn remove_record(&self, record: &LocalRecord) -> ProviderResult<()> {
        if !self.records().await?.contains(record) {
            return Err(ProviderError::NotFound(format!(
                "{PROVIDER}: there is no such local record"
            )));
        }
        self.post(
            "/control/rewrite/delete",
            &json!({ "domain": record.name, "answer": record.answer }),
        )
        .await
    }

    async fn set_rule(&self, name: &str, list: Option<ListKind>) -> ProviderResult<()> {
        let _one = self.rules.lock().await;
        let rules = user_rules(&self.get("/control/filtering/status").await?)?;
        self.post(
            "/control/filtering/set_rules",
            &json!({ "rules": with_rule(&rules, name, list) }),
        )
        .await
    }

    async fn leases(&self) -> ProviderResult<Vec<Lease>> {
        parse_leases(&self.get("/control/dhcp/status").await?)
    }

    async fn queries(&self, limit: usize) -> ProviderResult<Vec<QueryEntry>> {
        let mut queries = parse_queries(
            &self
                .get(&format!("/control/querylog?limit={limit}"))
                .await?,
        )?;
        queries.truncate(limit);
        Ok(queries)
    }
}
