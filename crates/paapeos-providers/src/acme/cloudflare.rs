//! The challenge's record written through the API of Cloudflare, with an API
//! token that may read the zone and edit its DNS records.
//!
//! **Not tried against the real service**: that takes an account and a public
//! zone. The requests and the answers follow the API's documentation, and the
//! tests run against a server written from it.

use super::dns01::DnsChallenge;
use crate::http::{base, bearer, json};
use async_trait::async_trait;
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::{Client, RequestBuilder};
use serde_json::{json as body, Value};
use std::path::PathBuf;

/// Where the service's API is.
pub const API: &str = "https://api.cloudflare.com/client/v4";

/// The time to live, in seconds, of the records it writes: the least the
/// service takes.
const TTL: u32 = 60;

/// The zones an API token reaches.
pub struct Cloudflare {
    client: Client,
    url: String,
    token_file: PathBuf,
}

impl Cloudflare {
    /// The API at `url` (normally [`API`]), asked with the token in
    /// `token_file`.
    pub fn new(client: Client, url: &str, token_file: PathBuf) -> Cloudflare {
        Cloudflare {
            client,
            url: base(url),
            token_file,
        }
    }

    /// Sends one call and returns its `result`.
    async fn call(&self, request: RequestBuilder) -> ProviderResult<Value> {
        let request = bearer(request, Some(&self.token_file), "Cloudflare API token").await?;
        let mut answer = json(request, "cloudflare").await?;
        if answer["success"].as_bool() != Some(true) {
            return Err(ProviderError::Invalid(
                "cloudflare: the call did not succeed".to_string(),
            ));
        }
        Ok(answer["result"].take())
    }

    /// The `id`s of the entries of a list that `wanted` accepts.
    async fn ids(
        &self,
        path: &str,
        query: &[(&str, &str)],
        wanted: impl Fn(&Value) -> bool,
    ) -> ProviderResult<Vec<String>> {
        let request = self.client.get(format!("{}{path}", self.url)).query(query);
        let result = self.call(request).await?;
        let entries = result.as_array().ok_or_else(|| {
            ProviderError::Invalid("cloudflare: unexpected response, no list".to_string())
        })?;
        Ok(entries
            .iter()
            .filter(|entry| wanted(entry))
            .filter_map(|entry| entry["id"].as_str().map(str::to_string))
            .collect())
    }

    /// The zone that holds `name`: the longest of its suffixes the token
    /// knows as a zone.
    async fn zone(&self, name: &str) -> ProviderResult<String> {
        let mut candidate = name;
        while let Some((_, parent)) = candidate.split_once('.') {
            let named = |entry: &Value| is_named(entry, candidate);
            let zones = self.ids("/zones", &[("name", candidate)], named).await?;
            if let Some(zone) = zones.into_iter().next() {
                return Ok(zone);
            }
            candidate = parent;
        }
        Err(ProviderError::NotFound(format!(
            "cloudflare: the token reaches no zone that holds {name}"
        )))
    }

    /// The `TXT` records at `name` that hold `value`.
    async fn records(&self, zone: &str, name: &str, value: &str) -> ProviderResult<Vec<String>> {
        let query = [("type", "TXT"), ("name", name), ("per_page", "100")];
        let holds = |entry: &Value| {
            // The service may give the text with the quotes of a zone file.
            let content = entry["content"].as_str().unwrap_or_default();
            is_named(entry, name) && content.trim_matches('"') == value
        };
        self.ids(&format!("/zones/{zone}/dns_records"), &query, holds)
            .await
    }
}

fn is_named(entry: &Value, name: &str) -> bool {
    entry["name"]
        .as_str()
        .is_some_and(|found| found.eq_ignore_ascii_case(name))
}

#[async_trait]
impl DnsChallenge for Cloudflare {
    async fn present(&self, name: &str, value: &str) -> ProviderResult<()> {
        let name = name.trim_end_matches('.');
        let zone = self.zone(name).await?;
        // The service refuses a record identical to one it has, as one left
        // by an earlier attempt would be.
        if !self.records(&zone, name, value).await?.is_empty() {
            return Ok(());
        }
        let record = body!({
            "type": "TXT",
            "name": name,
            "content": format!("\"{value}\""),
            "ttl": TTL,
        });
        let request = self
            .client
            .post(format!("{}/zones/{zone}/dns_records", self.url))
            .json(&record);
        self.call(request).await.map(|_| ())
    }

