//! Whether CVEs are exploited: CISA's catalogue of known exploited
//! vulnerabilities (a public-domain JSON feed, downloaded at most once a
//! day) and FIRST's exploit prediction scoring system (EPSS, a free API).

use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::updates::ports::Signal;
use paapeos_core::updates::ExploitSignals;
use reqwest::Client;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// How long the KEV catalogue is kept before it is downloaded again.
const KEV_EVERY: Duration = Duration::from_secs(24 * 3600);
/// CVE ids asked of EPSS in one request.
const EPSS_BATCH: usize = 100;
/// The largest KEV feed read.
const KEV_MAX: usize = 32 * 1024 * 1024;

fn is_cve(id: &str) -> bool {
    id.strip_prefix("CVE-").is_some_and(|rest| {
        rest.len() <= 20 && rest.chars().all(|c| c.is_ascii_digit() || c == '-')
    })
}

/// The ids of a KEV catalogue.
///
/// ```
/// use paapeos_providers::updates::signals::kev_ids;
///
/// let feed = serde_json::json!({"vulnerabilities": [{"cveID": "CVE-2024-3094"}, {"cveID": "x"}]});
/// assert_eq!(kev_ids(&feed).unwrap().into_iter().collect::<Vec<_>>(), ["CVE-2024-3094"]);
/// ```
///
/// # Errors
///
/// When it is not a catalogue.
pub fn kev_ids(feed: &Value) -> ProviderResult<BTreeSet<String>> {
    Ok(
        crate::http::expect(feed.get("vulnerabilities"), "kev", "vulnerabilities")?
            .iter()
            .filter_map(|v| v.get("cveID").and_then(Value::as_str))
            .filter(|id| is_cve(id))
            .map(str::to_string)
            .collect(),
    )
}

/// The known exploited vulnerabilities catalogue.
pub struct Kev {
    client: Client,
    url: String,
    catalogue: Mutex<Option<(Instant, BTreeSet<String>)>>,
}

impl Kev {
    /// The adapter, reading the feed at `url`.
    #[must_use]
    pub fn new(client: Client, url: &str) -> Kev {
        Kev {
            client,
            url: url.to_string(),
            catalogue: Mutex::new(None),
        }
    }
}

#[paapeos_core::async_trait]
impl ExploitSignals for Kev {
    async fn signals(&self, cves: &[String]) -> ProviderResult<BTreeMap<String, Signal>> {
        let mut catalogue = self.catalogue.lock().await;
        let stale = catalogue
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() >= KEV_EVERY);
        if stale {
            let response = self
                .client
                .get(&self.url)
                .send()
                .await
                .map_err(|e| ProviderError::Unreachable(format!("kev: {e}")))?;
            if !response.status().is_success() {
                return Err(ProviderError::Unreachable(format!(
                    "kev: {}",
                    response.status()
                )));
            }
            let bytes = response
                .bytes()
                .await
                .map_err(|e| ProviderError::Unreachable(format!("kev: {e}")))?;
            if bytes.len() > KEV_MAX {
                return Err(ProviderError::Invalid("kev: the feed is too large".into()));
            }
            let feed: Value = serde_json::from_slice(&bytes)
                .map_err(|e| ProviderError::Invalid(format!("kev: {e}")))?;
            *catalogue = Some((Instant::now(), kev_ids(&feed)?));
        }
        let known = catalogue.as_ref().map(|(_, ids)| ids);
        Ok(cves
            .iter()
            .map(|cve| {
                (
                    cve.clone(),
                    Signal {
                        exploited: Some(known.is_some_and(|ids| ids.contains(cve))),
                        epss: None,
                    },
                )
            })
            .collect())
    }
}

/// The exploit prediction of each CVE, in thousandths.
pub struct Epss {
    client: Client,
    url: String,
}

impl Epss {
    /// The adapter, asking the API at `url`.
    #[must_use]
    pub fn new(client: Client, url: &str) -> Epss {
        Epss {
            client,
            url: url.to_string(),
        }
    }
}

/// The scores of an EPSS answer, in thousandths.
///
/// ```
/// use paapeos_providers::updates::signals::epss_scores;
///
/// let answer = serde_json::json!({"data": [{"cve": "CVE-2024-3094", "epss": "0.85312"}]});
/// assert_eq!(epss_scores(&answer).unwrap()["CVE-2024-3094"], 853);
/// ```
///
/// # Errors
///
/// When it is not an EPSS answer.
pub fn epss_scores(answer: &Value) -> ProviderResult<BTreeMap<String, u16>> {
    Ok(crate::http::expect(answer.get("data"), "epss", "data")?
        .iter()
        .filter_map(|row| {
            let cve = row.get("cve")?.as_str()?;
            let score: f64 = match row.get("epss")? {
                Value::String(text) => text.parse().ok()?,
                Value::Number(number) => number.as_f64()?,
                _ => return None,
            };
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let thousandths = (score.clamp(0.0, 1.0) * 1000.0).round() as u16;
            is_cve(cve).then(|| (cve.to_string(), thousandths))
        })
        .collect())
}

#[paapeos_core::async_trait]
impl ExploitSignals for Epss {
    async fn signals(&self, cves: &[String]) -> ProviderResult<BTreeMap<String, Signal>> {
        let valid: Vec<&String> = cves.iter().filter(|c| is_cve(c)).collect();
        let mut signals = BTreeMap::new();
        for chunk in valid.chunks(EPSS_BATCH) {
            let list = chunk
                .iter()
                .map(|c| c.as_str())
                .collect::<Vec<_>>()
                .join(",");
            let answer =
                crate::http::json(self.client.get(&self.url).query(&[("cve", list)]), "epss")
                    .await?;
            for (cve, epss) in epss_scores(&answer)? {
                signals.insert(
                    cve,
                    Signal {
                        exploited: None,
                        epss: Some(epss),
                    },
                );
            }
        }
        Ok(signals)
    }
}
