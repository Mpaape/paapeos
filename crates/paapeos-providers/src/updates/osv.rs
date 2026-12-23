//! Advisories from OSV.dev (`/v1/querybatch`, `/v1/vulns/{id}`): free, no
//! account, and keyed by the same ecosystem, package and version a package
//! database gives. The distributions' own trackers (Debian, Ubuntu, Alpine,
//! Rocky, `AlmaLinux`) come through it in one format, and so do those of
//! `PyPI`, npm and crates.io for the libraries of applications.

use super::layers::python_name;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::updates::packages::{Ecosystem, OsRelease};
use paapeos_core::updates::ports::{Found, PackageQuery};
use paapeos_core::updates::{Advisories, Advisory, Severity};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;

/// Queries sent in one batch.
const BATCH: usize = 500;
/// Pages of one query read in one call.
const PAGES_MAX: usize = 10;
/// The largest answer to a batch.
const BATCH_ANSWER_MAX: usize = 16 * 1024 * 1024;
/// The largest record of one advisory.
const RECORD_MAX: usize = 2 * 1024 * 1024;
/// Most advisories read in detail in one call.
const DETAILS_MAX: usize = 2000;

/// The OSV adapter.
pub struct Osv {
    client: Client,
    url: String,
    details: Mutex<HashMap<String, Advisory>>,
}

/// The OSV ecosystem of a system, when OSV covers it.
///
/// ```
/// use paapeos_core::updates::packages::OsRelease;
/// use paapeos_providers::updates::osv::ecosystem;
///
/// let os = |id: &str, v: &str| OsRelease { id: id.into(), version_id: v.into(), pretty: String::new() };
/// assert_eq!(ecosystem(&os("debian", "12")).as_deref(), Some("Debian:12"));
/// assert_eq!(ecosystem(&os("alpine", "3.19.1")).as_deref(), Some("Alpine:v3.19"));
/// assert_eq!(ecosystem(&os("ubuntu", "22.04")).as_deref(), Some("Ubuntu:22.04:LTS"));
/// assert_eq!(ecosystem(&os("ubuntu", "23.10")).as_deref(), Some("Ubuntu:23.10"));
/// assert_eq!(ecosystem(&os("gentoo", "2.15")), None);
/// ```
#[must_use]
pub fn ecosystem(os: &OsRelease) -> Option<String> {
    let mut parts = os.version_id.split('.');
    let major = parts.next().filter(|m| !m.is_empty())?;
    let minor = parts.next();
    Some(match os.id.as_str() {
        "debian" => format!("Debian:{major}"),
        "alpine" => format!("Alpine:v{major}.{}", minor?),
        "ubuntu" => {
            let minor = minor?;
            let lts = minor == "04" && major.parse::<u32>().is_ok_and(|y| y % 2 == 0);
            if lts {
                format!("Ubuntu:{major}.{minor}:LTS")
            } else {
                format!("Ubuntu:{major}.{minor}")
            }
        }
        "rocky" => format!("Rocky Linux:{major}"),
        "almalinux" => format!("AlmaLinux:{major}"),
        _ => return None,
    })
}

/// OSV's own name for where a library is published.
fn published(ecosystem: Ecosystem) -> &'static str {
    match ecosystem {
        Ecosystem::Python => "PyPI",
        Ecosystem::Node => "npm",
        Ecosystem::Rust => "crates.io",
    }
}

/// The OSV ecosystem a query is asked in, when OSV covers it.
fn asked(query: &PackageQuery) -> Option<String> {
    match query.ecosystem {
        Some(library) => Some(published(library).to_string()),
        None => ecosystem(&query.os),
    }
}

