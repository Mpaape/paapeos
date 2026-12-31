//! Health checks from Uptime Kuma, read from its Prometheus page: it has no
//! REST API.

use crate::exposition::{self, Line};
use crate::http::{base, secret};
use async_trait::async_trait;
use paapeos_core::model::Check;
use paapeos_core::ports::{CheckProvider, ProviderError, ProviderResult};
use reqwest::Client;
use std::collections::HashMap;
use std::path::PathBuf;

/// A [`CheckProvider`] that reads the monitors of an Uptime Kuma.
pub struct UptimeKuma {
    client: Client,
    url: String,
    username: String,
    token_file: PathBuf,
}

impl UptimeKuma {
    /// An Uptime Kuma at `url`. `token_file` holds an API key, sent as the
    /// password of HTTP Basic; `username` is empty with a key, and the login's
    /// user when the file holds its password, while no key was ever made.
    pub fn new(client: Client, url: &str, username: &str, token_file: PathBuf) -> UptimeKuma {
        UptimeKuma {
            client,
            url: base(url),
            username: username.to_string(),
            token_file,
        }
    }
}

#[async_trait]
impl CheckProvider for UptimeKuma {
    async fn checks(&self) -> ProviderResult<Vec<Check>> {
        let key = secret(&self.token_file, "uptime-kuma token").await?;
        let request = self
            .client
            .get(format!("{}/metrics", self.url))
            .basic_auth(&self.username, Some(key));
        let page = exposition::page(request, "uptime-kuma")
            .await
            .map_err(|error| match error {
                ProviderError::NotFound(message) => ProviderError::NotFound(format!(
                    "{message}; Uptime Kuma 3 serves /metrics only with its Prometheus setting switched on"
                )),
                other => other,
            })?;
        parse_checks(&page)
    }
}

/// What tells two monitors apart: the id, or before 2.0 the name and type.
fn key(line: &Line) -> (String, String, String) {
    match line.label("monitor_id") {
        "" => (
            String::new(),
            line.label("monitor_name").to_string(),
            line.label("monitor_type").to_string(),
        ),
        id => (id.to_string(), String::new(), String::new()),
    }
}

/// Reads `/metrics`. A monitor that is pending (2) or under maintenance (3)
/// has no verdict and is left out. Nothing else of a line is kept: the
/// address it monitors can hold credentials.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the page has no `monitor_status` metric.
pub fn parse_checks(page: &str) -> ProviderResult<Vec<Check>> {
    if !page.contains("monitor_status") {
        return Err(ProviderError::Invalid(
            "uptime-kuma: unexpected response, no monitor_status metric".to_string(),
        ));
    }
    let lines = exposition::parse(page);
    let times: HashMap<_, f64> = lines
        .iter()
        .filter(|line| line.metric == "monitor_response_time" && line.value >= 0.0)
        .map(|line| (key(line), line.value))
        .collect();
    let mut checks: Vec<Check> = lines
        .iter()
        .filter(|line| line.metric == "monitor_status")
        .filter_map(|line| {
            let healthy = if line.value == 1.0 {
                true
            } else if line.value == 0.0 {
                false
            } else {
                return None;
            };
            let name = line.label("monitor_name");
            (!name.is_empty()).then(|| Check {
                group: String::new(),
                name: name.to_string(),
                healthy,
                // A finite, non-negative number of milliseconds.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                response_ms: times.get(&key(line)).map(|ms| ms.round() as u64),
                checked_at: None,
                every_seconds: None,
            })
        })
        .collect();
    checks.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(checks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{header, HeaderMap, StatusCode};
    use axum::routing::get;
    use axum::Router;

    const FIXTURE: &str = include_str!("../tests/fixtures/uptime-kuma/metrics.txt");

    #[test]
    fn up_and_down_are_verdicts_pending_and_maintenance_are_not() {
        let checks = parse_checks(FIXTURE).unwrap();
        let seen: Vec<(&str, bool, Option<u64>)> = checks
            .iter()
            .map(|c| (c.name.as_str(), c.healthy, c.response_ms))
            .collect();
        assert_eq!(
            seen,
            [
                ("Nobody home", false, None),
                ("Web \"main\", {eu}", true, Some(15)),
            ]
        );
        let json = serde_json::to_string(&checks).unwrap();
        assert!(
            !json.contains("127.0.0.1") && !json.contains("hunter2"),
            "{json}"
        );
    }

    #[test]
    fn a_1_x_page_is_joined_by_name_and_type() {
        let page = "monitor_status{monitor_name=\"a\",monitor_type=\"http\"} 1\n\
                    monitor_status{monitor_name=\"a\",monitor_type=\"ping\"} 1\n\
                    monitor_response_time{monitor_name=\"a\",monitor_type=\"ping\"} 3\n\
                    monitor_response_time{monitor_name=\"a\",monitor_type=\"http\"} NaN\n";
        let checks = parse_checks(page).unwrap();
        let times: Vec<Option<u64>> = checks.iter().map(|c| c.response_ms).collect();
        assert_eq!(times, [None, Some(3)]);
    }

    #[test]
    fn another_page_is_an_error_and_no_monitor_is_an_empty_list() {
        assert!(parse_checks("<html>sign in</html>").is_err());
        assert!(parse_checks("# TYPE monitor_status gauge\n")
            .unwrap()
            .is_empty());
    }

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    #[tokio::test]
    async fn the_key_is_the_password_of_an_empty_user() {
        let app = Router::new().route(
            "/metrics",
            get(|headers: HeaderMap| async move {
                // ":uk1_key" in base64.
                let sent = headers.get(header::AUTHORIZATION);
                if sent.is_some_and(|value| value == "Basic OnVrMV9rZXk=") {
                    (StatusCode::OK, FIXTURE)
                } else {
                    (StatusCode::UNAUTHORIZED, "")
                }
            }),
        );
        let url = serve(app).await;
        let dir = tempfile::TempDir::with_prefix("paapeos-kuma-").unwrap();
        let dir = dir.path().join("d");
        std::fs::create_dir_all(&dir).unwrap();
        let (good, bad) = (dir.join("good"), dir.join("bad"));
        std::fs::write(&good, "uk1_key\n").unwrap();
        std::fs::write(&bad, "wrong").unwrap();

        let kuma = UptimeKuma::new(Client::new(), &url, "", good.clone());
        assert_eq!(kuma.checks().await.unwrap().len(), 2);
        let refused = UptimeKuma::new(Client::new(), &url, "", bad);
        assert!(matches!(
            refused.checks().await,
            Err(ProviderError::Unauthorized(_))
        ));
        let elsewhere = UptimeKuma::new(Client::new(), &format!("{url}/kuma"), "", good);
        let error = elsewhere.checks().await.unwrap_err();
        assert!(matches!(error, ProviderError::NotFound(_)));
        assert!(error.to_string().contains("Prometheus setting"), "{error}");
    }
}
