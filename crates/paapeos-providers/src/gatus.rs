//! Health checks from Gatus.

use crate::http::{base, bearer, json, text};
use async_trait::async_trait;
use paapeos_core::model::{time, Check};
use paapeos_core::ports::{CheckProvider, ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

/// A [`CheckProvider`] that reads the health checks of a Gatus instance.
pub struct Gatus {
    client: Client,
    url: String,
    token_file: Option<PathBuf>,
}

impl Gatus {
    /// A Gatus at `url`; `token_file`, when set, is sent as a bearer token.
    pub fn new(client: Client, url: &str, token_file: Option<PathBuf>) -> Gatus {
        Gatus {
            client,
            url: base(url),
            token_file,
        }
    }
}

#[async_trait]
impl CheckProvider for Gatus {
    async fn checks(&self) -> ProviderResult<Vec<Check>> {
        let request = self
            .client
            .get(format!("{}/api/v1/endpoints/statuses", self.url));
        let request = bearer(request, self.token_file.as_deref(), "gatus token").await?;
        parse_checks(&json(request, "gatus").await?)
    }
}

/// Reads `/api/v1/endpoints/statuses`. The newest result of each endpoint counts.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body is not a JSON list.
pub fn parse_checks(body: &Value) -> ProviderResult<Vec<Check>> {
    let items = body
        .as_array()
        .ok_or_else(|| ProviderError::Invalid("gatus: response is not a list".to_string()))?;
    let mut checks: Vec<Check> = items
        .iter()
        .filter_map(|item| {
            let name = text(item, "/name")?;
            let results = item.get("results").and_then(Value::as_array)?;
            let latest = results.last()?;
            let ran = |result: &Value| time::unix(&text(result, "/timestamp")?);
            // The runs are at the interval of the endpoint, which the answer
            // does not tell.
            let before = results.len().checked_sub(2).and_then(|at| results.get(at));
            let every = before.and_then(ran).zip(ran(latest));
            Some(Check {
                group: text(item, "/group").unwrap_or_default(),
                name,
                healthy: latest
                    .get("success")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                response_ms: latest
                    .get("duration")
                    .and_then(Value::as_u64)
                    .map(|nanoseconds| nanoseconds / 1_000_000),
                checked_at: text(latest, "/timestamp"),
                every_seconds: every
                    .map(|(before, last)| last.saturating_sub(before))
                    .filter(|every| *every > 0),
            })
        })
        .collect();
    checks.sort_by(|a, b| a.group.cmp(&b.group).then(a.name.cmp(&b.name)));
    Ok(checks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn takes_the_latest_result_of_each_endpoint() {
        let body = json!([
            {"name": "web", "group": "apps", "key": "apps_web", "results": [
                {"success": false, "duration": 9000000, "timestamp": "2026-01-01T00:00:00Z"},
                {"success": true, "duration": 8417066, "timestamp": "2026-01-01T00:01:00Z"}
            ]},
            {"name": "never-ran", "group": "apps", "key": "apps_never", "results": []}
        ]);
        let checks = parse_checks(&body).unwrap();
        assert_eq!(
            checks.len(),
            1,
            "an endpoint without results is not reported"
        );
        assert!(checks[0].healthy);
        assert_eq!(checks[0].response_ms, Some(8));
        assert_eq!(
            checks[0].checked_at.as_deref(),
            Some("2026-01-01T00:01:00Z")
        );
        assert_eq!(checks[0].every_seconds, Some(60));
    }
}
