//! The challenge's record written through an
//! [acme-dns](https://github.com/joohoi/acme-dns) server. The owner points
//! `_acme-challenge.<name>` there with a `CNAME`, once, so paapeOS holds no
//! credential of the real zone: only of one subdomain that answers challenges.
//!
//! acme-dns has no call to delete. It keeps the last two values of a
//! subdomain, which is what a domain and its wildcard need, and the next
//! challenge writes over them.

use super::dns01::DnsChallenge;
use crate::http::{base, json, secret, text};
use async_trait::async_trait;
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::Client;
use std::path::PathBuf;

/// One account of an acme-dns server.
pub struct AcmeDns {
    client: Client,
    url: String,
    username: String,
    subdomain: String,
    token_file: PathBuf,
}

impl AcmeDns {
    /// The account `username` of the server at `url`, which writes
    /// `subdomain`; `token_file` holds its password. The three come from the
    /// server's `/register`.
    pub fn new(
        client: Client,
        url: &str,
        username: &str,
        subdomain: &str,
        token_file: PathBuf,
    ) -> AcmeDns {
        AcmeDns {
            client,
            url: base(url),
            username: username.to_string(),
            subdomain: subdomain.to_string(),
            token_file,
        }
    }
}

#[async_trait]
impl DnsChallenge for AcmeDns {
    /// The name is not sent: the account writes its own subdomain, and the
    /// owner's `CNAME` leads there.
    async fn present(&self, _name: &str, value: &str) -> ProviderResult<()> {
        let key = secret(&self.token_file, "acme-dns password").await?;
        let request = self
            .client
            .post(format!("{}/update", self.url))
            .header("X-Api-User", &self.username)
            .header("X-Api-Key", key)
            .json(&serde_json::json!({ "subdomain": self.subdomain, "txt": value }));
        let answer = json(request, "acme-dns").await?;
        if text(&answer, "/txt").as_deref() != Some(value) {
            return Err(ProviderError::Invalid(
                "acme-dns: the answer does not show the value written".to_string(),
            ));
        }
        Ok(())
    }

    /// Does nothing: the server has no call to delete.
    async fn clean(&self, _name: &str, _value: &str) -> ProviderResult<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{client, HttpSettings};
    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::post;
    use axum::{Json, Router};
    use serde_json::{json as body, Value};
    use std::sync::{Arc, Mutex};

    const NAME: &str = "_acme-challenge.example.org";
    const FIRST: &str = "first-value-of-the-challenge-0123456789abcd";
    const SECOND: &str = "second-value-of-the-challenge-0123456789abc";

    /// The values of the one subdomain: the server keeps the last two.
    type Values = Arc<Mutex<Vec<String>>>;

    async fn update(
        State(values): State<Values>,
        headers: HeaderMap,
        Json(sent): Json<Value>,
    ) -> Result<Json<Value>, StatusCode> {
        let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
        if header("x-api-user") != Some("user-1") || header("x-api-key") != Some("s3cret") {
            return Err(StatusCode::UNAUTHORIZED);
        }
        assert_eq!(sent["subdomain"], "sub-1");
        let txt = sent["txt"].as_str().unwrap().to_string();
        let mut values = values.lock().unwrap();
        values.push(txt.clone());
        if values.len() > 2 {
            values.remove(0);
        }
        Ok(Json(body!({ "txt": txt })))
    }

    #[tokio::test]
    async fn two_values_are_kept_and_the_password_is_read_on_every_call() {
        let values = Values::default();
        let app = Router::new()
            .route("/update", post(update))
            .with_state(values.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let file = std::env::temp_dir().join(format!("paapeos-acmedns-{}", std::process::id()));
        std::fs::write(&file, "s3cret\n").unwrap();
        let http = client(&HttpSettings::default(), None).unwrap();
        let dns = AcmeDns::new(http, &url, "user-1", "sub-1", file.clone());

        dns.present(NAME, FIRST).await.unwrap();
        dns.present(NAME, SECOND).await.unwrap();
        dns.clean(NAME, FIRST).await.unwrap();
        assert_eq!(*values.lock().unwrap(), [FIRST, SECOND]);

        std::fs::write(&file, "another").unwrap();
        let error = dns.present(NAME, FIRST).await.unwrap_err();
        assert!(matches!(error, ProviderError::Unauthorized(_)), "{error}");
        assert!(!error.message().contains("another"), "{error}");
        std::fs::remove_file(file).unwrap();
    }
}
