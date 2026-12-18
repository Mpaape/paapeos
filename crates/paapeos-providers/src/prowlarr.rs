//! Indexers of a Prowlarr indexer manager, through its v1 API and an API key
//! sent as `X-Api-Key`.
//!
//! Reads `GET /api/v1/indexer` for the configured indexers,
//! `GET /api/v1/indexerstatus` for the ones that failed and
//! `GET /api/v1/health` for the warnings and errors it reports.

use crate::http::{base, expect, json, secret, text};
use async_trait::async_trait;
use paapeos_core::model::{IndexerFailure, Indexers};
use paapeos_core::ports::{IndexerProvider, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

/// A Prowlarr server.
pub struct Prowlarr {
    client: Client,
    url: String,
    name: String,
    key_file: PathBuf,
}

impl Prowlarr {
    /// A server at `url`, asked with the API key in `key_file`.
    pub fn new(client: Client, url: &str, name: Option<&str>, key_file: PathBuf) -> Prowlarr {
        Prowlarr {
            client,
            url: base(url),
            name: name.unwrap_or("Prowlarr").to_string(),
            key_file,
        }
    }

    async fn get(&self, path: &str) -> ProviderResult<Value> {
        let key = secret(&self.key_file, "API key").await?;
        let request = self
            .client
            .get(format!("{}{path}", self.url))
            .header("X-Api-Key", key);
        json(request, "prowlarr").await
    }
}

#[async_trait]
impl IndexerProvider for Prowlarr {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn indexers(&self) -> ProviderResult<Indexers> {
        let (indexers, statuses, health) = futures::try_join!(
            self.get("/api/v1/indexer"),
            self.get("/api/v1/indexerstatus"),
            self.get("/api/v1/health"),
        )?;
        parse_indexers(&indexers, &statuses, &health)
    }
}

/// Reads `GET /api/v1/indexer`, `GET /api/v1/indexerstatus` and
/// `GET /api/v1/health`.
///
/// # Errors
///
/// [`ProviderError::Invalid`](paapeos_core::ports::ProviderError::Invalid)
/// when an answer is not the list the API returns.
pub fn parse_indexers(
    indexers: &Value,
    statuses: &Value,
    health: &Value,
) -> ProviderResult<Indexers> {
    let list = expect(Some(indexers), "prowlarr", "indexer")?;
    let statuses = expect(Some(statuses), "prowlarr", "indexer status")?;
    let health = expect(Some(health), "prowlarr", "health")?;
    let mut status_by_id: HashMap<u64, &Value> = HashMap::new();
    for status in statuses {
        if let Some(id) = status.get("indexerId").and_then(Value::as_u64) {
            status_by_id.entry(id).or_insert(status);
        }
    }
    let mut total = 0_u64;
    let mut enabled = 0_u64;
    let mut failing = Vec::new();
    for item in list {
        let Some(id) = item.get("id").and_then(Value::as_u64) else {
            continue;
        };
        total += 1;
        if item.get("enable").and_then(Value::as_bool) == Some(true) {
            enabled += 1;
        }
        // The status list is authoritative; the indexer record embeds the
        // same object on versions that fill it.
        let status = status_by_id
            .get(&id)
            .copied()
            .or_else(|| item.get("status").filter(|status| status.is_object()));
        let Some(status) = status else {
            continue;
        };
        let disabled_until = text(status, "/disabledTill");
        let last_failure =
            text(status, "/mostRecentFailure").or_else(|| text(status, "/initialFailure"));
        if disabled_until.is_none() && last_failure.is_none() {
            continue;
        }
        let name = text(item, "/name").unwrap_or_else(|| format!("Indexer {id}"));
        failing.push(IndexerFailure {
            name,
            disabled_until,
            last_failure,
        });
    }
    let issues = health
        .iter()
        .filter(|item| text(item, "/type").as_deref() != Some("ok"))
        .filter_map(|item| text(item, "/message"))
        .collect();
    Ok(Indexers {
        enabled,
        total,
        failing,
        issues,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/prowlarr/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn indexers_count_enabled_and_failing_ones() {
        let parsed = parse_indexers(
            &fixture("indexers"),
            &fixture("statuses"),
            &fixture("health"),
        )
        .unwrap();
        assert_eq!(parsed.total, 4);
        assert_eq!(parsed.enabled, 3);
        assert_eq!(parsed.failing.len(), 2);
        assert_eq!(parsed.failing[0].name, "Alpha Tracker");
        assert_eq!(
            parsed.failing[0].disabled_until.as_deref(),
            Some("2026-01-02T03:04:05Z")
        );
        assert_eq!(
            parsed.failing[0].last_failure.as_deref(),
            Some("2026-01-02T02:00:00Z")
        );
        // The embedded status is read when the status list has no entry.
        assert_eq!(parsed.failing[1].name, "Delta");
        assert_eq!(parsed.failing[1].disabled_until, None);
        assert_eq!(
            parsed.failing[1].last_failure.as_deref(),
            Some("2026-01-01T00:00:00Z")
        );
        assert_eq!(
            parsed.issues,
            vec![
                "Indexer 'Gamma' is disabled".to_string(),
                "Applications are unavailable".to_string()
            ]
        );
    }

    #[test]
    fn an_unexpected_answer_is_an_error() {
        let empty = serde_json::json!({});
        assert!(parse_indexers(&empty, &fixture("statuses"), &fixture("health")).is_err());
        assert!(parse_indexers(&fixture("indexers"), &empty, &fixture("health")).is_err());
        assert!(parse_indexers(&fixture("indexers"), &fixture("statuses"), &empty).is_err());
    }
}
