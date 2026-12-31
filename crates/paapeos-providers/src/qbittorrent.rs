//! Speeds and active torrents of a qBittorrent client, through its Web API v2.
//!
//! With `token_file` (the password) and `options.username`, paapeOS signs in
//! at `POST /api/v2/auth/login` and keeps the `SID` cookie it gets, signing in
//! again when the client forgets it. Without them it asks directly, which
//! works when the client lets the paapeOS address in without a login
//! ("bypass authentication for clients in whitelisted IP subnets").

use crate::http::{base, expect, secret, status_error, text};
use async_trait::async_trait;
use paapeos_core::model::{Download, Downloads, Transfer};
use paapeos_core::ports::{DownloadProvider, ProviderError, ProviderResult};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde_json::Value;
use std::path::PathBuf;
use tokio::sync::Mutex;

/// Torrents read.
const LIMIT: usize = 50;
/// What the client says for "no estimate": 100 days.
const NO_ESTIMATE: u64 = 8_640_000;

/// The name and the password file to sign in with.
#[derive(Debug, Clone)]
pub struct Login {
    /// The Web UI user.
    pub username: String,
    /// File holding its password.
    pub password_file: PathBuf,
}

/// A qBittorrent client.
pub struct QBittorrent {
    client: Client,
    url: String,
    name: String,
    login: Option<Login>,
    session: Mutex<Option<String>>,
}

impl QBittorrent {
    /// A client at `url`; `login` when it asks for one.
    pub fn new(client: Client, url: &str, name: Option<&str>, login: Option<Login>) -> QBittorrent {
        QBittorrent {
            client,
            url: base(url),
            name: name.unwrap_or("qBittorrent").to_string(),
            login,
            session: Mutex::new(None),
        }
    }

    /// Signs in and returns the session cookie.
    async fn sign_in(&self, login: &Login) -> ProviderResult<String> {
        let password = secret(&login.password_file, "qBittorrent password").await?;
        let response = self
            .client
            .post(format!("{}/api/v2/auth/login", self.url))
            // The client refuses a login whose Referer is not its own address.
            .header(reqwest::header::REFERER, &self.url)
            .form(&[
                ("username", login.username.as_str()),
                ("password", &password),
            ])
            .send()
            .await
            .map_err(|_| ProviderError::Unreachable("qbittorrent: connection failed".into()))?;
        if !response.status().is_success() {
            return Err(status_error("qbittorrent", response.status().as_u16()));
        }
        let cookie = response
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .find_map(session_cookie);
        let body = response.text().await.unwrap_or_default();
        match cookie {
            Some(cookie) if body.trim() == "Ok." => Ok(cookie),
            _ => Err(ProviderError::Unauthorized(
                "qbittorrent: the user name or the password was refused".into(),
            )),
        }
    }

    async fn send(&self, request: RequestBuilder, cookie: Option<&str>) -> ProviderResult<Value> {
        let request = match cookie {
            Some(cookie) => request.header(reqwest::header::COOKIE, cookie),
            None => request,
        };
        let response = request.send().await.map_err(|error| {
            if error.is_timeout() {
                ProviderError::Timeout("qbittorrent: timed out".into())
            } else {
                ProviderError::Unreachable("qbittorrent: connection failed".into())
            }
        })?;
        if response.status() != StatusCode::OK {
            return Err(status_error("qbittorrent", response.status().as_u16()));
        }
        response
            .json::<Value>()
            .await
            .map_err(|_| ProviderError::Invalid("qbittorrent: response is not valid JSON".into()))
    }

    /// Asks `path`, signing in first when needed and once more when the
    /// session expired (HTTP 403).
    async fn get(&self, path: &str, query: &[(&str, &str)]) -> ProviderResult<Value> {
        let build = || self.client.get(format!("{}{path}", self.url)).query(query);
        let Some(login) = &self.login else {
            return self.send(build(), None).await;
        };
        let mut session = self.session.lock().await;
        if session.is_none() {
            *session = Some(self.sign_in(login).await?);
        }
        match self.send(build(), session.as_deref()).await {
            Err(ProviderError::Unauthorized(_)) => {
                *session = Some(self.sign_in(login).await?);
                self.send(build(), session.as_deref()).await
            }
            other => other,
        }
    }
}