    async fn clean(&self, name: &str, value: &str) -> ProviderResult<()> {
        // Found again rather than remembered, so a restart in between does
        // not leave the record behind.
        let name = name.trim_end_matches('.');
        let zone = self.zone(name).await?;
        for record in self.records(&zone, name, value).await? {
            let url = format!("{}/zones/{zone}/dns_records/{record}", self.url);
            self.call(self.client.delete(url)).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acme::dns01::clean_up;
    use crate::http::{client, HttpSettings};
    use axum::extract::{Path, Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{delete, get};
    use axum::{Json, Router};
    use std::collections::{BTreeMap, HashMap};
    use std::sync::{Arc, Mutex};

    const NAME: &str = "_acme-challenge.example.org";
    const FIRST: &str = "first-value-of-the-challenge-0123456789abcd";
    const SECOND: &str = "second-value-of-the-challenge-0123456789abc";

    /// One zone, `example.org`, its records by id.
    #[derive(Default)]
    struct Zone {
        records: BTreeMap<String, (String, String)>,
        next: u32,
        refuses_delete: bool,
    }

    type Shared = Arc<Mutex<Zone>>;
    type Answer = Result<Json<Value>, StatusCode>;

    fn answer(headers: &HeaderMap, result: Value) -> Answer {
        if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer t0ken") {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(Json(
            body!({"success": true, "errors": [], "result": result}),
        ))
    }

    async fn zones(headers: HeaderMap, Query(query): Query<HashMap<String, String>>) -> Answer {
        let found = if query["name"] == "example.org" {
            body!([{"id": "z1", "name": "example.org"}])
        } else {
            body!([])
        };
        answer(&headers, found)
    }

    async fn list(
        State(zone): State<Shared>,
        headers: HeaderMap,
        Query(query): Query<HashMap<String, String>>,
    ) -> Answer {
        assert_eq!(query["type"], "TXT");
        let records: Vec<Value> = zone
            .lock()
            .unwrap()
            .records
            .iter()
            .filter(|(_, (name, _))| *name == query["name"])
            .map(|(id, (name, content))| body!({"id": id, "name": name, "content": content}))
            .collect();
        answer(&headers, Value::Array(records))
    }

    async fn create(
        State(zone): State<Shared>,
        headers: HeaderMap,
        Json(record): Json<Value>,
    ) -> Answer {
        let ok = answer(&headers, body!({}))?;
        let mut zone = zone.lock().unwrap();
        zone.next += 1;
        let id = format!("r{}", zone.next);
        let text = |key: &str| record[key].as_str().unwrap().to_string();
        zone.records.insert(id, (text("name"), text("content")));
        Ok(ok)
    }

    async fn remove(
        State(zone): State<Shared>,
        headers: HeaderMap,
        Path(id): Path<String>,
    ) -> Answer {
        let ok = answer(&headers, body!({"id": id}))?;
        let mut zone = zone.lock().unwrap();
        if zone.refuses_delete {
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
        zone.records.remove(&id).ok_or(StatusCode::NOT_FOUND)?;
        Ok(ok)
    }

    /// The fake service, an adapter for it and the token file of one test.
    async fn service(files: &tempfile::TempDir, test: &str) -> (Shared, Cloudflare, PathBuf) {
        let zone = Shared::default();
        let app = Router::new()
            .route("/zones", get(zones))
            .route("/zones/z1/dns_records", get(list).post(create))
            .route("/zones/z1/dns_records/{id}", delete(remove))
            .with_state(zone.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let file = files
            .path()
            .join(format!("paapeos-cf-{}-{test}", std::process::id()));
        std::fs::write(&file, "t0ken\n").unwrap();
        let http = client(&HttpSettings::default(), None).unwrap();
        (zone, Cloudflare::new(http, &url, file.clone()), file)
    }

    fn held(zone: &Shared) -> Vec<String> {
        let zone = zone.lock().unwrap();
        zone.records
            .values()
            .map(|(_, content)| content.trim_matches('"').to_string())
            .collect()
    }

    #[tokio::test]
    async fn two_values_at_one_name_are_added_once_and_removed_one_at_a_time() {
        let files = tempfile::TempDir::with_prefix("paapeos-cf-").unwrap();
        let (zone, dns, _) = service(&files, "values").await;
        dns.present(NAME, FIRST).await.unwrap();
        dns.present(&format!("{NAME}."), SECOND).await.unwrap();
        dns.present(NAME, FIRST).await.unwrap();
        assert_eq!(held(&zone), [FIRST, SECOND]);

        dns.clean(NAME, FIRST).await.unwrap();
        assert_eq!(held(&zone), [SECOND]);
        dns.clean(NAME, FIRST).await.unwrap();
        dns.clean(NAME, SECOND).await.unwrap();
        assert_eq!(held(&zone), Vec::<String>::new());
    }

    #[tokio::test]
    async fn a_failed_clean_is_reported_and_fails_nothing() {
        let files = tempfile::TempDir::with_prefix("paapeos-cf-").unwrap();
        let (zone, dns, _) = service(&files, "clean").await;
        dns.present(NAME, FIRST).await.unwrap();
        dns.present(NAME, SECOND).await.unwrap();
        zone.lock().unwrap().refuses_delete = true;

        let left = clean_up(&dns, &[(NAME, FIRST), (NAME, SECOND)]).await;

        assert_eq!(left.len(), 2, "every record is tried: {left:?}");
        assert!(
            left[0].contains(NAME) && left[0].contains("HTTP 500"),
            "{left:?}"
        );
        assert_eq!(held(&zone), [FIRST, SECOND]);
    }

    #[tokio::test]
    async fn a_wrong_token_and_an_unknown_zone_are_said() {
        let files = tempfile::TempDir::with_prefix("paapeos-cf-").unwrap();
        let (zone, dns, file) = service(&files, "wrong").await;
        let error = dns
            .present("_acme-challenge.example.net", FIRST)
            .await
            .unwrap_err();
        assert!(matches!(error, ProviderError::NotFound(_)), "{error}");

        // Read on every call: a changed file is the next call's token.
        std::fs::write(&file, "another").unwrap();
        let error = dns.present(NAME, FIRST).await.unwrap_err();
        assert!(matches!(error, ProviderError::Unauthorized(_)), "{error}");
        assert!(!error.message().contains("another"), "{error}");
        assert_eq!(held(&zone), Vec::<String>::new());
    }
}