/// The base score of a CVSS 3.x vector, in tenths.
///
/// ```
/// use paapeos_providers::updates::osv::cvss3;
///
/// assert_eq!(cvss3("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"), Some(98));
/// assert_eq!(cvss3("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H"), Some(100));
/// assert_eq!(cvss3("CVSS:3.1/AV:L/AC:L/PR:L/UI:N/S:U/C:H/I:N/A:N"), Some(55));
/// assert_eq!(cvss3("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:N/I:N/A:N"), Some(0));
/// assert_eq!(cvss3("nonsense"), None);
/// ```
#[must_use]
pub fn cvss3(vector: &str) -> Option<u8> {
    let rest = vector.strip_prefix("CVSS:3.")?;
    let metrics: HashMap<&str, &str> = rest
        .split('/')
        .skip(1)
        .filter_map(|m| m.split_once(':'))
        .collect();
    let changed = *metrics.get("S")? == "C";
    let av = match *metrics.get("AV")? {
        "N" => 0.85,
        "A" => 0.62,
        "L" => 0.55,
        "P" => 0.2,
        _ => return None,
    };
    let ac = match *metrics.get("AC")? {
        "L" => 0.77,
        "H" => 0.44,
        _ => return None,
    };
    let pr = match (*metrics.get("PR")?, changed) {
        ("N", _) => 0.85,
        ("L", false) => 0.62,
        ("L", true) => 0.68,
        ("H", false) => 0.27,
        ("H", true) => 0.5,
        _ => return None,
    };
    let ui = match *metrics.get("UI")? {
        "N" => 0.85,
        "R" => 0.62,
        _ => return None,
    };
    let cia = |key: &str| -> Option<f64> {
        match *metrics.get(key)? {
            "H" => Some(0.56),
            "L" => Some(0.22),
            "N" => Some(0.0),
            _ => None,
        }
    };
    let iss = 1.0 - (1.0 - cia("C")?) * (1.0 - cia("I")?) * (1.0 - cia("A")?);
    let impact = if changed {
        7.52 * (iss - 0.029) - 3.25 * (iss - 0.02_f64).powi(15)
    } else {
        6.42 * iss
    };
    let exploitability = 8.22 * av * ac * pr * ui;
    // Round up to one decimal, as the specification's Roundup does.
    let roundup = |x: f64| ((x * 10.0 - 1e-9).ceil() / 10.0).max(0.0);
    let score = if impact <= 0.0 {
        0.0
    } else if changed {
        roundup((1.08 * (impact + exploitability)).min(10.0))
    } else {
        roundup((impact + exploitability).min(10.0))
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some((score * 10.0).round() as u8)
}

fn severity_of(vuln: &Value) -> Severity {
    let scored = vuln
        .get("severity")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| s.get("score").and_then(Value::as_str))
        .filter_map(cvss3)
        .max();
    if let Some(score) = scored {
        return Severity::from_score(score);
    }
    let named = vuln
        .pointer("/database_specific/severity")
        .or_else(|| {
            vuln.get("affected")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(|a| a.pointer("/ecosystem_specific/urgency"))
        })
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    match named.as_str() {
        "critical" => Severity::Critical,
        "high" => Severity::High,
        "moderate" | "medium" => Severity::Medium,
        "low" | "unimportant" | "negligible" => Severity::Low,
        _ => Severity::Unknown,
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(300)
        .collect()
}

/// Whether an entry of `affected` is about `package`. One record may name
/// the same word in several ecosystems, so a library's is taken in its own.
fn about(entry: &Value, package: &str, library: Option<Ecosystem>) -> bool {
    let named = entry.pointer("/package/name").and_then(Value::as_str);
    let Some(library) = library else {
        return named == Some(package);
    };
    entry.pointer("/package/ecosystem").and_then(Value::as_str) == Some(published(library))
        && named.is_some_and(|name| match library {
            // Records keep the name as it was registered.
            Ecosystem::Python => python_name(name) == package,
            _ => name == package,
        })
}

/// An advisory from an OSV record, as it affects the system's `package`.
#[must_use]
pub fn advisory_of(vuln: &Value, package: &str) -> Advisory {
    advisory_in(vuln, package, None)
}

fn advisory_in(vuln: &Value, package: &str, library: Option<Ecosystem>) -> Advisory {
    let fixed = vuln
        .get("affected")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|a| about(a, package, library))
        .flat_map(|a| {
            a.get("ranges")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        // A range of commits names no version anybody can install.
        .filter(|r| r.get("type").and_then(Value::as_str) != Some("GIT"))
        .flat_map(|r| {
            r.get("events")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .filter_map(|e| e.get("fixed").and_then(Value::as_str))
        .map(|f| f.chars().take(100).collect())
        .collect();
    let id = text(vuln, "id");
    Advisory {
        url: Some(format!("https://osv.dev/vulnerability/{id}")),
        // `aliases` name the same vulnerability; `upstream` (OSV 1.6) the
        // vulnerabilities a distribution's record is about, CVE ids among
        // them.
        aliases: {
            let mut ids: Vec<String> = Vec::new();
            for field in ["aliases", "upstream"] {
                for id in vuln
                    .get(field)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    if ids.len() < 40 && !ids.iter().any(|known| known == id) {
                        ids.push(id.chars().take(100).collect());
                    }
                }
            }
            ids
        },
        summary: {
            let summary = text(vuln, "summary");
            if summary.is_empty() {
                text(vuln, "details")
            } else {
                summary
            }
        },
        severity: severity_of(vuln),
        package: package.to_string(),
        fixed,
        exploited: None,
        epss: None,
        id,
    }
}

impl Osv {
    /// The adapter, at `url` (`https://api.osv.dev`).
    ///
    /// # Errors
    ///
    /// When the HTTP client cannot be built.
    pub fn new(client: Client, url: &str) -> Osv {
        Osv {
            client,
            url: crate::http::base(url),
            details: Mutex::new(HashMap::new()),
        }
    }

    async fn detail(&self, id: &str, query: &PackageQuery) -> ProviderResult<Advisory> {
        let (package, library) = (query.name.as_str(), query.ecosystem);
        let key = format!("{id}\0{package}\0{}", library.map_or("", published));
        if let Some(found) = self
            .details
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
        {
            return Ok(found.clone());
        }
        if !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
        {
            return Err(ProviderError::Invalid(format!("osv: a strange id {id}")));
        }
        let vuln = crate::http::json_capped(
            self.client.get(format!("{}/v1/vulns/{id}", self.url)),
            "osv",
            RECORD_MAX,
        )
        .await?;
        let advisory = advisory_in(&vuln, package, library);
        self.details
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, advisory.clone());
        Ok(advisory)
    }
}

#[paapeos_core::async_trait]
impl Advisories for Osv {
    async fn affecting(&self, queries: &[PackageQuery]) -> ProviderResult<Vec<Option<Found>>> {
        let mut answers: Vec<Option<Found>> = queries
            .iter()
            .map(|q| {
                asked(q).map(|_| Found {
                    advisories: Vec::new(),
                    complete: true,
                })
            })
            .collect();
        // (index, query, ecosystem, page token): every query starts on its
        // first page; one with more pages is asked again with its token.
        let mut pending: Vec<(usize, &PackageQuery, String, Option<String>)> = queries
            .iter()
            .enumerate()
            .filter_map(|(i, q)| asked(q).map(|e| (i, q, e, None)))
            .collect();
        let mut details = 0;
        for _ in 0..PAGES_MAX {
            if pending.is_empty() {
                break;
            }
            let mut next = Vec::new();
            for chunk in pending.chunks(BATCH) {
                let body = json!({
                    "queries": chunk.iter().map(|(_, q, eco, token)| {
                        let mut query = json!({
                            "package": {"name": q.name, "ecosystem": eco},
                            "version": q.version,
                        });
                        if let Some(token) = token {
                            query["page_token"] = json!(token);
                        }
                        query
                    }).collect::<Vec<_>>()
                });
                let answer = crate::http::json_capped(
                    self.client
                        .post(format!("{}/v1/querybatch", self.url))
                        .json(&body),
                    "osv",
                    BATCH_ANSWER_MAX,
                )
                .await?;
                let results = crate::http::expect(answer.get("results"), "osv", "results")?;
                for ((index, query, eco, _), result) in chunk.iter().zip(results) {
                    let ids: Vec<&str> = result
                        .get("vulns")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.get("id").and_then(Value::as_str))
                        .collect();
                    for id in ids {
                        let Some(Some(found)) = answers.get_mut(*index) else {
                            continue;
                        };
                        if details >= DETAILS_MAX {
                            found.complete = false;
                            break;
                        }
                        details += 1;
                        found.advisories.push(self.detail(id, query).await?);
                    }
                    if let Some(token) = result.get("next_page_token").and_then(Value::as_str) {
                        next.push((*index, *query, eco.clone(), Some(token.to_string())));
                    }
                }
            }
            pending = next;
        }
        // Pages left unread: what is listed is true, and there may be more.
        for (index, ..) in pending {
            if let Some(Some(found)) = answers.get_mut(index) {
                found.complete = false;
            }
        }
        Ok(answers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cve_ids_come_from_aliases_and_upstream() {
        let record = json!({
            "id": "DSA-5649-1",
            "upstream": ["CVE-2024-3094"],
            "aliases": ["DEBIAN-CVE-2024-3094"],
            "affected": [{"package": {"name": "xz-utils"},
                          "ranges": [{"events": [{"introduced": "0"}, {"fixed": "5.4.1-0.2"}]}]}]
        });
        let advisory = advisory_of(&record, "xz-utils");
        assert_eq!(advisory.cves(), ["CVE-2024-3094"]);
        assert_eq!(advisory.name(), "CVE-2024-3094");
        assert_eq!(advisory.fixed, ["5.4.1-0.2"]);
    }

    /// A fake OSV that answers `pages` pages of one advisory each.
    async fn fake(pages: usize) -> String {
        use axum::routing::{get, post};
        use axum::{extract::Path, Json, Router};
        let app = Router::new()
            .route(
                "/v1/querybatch",
                post(move |Json(body): Json<Value>| async move {
                    let token = body["queries"][0]["page_token"]
                        .as_str()
                        .map_or(0, |t| t.parse::<usize>().unwrap());
                    let mut result = json!({"vulns": [{"id": format!("OSV-{token}")}]});
                    if token + 1 < pages {
                        result["next_page_token"] = json!((token + 1).to_string());
                    }
                    Json(json!({"results": [result]}))
                }),
            )
            .route(
                "/v1/vulns/{id}",
                get(|Path(id): Path<String>| async move {
                    Json(json!({"id": id, "aliases": ["CVE-2026-0001"]}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://127.0.0.1:{port}")
    }

    #[tokio::test]
    async fn a_library_is_asked_where_it_is_published() {
        use axum::routing::{get, post};
        use axum::{Json, Router};
        let asked = std::sync::Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        let app = Router::new()
            .route(
                "/v1/querybatch",
                post(move |Json(body): Json<Value>| async move {
                    let queries = body["queries"].as_array().unwrap();
                    seen.lock()
                        .unwrap()
                        .extend(queries.iter().map(|q| q["package"].clone()));
                    let results: Vec<Value> = queries
                        .iter()
                        .map(|q| match q["package"]["ecosystem"].as_str() {
                            Some("PyPI") => json!({"vulns": [{"id": "GHSA-test"}]}),
                            _ => json!({}),
                        })
                        .collect();
                    Json(json!({"results": results}))
                }),
            )
            .route(
                "/v1/vulns/{id}",
                get(|| async {
                    let affected = |ecosystem: &str, name: &str, fixed: &str| {
                        json!({"package": {"ecosystem": ecosystem, "name": name},
                               "ranges": [{"type": "ECOSYSTEM",
                                           "events": [{"introduced": "0"}, {"fixed": fixed}]},
                                          {"type": "GIT", "events": [{"fixed": "0123abc"}]}]})
                    };
                    Json(json!({"id": "GHSA-test", "affected": [
                        affected("PyPI", "Django", "4.2.1"),
                        affected("npm", "django", "9.9.9"),
                    ]}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        // A system OSV does not cover does not keep its libraries from it.
        let of = |ecosystem, name: &str| PackageQuery {
            os: paapeos_core::updates::packages::parse_os_release("ID=gentoo\n"),
            ecosystem,
            name: name.into(),
            version: "1.0.0".into(),
        };
        let found = Osv::new(reqwest::Client::new(), &url)
            .affecting(&[
                of(Some(Ecosystem::Python), "django"),
                of(Some(Ecosystem::Node), "express"),
                of(Some(Ecosystem::Rust), "time"),
                of(None, "openssl"),
            ])
            .await
            .unwrap();
        assert_eq!(
            *asked.lock().unwrap(),
            [
                json!({"ecosystem": "PyPI", "name": "django"}),
                json!({"ecosystem": "npm", "name": "express"}),
                json!({"ecosystem": "crates.io", "name": "time"}),
            ]
        );
        assert_eq!(found[0].as_ref().unwrap().advisories[0].fixed, ["4.2.1"]);
        assert!(found[1].as_ref().unwrap().advisories.is_empty());
        assert!(found[3].is_none());
    }

    fn query() -> PackageQuery {
        PackageQuery {
            ecosystem: None,
            os: paapeos_core::updates::packages::parse_os_release("ID=debian\nVERSION_ID=12\n"),
            name: "openssl".into(),
            version: "3.0.11-1".into(),
        }
    }

    #[tokio::test]
    async fn every_page_is_read_and_what_is_left_out_is_said() {
        let osv = Osv::new(reqwest::Client::new(), &fake(3).await);
        let found = osv.affecting(&[query()]).await.unwrap();
        let found = found[0].as_ref().unwrap();
        assert_eq!(found.advisories.len(), 3);
        assert!(found.complete);
        let osv = Osv::new(reqwest::Client::new(), &fake(PAGES_MAX + 5).await);
        let found = osv.affecting(&[query()]).await.unwrap();
        let found = found[0].as_ref().unwrap();
        assert_eq!(found.advisories.len(), PAGES_MAX);
        assert!(!found.complete, "pages left unread are not a full check");
    }
}