/// `SID=...` out of a `Set-Cookie` header.
fn session_cookie(header: &str) -> Option<String> {
    let pair = header.split(';').next()?.trim();
    let (name, value) = pair.split_once('=')?;
    (name.trim() == "SID" && !value.is_empty()).then(|| pair.to_string())
}

#[async_trait]
impl DownloadProvider for QBittorrent {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn downloads(&self) -> ProviderResult<Downloads> {
        let limit = LIMIT.to_string();
        let transfer = self.get("/api/v2/transfer/info", &[]).await?;
        let torrents = self
            .get(
                "/api/v2/torrents/info",
                &[
                    ("filter", "active"),
                    ("sort", "dlspeed"),
                    ("reverse", "true"),
                    ("limit", &limit),
                ],
            )
            .await?;
        let mut downloads = parse_downloads(&transfer, &torrents)?;
        for item in &mut downloads.items {
            item.url = Some(self.url.clone());
        }
        Ok(downloads)
    }
}

fn whole(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64)
}

/// Reads `GET /api/v2/transfer/info` and `GET /api/v2/torrents/info`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the transfer has no speeds or the
/// torrents are not a list.
pub fn parse_downloads(transfer: &Value, torrents: &Value) -> ProviderResult<Downloads> {
    let speed = |key: &str| {
        whole(transfer.get(key)).ok_or_else(|| {
            ProviderError::Invalid(format!("qbittorrent: unexpected response, no {key}"))
        })
    };
    let transfer = Transfer {
        download_bytes_per_second: speed("dl_info_speed")?,
        upload_bytes_per_second: speed("up_info_speed")?,
    };
    let items: Vec<Download> = expect(Some(torrents), "qbittorrent", "torrent")?
        .iter()
        .filter_map(|item| {
            let state = text(item, "/state").unwrap_or_default();
            let issue = matches!(state.as_str(), "error" | "missingFiles").then(|| state.clone());
            Some(Download {
                title: text(item, "/name")?,
                progress_percent: item
                    .get("progress")
                    .and_then(Value::as_f64)
                    .map(|done| (done * 100.0).clamp(0.0, 100.0)),
                size_bytes: whole(item.get("size")),
                eta_seconds: whole(item.get("eta")).filter(|eta| *eta < NO_ESTIMATE),
                download_bytes_per_second: whole(item.get("dlspeed")),
                state,
                issue,
                url: None,
                picture: None,
            })
        })
        .collect();
    Ok(Downloads {
        transfer: Some(transfer),
        total: items.len() as u64,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::Health;

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/qbittorrent/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn speeds_and_active_torrents_are_read() {
        let downloads = parse_downloads(&fixture("transfer"), &fixture("torrents")).unwrap();
        let transfer = downloads.transfer.unwrap();
        assert_eq!(transfer.download_bytes_per_second, 2_500_000);
        assert_eq!(transfer.upload_bytes_per_second, 120_000);
        assert_eq!(downloads.total, 2);
        let first = &downloads.items[0];
        assert_eq!(first.title, "some.linux.distro.iso");
        assert_eq!(first.progress_percent, Some(42.0));
        assert_eq!(first.eta_seconds, Some(600));
        assert_eq!(first.download_bytes_per_second, Some(2_400_000));
        assert_eq!(first.health(), Health::Up);
        let broken = &downloads.items[1];
        assert_eq!(broken.eta_seconds, None, "8640000 means no estimate");
        assert_eq!(broken.issue.as_deref(), Some("missingFiles"));
    }

    #[test]
    fn an_unexpected_answer_is_an_error() {
        assert!(parse_downloads(&serde_json::json!({}), &fixture("torrents")).is_err());
        assert!(parse_downloads(&fixture("transfer"), &serde_json::json!({})).is_err());
    }

    #[test]
    fn the_session_cookie_is_read_from_set_cookie() {
        assert_eq!(
            session_cookie("SID=abc123; HttpOnly; SameSite=Strict; path=/").as_deref(),
            Some("SID=abc123")
        );
        assert_eq!(session_cookie("other=1; path=/"), None);
        assert_eq!(session_cookie("SID=; path=/"), None);
    }
}
