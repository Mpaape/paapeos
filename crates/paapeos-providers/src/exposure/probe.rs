//! Asks a service's page once, without credentials, and reads what it
//! shows (ADR 33): whether it asks for sign-in, whether it looks like an
//! administration page, whether it has a password field. One `GET` to an
//! address the configuration already names; redirects are read, not
//! followed; at most 64 KiB of the answer is read.

use crate::http::HttpSettings;
use paapeos_core::async_trait;
use paapeos_core::exposure::reach::{PageProbe, PageProber};
use reqwest::Client;
use std::time::Duration;

/// The most of a page that is read.
const PAGE_MAX: usize = 64 * 1024;

/// Words of a path or a title that say "administration".
const ADMIN: [&str; 6] = [
    "admin",
    "dashboard",
    "control panel",
    "console",
    "setup",
    "management",
];
/// Words of a redirect that say "sign in".
const SIGN_IN: [&str; 7] = [
    "login", "signin", "sign-in", "sign_in", "auth", "sso", "oauth",
];

/// Probes pages with the time limit of `[http]`.
pub struct HttpProbe {
    client: Result<Client, String>,
}

impl HttpProbe {
    /// A probe with `http`'s time limit.
    #[must_use]
    pub fn new(http: &HttpSettings) -> HttpProbe {
        // The page's certificate is checked elsewhere (what it serves):
        // here it is read whatever its certificate, and nothing is sent
        // but the request line and the usual headers.
        let client = Client::builder()
            .timeout(Duration::from_secs(http.timeout_seconds.max(1)))
            .redirect(reqwest::redirect::Policy::none())
            .danger_accept_invalid_certs(true)
            .user_agent(concat!("paapeos/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| e.to_string());
        HttpProbe { client }
    }
}

/// What a page shows, from its status, its redirect and the start of its
/// body.
#[must_use]
pub fn read_page(url: &str, status: u16, location: Option<&str>, body: &str) -> PageProbe {
    let lower = body.to_ascii_lowercase();
    let password_field = lower.contains("type=\"password\"")
        || lower.contains("type='password'")
        || lower.contains("type=password");
    let title = lower
        .split_once("<title")
        .and_then(|(_, rest)| rest.split_once('>'))
        .and_then(|(_, rest)| rest.split_once("</title"))
        .map(|(title, _)| title.to_string())
        .unwrap_or_default();
    let path = url
        .split_once("://")
        .and_then(|(_, rest)| rest.split_once('/'))
        .map(|(_, path)| path.to_ascii_lowercase())
        .unwrap_or_default();
    let admin = ADMIN
        .iter()
        .any(|word| title.contains(word) || path.contains(word));
    let asks_sign_in = match status {
        401 | 407 => Some(true),
        403 => Some(true),
        300..=399 => Some(location.is_some_and(|to| {
            let to = to.to_ascii_lowercase();
            SIGN_IN.iter().any(|word| to.contains(word))
        })),
        200..=299 => Some(password_field),
        _ => None,
    };
    PageProbe {
        url: url.to_string(),
        answers: true,
        status: Some(status),
        plain_http: url.starts_with("http://"),
        asks_sign_in,
        admin,
        password_field,
        error: None,
    }
}

#[async_trait]
impl PageProber for HttpProbe {
    async fn probe(&self, url: &str) -> PageProbe {
        let failed = |error: String| PageProbe {
            url: url.to_string(),
            plain_http: url.starts_with("http://"),
            error: Some(error),
            ..PageProbe::default()
        };
        let client = match &self.client {
            Ok(client) => client,
            Err(error) => return failed(error.clone()),
        };
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return failed("not an address".into());
        }
        let mut response = match client.get(url).send().await {
            Ok(response) => response,
            Err(error) => {
                return failed(if error.is_timeout() {
                    "timed out".into()
                } else {
                    "no answer".into()
                })
            }
        };
        let status = response.status().as_u16();
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let mut body: Vec<u8> = Vec::new();
        while body.len() < PAGE_MAX {
            match response.chunk().await {
                Ok(Some(chunk)) => body.extend_from_slice(&chunk),
                _ => break,
            }
        }
        body.truncate(PAGE_MAX);
        read_page(
            url,
            status,
            location.as_deref(),
            &String::from_utf8_lossy(&body),
        )
    }
}
