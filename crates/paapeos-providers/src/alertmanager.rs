//! Firing alerts from Alertmanager.

use crate::http::{base, bearer, json, text};
use async_trait::async_trait;
use paapeos_core::model::Alert;
use paapeos_core::ports::{AlertProvider, ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// An [`AlertProvider`] that reads the firing alerts of an Alertmanager
/// through its v2 API (`/api/v2/alerts`).
///
/// # Examples
///
/// ```
/// use paapeos_providers::alertmanager::Alertmanager;
///
/// let alerts = Alertmanager::new(
///     reqwest::Client::new(),
///     "http://alertmanager.homelab.example:9093",
///     &[],
///     &["Watchdog".to_string()],
///     None,
/// );
/// # let _ = alerts;
/// ```
pub struct Alertmanager {
    client: Client,
    url: String,
    filter: Vec<String>,
    ignore: Vec<String>,
    token_file: Option<PathBuf>,
}

impl Alertmanager {
    /// An Alertmanager at `url`. `filter` matchers are passed to its API,
    /// alerts named in `ignore` are dropped, and `token_file`, when set, is
    /// sent as a bearer token.
    pub fn new(
        client: Client,
        url: &str,
        filter: &[String],
        ignore: &[String],
        token_file: Option<PathBuf>,
    ) -> Alertmanager {
        Alertmanager {
            client,
            url: base(url),
            filter: filter.to_vec(),
            ignore: ignore.to_vec(),
            token_file,
        }
    }
}

#[async_trait]
impl AlertProvider for Alertmanager {
    async fn alerts(&self) -> ProviderResult<Vec<Alert>> {
        let mut query: Vec<(&str, &str)> = vec![
            ("active", "true"),
            ("silenced", "false"),
            ("inhibited", "false"),
        ];
        for matcher in &self.filter {
            query.push(("filter", matcher.as_str()));
        }
        let request = self
            .client
            .get(format!("{}/api/v2/alerts", self.url))
            .query(&query);
        let request = bearer(request, self.token_file.as_deref(), "alertmanager token").await?;
        parse_alerts(&json(request, "alertmanager").await?, &self.ignore)
    }
}

fn severity_rank(severity: &str) -> u8 {
    match severity {
        "critical" => 0,
        "error" => 1,
        "warning" => 2,
        "info" => 3,
        _ => 4,
    }
}

/// Reads the `/api/v2/alerts` response, most severe first.
///
/// Alerts whose `alertname` is in `ignore` are dropped.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body is not a JSON list.
///
/// # Examples
///
/// ```
/// use paapeos_providers::alertmanager::parse_alerts;
///
/// let body = serde_json::json!([
///     {"labels": {"alertname": "DiskFull", "severity": "critical"},
///      "annotations": {"summary": "Disk almost full"}},
///     {"labels": {"alertname": "Watchdog", "severity": "none"}}
/// ]);
/// let alerts = parse_alerts(&body, &["Watchdog".to_string()])?;
/// assert_eq!(alerts.len(), 1);
/// assert_eq!(alerts[0].name, "DiskFull");
/// # Ok::<(), paapeos_core::ports::ProviderError>(())
/// ```
pub fn parse_alerts(body: &Value, ignore: &[String]) -> ProviderResult<Vec<Alert>> {
    let items = body.as_array().ok_or_else(|| {
        ProviderError::Invalid("alertmanager: response is not a list".to_string())
    })?;
    let mut alerts: Vec<Alert> = items
        .iter()
        .filter_map(|item| {
            let labels: BTreeMap<String, String> = item
                .get("labels")
                .and_then(Value::as_object)?
                .iter()
                .filter_map(|(key, value)| value.as_str().map(|v| (key.clone(), v.to_string())))
                .collect();
            let name = labels.get("alertname")?.clone();
            if ignore.contains(&name) {
                return None;
            }
            let summary = text(item, "/annotations/summary")
                .or_else(|| text(item, "/annotations/description"))
                .unwrap_or_default();
            Some(Alert {
                severity: labels.get("severity").cloned().unwrap_or_default(),
                summary,
                since: text(item, "/startsAt").unwrap_or_default(),
                name,
                labels,
                ..Alert::default()
            })
        })
        .collect();
    alerts.sort_by(|a, b| {
        severity_rank(&a.severity)
            .cmp(&severity_rank(&b.severity))
            .then(a.since.cmp(&b.since))
    });
    Ok(alerts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sorts_by_severity_and_drops_ignored_alerts() {
        let body = json!([
            {"labels": {"alertname": "Watchdog", "severity": "none"}, "annotations": {}, "startsAt": "2026-01-01T00:00:00Z"},
            {"labels": {"alertname": "DiskFull", "severity": "warning"}, "annotations": {"description": "disk is filling"}, "startsAt": "2026-01-02T00:00:00Z"},
            {"labels": {"alertname": "HostDown", "severity": "critical"}, "annotations": {"summary": "host is down"}, "startsAt": "2026-01-03T00:00:00Z"}
        ]);
        let alerts = parse_alerts(&body, &["Watchdog".to_string()]).unwrap();
        let names: Vec<&str> = alerts.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["HostDown", "DiskFull"]);
        assert_eq!(alerts[0].summary, "host is down");
        assert_eq!(
            alerts[1].summary, "disk is filling",
            "falls back to the description"
        );
    }

    #[test]
    fn rejects_a_non_list_body() {
        assert!(parse_alerts(&json!({"error": "x"}), &[]).is_err());
    }
}
