//! Advisories from OSV.dev (`/v1/querybatch`, `/v1/vulns/{id}`): free, no
//! account, and keyed by the same ecosystem, package and version a package
//! database gives. The distributions' own trackers (Debian, Ubuntu, Alpine,
//! Rocky, `AlmaLinux`) come through it in one format.

use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::updates::packages::OsRelease;
use paapeos_core::updates::ports::PackageQuery;
use paapeos_core::updates::{Advisories, Advisory, Severity};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;

/// Queries sent in one batch.
const BATCH: usize = 500;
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

/// An advisory from an OSV record, as it affects `package`.
#[must_use]
pub fn advisory_of(vuln: &Value, package: &str) -> Advisory {
    let fixed = vuln
        .get("affected")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|a| a.pointer("/package/name").and_then(Value::as_str) == Some(package))
        .flat_map(|a| {
            a.get("ranges")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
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
        aliases: vuln
            .get("aliases")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(20)
            .map(str::to_string)
            .collect(),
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

    async fn detail(&self, id: &str, package: &str) -> ProviderResult<Advisory> {
        let key = format!("{id}\0{package}");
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
        let vuln = crate::http::json(
            self.client.get(format!("{}/v1/vulns/{id}", self.url)),
            "osv",
        )
        .await?;
        let advisory = advisory_of(&vuln, package);
        self.details
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, advisory.clone());
        Ok(advisory)
    }
}

#[paapeos_core::async_trait]
impl Advisories for Osv {
    async fn affecting(
        &self,
        queries: &[PackageQuery],
    ) -> ProviderResult<Vec<Option<Vec<Advisory>>>> {
        let mut answers: Vec<Option<Vec<Advisory>>> = queries
            .iter()
            .map(|q| ecosystem(&q.os).map(|_| Vec::new()))
            .collect();
        let covered: Vec<(usize, &PackageQuery, String)> = queries
            .iter()
            .enumerate()
            .filter_map(|(i, q)| ecosystem(&q.os).map(|e| (i, q, e)))
            .collect();
        let mut details = 0;
        for chunk in covered.chunks(BATCH) {
            let body = json!({
                "queries": chunk.iter().map(|(_, q, eco)| json!({
                    "package": {"name": q.name, "ecosystem": eco},
                    "version": q.version,
                })).collect::<Vec<_>>()
            });
            let answer = crate::http::json(
                self.client
                    .post(format!("{}/v1/querybatch", self.url))
                    .json(&body),
                "osv",
            )
            .await?;
            let results = crate::http::expect(answer.get("results"), "osv", "results")?;
            for ((index, query, _), result) in chunk.iter().zip(results) {
                let ids: Vec<&str> = result
                    .get("vulns")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.get("id").and_then(Value::as_str))
                    .collect();
                for id in ids {
                    if details >= DETAILS_MAX {
                        break;
                    }
                    details += 1;
                    let advisory = self.detail(id, &query.name).await?;
                    if let Some(Some(list)) = answers.get_mut(*index) {
                        list.push(advisory);
                    }
                }
            }
        }
        Ok(answers)
    }
}
