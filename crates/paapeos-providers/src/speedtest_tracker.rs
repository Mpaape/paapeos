//! Speed test results of a Speedtest Tracker server, through its API v1 and
//! a bearer token with the `results:read` ability.
//!
//! Reads `GET /api/v1/results?per.page=10&sort=-created_at`: the newest
//! results first, with the total the server holds.

use crate::http::{base, expect, json_capped, secret, text};
use async_trait::async_trait;
use paapeos_core::model::{SpeedTestResult, SpeedTests};
use paapeos_core::ports::{ProviderResult, SpeedTestProvider};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

/// Results read.
const PAGE: &str = "10";
const MAX_RESULTS: usize = 10;
const MAX_BODY: usize = 1024 * 1024;

/// A Speedtest Tracker server.
pub struct SpeedTestTracker {
    client: Client,
    url: String,
    name: String,
    token_file: PathBuf,
}

impl SpeedTestTracker {
    /// A server at `url`, asked with the API token in `token_file`.
    pub fn new(
        client: Client,
        url: &str,
        name: Option<&str>,
        token_file: PathBuf,
    ) -> SpeedTestTracker {
        SpeedTestTracker {
            client,
            url: base(url),
            name: name.unwrap_or("Speedtest Tracker").to_string(),
            token_file,
        }
    }
}

#[async_trait]
impl SpeedTestProvider for SpeedTestTracker {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn speed_tests(&self) -> ProviderResult<SpeedTests> {
        let token = secret(&self.token_file, "API token").await?;
        let request = self
            .client
            .get(format!("{}/api/v1/results", self.url))
            .query(&[("per.page", PAGE), ("sort", "-created_at")])
            .header("Accept", "application/json")
            .bearer_auth(token);
        let body = json_capped(request, "speedtest-tracker", MAX_BODY).await?;
        parse_results(&body)
    }
}

/// Reads `GET /api/v1/results`.
///
/// # Errors
///
/// [`ProviderError::Invalid`](paapeos_core::ports::ProviderError::Invalid)
/// when the body has no `data` list.
pub fn parse_results(body: &Value) -> ProviderResult<SpeedTests> {
    let list = expect(body.get("data"), "speedtest-tracker", "result")?;
    let total = body
        .pointer("/meta/total")
        .and_then(Value::as_u64)
        .unwrap_or(list.len() as u64);
    let results = list
        .iter()
        .take(MAX_RESULTS)
        .filter_map(|item| {
            let safe_text = |pointer| {
                text(item, pointer).and_then(|value| paapeos_core::model::clean_reason(&value))
            };
            let at = safe_text("/created_at");
            let download_bits_per_second = item.get("download_bits").and_then(Value::as_u64);
            let upload_bits_per_second = item.get("upload_bits").and_then(Value::as_u64);
            let ping_ms = item
                .get("ping")
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite() && *value >= 0.0);
            if at.is_none()
                && download_bits_per_second.is_none()
                && upload_bits_per_second.is_none()
                && ping_ms.is_none()
            {
                return None;
            }
            Some(SpeedTestResult {
                at,
                download_bits_per_second,
                upload_bits_per_second,
                ping_ms,
                jitter_ms: item
                    .pointer("/data/ping/jitter")
                    .and_then(Value::as_f64)
                    .filter(|value| value.is_finite() && *value >= 0.0),
                server: safe_text("/data/server/name"),
                isp: safe_text("/data/isp"),
                status: safe_text("/status"),
                bytes_downloaded: None,
                bytes_uploaded: None,
                error: None,
            })
        })
        .collect();
    Ok(SpeedTests { results, total })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/speedtest-tracker/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn the_newest_results_are_read_with_speeds_and_server() {
        let tests = parse_results(&fixture("results")).unwrap();
        assert_eq!(tests.total, 42);
        assert_eq!(tests.results.len(), 2);
        let newest = &tests.results[0];
        assert_eq!(newest.at.as_deref(), Some("2026-02-03T04:05:06Z"));
        assert_eq!(newest.download_bits_per_second, Some(940_000_000));
        assert_eq!(newest.upload_bits_per_second, Some(210_000_000));
        assert_eq!(newest.ping_ms, Some(12.5));
        assert_eq!(newest.jitter_ms, Some(1.25));
        assert_eq!(newest.server.as_deref(), Some("Example Fiber"));
        assert_eq!(newest.isp.as_deref(), Some("Example ISP"));
        assert_eq!(newest.status.as_deref(), Some("completed"));
        let older = &tests.results[1];
        assert_eq!(older.at.as_deref(), Some("2026-02-02T04:05:06Z"));
        assert_eq!(older.download_bits_per_second, Some(500_000_000));
        assert_eq!(older.jitter_ms, None);
    }

    #[test]
    fn an_unexpected_answer_is_an_error() {
        assert!(parse_results(&serde_json::json!({})).is_err());
        assert!(parse_results(&serde_json::json!({"data": {}})).is_err());
    }

    #[test]
    fn even_an_oversized_page_returns_only_ten_results() {
        let results = vec![
            serde_json::json!({"created_at":"2026-02-03T04:05:06Z", "ping":-1, "data":{"isp":"a\u{202e}b"}});
            12
        ];
        let parsed = parse_results(&serde_json::json!({"data":results})).unwrap();
        assert_eq!(parsed.total, 12);
        assert_eq!(parsed.results.len(), 10);
        assert_eq!(parsed.results[0].ping_ms, None);
        assert_eq!(parsed.results[0].isp.as_deref(), Some("a b"));
    }
}
