//! The one way the project adapters ask a code host: a `GET` that keeps
//! every answer with an `ETag` and asks again with `If-None-Match`, reads
//! at most a bounded body, and stops asking a host that limits the rate
//! until the time the host gives.

use crate::http::{capped_body, next_link, status_error};
use paapeos_core::model::time;
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, ETAG, IF_NONE_MATCH};
use reqwest::{Client, StatusCode, Url};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The largest answer read.
const MAX_BODY: usize = 4 * 1024 * 1024;
/// Most answers kept; past it the cache starts again from nothing.
const MAX_CACHED: usize = 512;
/// How long a limit stops a host that gives no time.
const DEFAULT_PAUSE: Duration = Duration::from_secs(10 * 60);
/// The longest a host's own time is believed.
const MAX_PAUSE: Duration = Duration::from_secs(6 * 60 * 60);

/// How a request says who asks.
#[derive(Clone)]
pub(crate) enum Auth {
    /// No credential: a public repository.
    Anonymous,
    /// `Authorization: Bearer <token>`.
    Bearer(String),
    /// `Authorization: token <token>`.
    Token(String),
}

/// One answer: its JSON, the next page's address and the list's length
/// when the host gave them.
#[derive(Clone)]
pub(crate) struct Page {
    /// The body.
    pub(crate) body: Arc<Value>,
    /// The `rel="next"` address of the `Link` header.
    pub(crate) next: Option<String>,
    /// `X-Total-Count`.
    pub(crate) total: Option<u64>,
}

/// The asker of one host.
pub(crate) struct Fetch {
    client: Client,
    provider: &'static str,
    /// Headers every request carries.
    headers: Vec<(&'static str, &'static str)>,
    cache: Mutex<HashMap<String, (String, Page)>>,
    paused: Mutex<Option<Instant>>,
}

/// How long a rate limit's headers say to wait, with `now` in seconds
/// since 1970: `Retry-After` in seconds, else `X-RateLimit-Reset` (a time)
/// when `X-RateLimit-Remaining` is 0. `None` when they say nothing.
#[must_use]
pub fn pause_of(headers: &HeaderMap, now: u64) -> Option<Duration> {
    let number = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok())
    };
    if let Some(seconds) = number("retry-after") {
        return Some(Duration::from_secs(seconds).min(MAX_PAUSE));
    }
    if number("x-ratelimit-remaining") != Some(0) {
        return None;
    }
    let reset = number("x-ratelimit-reset")?;
    // A second more, so the first request after it is inside the new window.
    Some(Duration::from_secs(reset.saturating_sub(now) + 1).min(MAX_PAUSE))
}

impl Fetch {
    pub(crate) fn new(
        client: Client,
        provider: &'static str,
        headers: Vec<(&'static str, &'static str)>,
    ) -> Fetch {
        Fetch {
            client,
            provider,
            headers,
            cache: Mutex::default(),
            paused: Mutex::default(),
        }
    }

    /// How long this host is still not asked, when it limited the rate.
    pub(crate) fn paused(&self) -> Option<Duration> {
        let until = (*self.paused.lock().unwrap_or_else(PoisonError::into_inner))?;
        until.checked_duration_since(Instant::now())
    }

    fn pause(&self, pause: Duration) {
        let until = Instant::now() + pause;
        let mut paused = self.paused.lock().unwrap_or_else(PoisonError::into_inner);
        if paused.is_none_or(|current| current < until) {
            *paused = Some(until);
        }
    }

    fn limited(&self, pause: Duration) -> ProviderError {
        let minutes = pause.as_secs().div_ceil(60).max(1);
        ProviderError::Unreachable(format!(
            "{}: the host limits how often it is asked; asking again in {minutes} min",
            self.provider
        ))
    }

    /// `GET url`, from the cache when the host says it did not change.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] that names the host and never the address's
    /// query or the credential.
    pub(crate) async fn get(&self, url: Url, auth: &Auth) -> ProviderResult<Page> {
        if let Some(left) = self.paused() {
            return Err(self.limited(left));
        }
        let key = url.as_str().to_string();
        let cached = self
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned();
        let mut request = self.client.get(url);
        for (name, value) in &self.headers {
            request = request.header(*name, *value);
        }
        if !self.headers.iter().any(|(name, _)| *name == "accept") {
            request = request.header(ACCEPT, "application/json");
        }
        let credential = match auth {
            Auth::Anonymous => None,
            Auth::Bearer(token) => Some(format!("Bearer {token}")),
            Auth::Token(token) => Some(format!("token {token}")),
        };
        if let Some(credential) = credential {
            let mut value = HeaderValue::from_str(&credential).map_err(|_| {
                ProviderError::Invalid(format!(
                    "{}: the token file does not hold a token",
                    self.provider
                ))
            })?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        if let Some((etag, _)) = &cached {
            request = request.header(IF_NONE_MATCH, etag);
        }
        let response = request.send().await.map_err(|error| {
            if error.is_timeout() {
                ProviderError::Timeout(format!("{}: timed out", self.provider))
            } else {
                ProviderError::Unreachable(format!("{}: request failed", self.provider))
            }
        })?;
        let status = response.status();
        let headers = response.headers().clone();
        let wait = pause_of(&headers, time::now_unix());
        let refused = status == StatusCode::TOO_MANY_REQUESTS
            || (status == StatusCode::FORBIDDEN && wait.is_some());
        if refused {
            let wait = wait.unwrap_or(DEFAULT_PAUSE);
            self.pause(wait);
            return Err(self.limited(wait));
        }
        if let Some(wait) = wait {
            // The last request the host allows: answered, and no more asked.
            self.pause(wait);
        }
        if status == StatusCode::NOT_MODIFIED {
            if let Some((_, page)) = cached {
                return Ok(page);
            }
        }
        if !status.is_success() {
            return Err(status_error(self.provider, status.as_u16()));
        }
        let body = capped_body(response, self.provider, MAX_BODY).await?;
        let body: Value = serde_json::from_slice(&body).map_err(|_| {
            ProviderError::Invalid(format!("{}: response is not valid JSON", self.provider))
        })?;
        let page = Page {
            body: Arc::new(body),
            next: next_link(&headers),
            total: headers
                .get("x-total-count")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse().ok()),
        };
        if let Some(etag) = headers.get(ETAG).and_then(|value| value.to_str().ok()) {
            let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            if cache.len() >= MAX_CACHED && !cache.contains_key(&key) {
                cache.clear();
            }
            cache.insert(key, (etag.to_string(), page.clone()));
        }
        Ok(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_is_read_from_either_kind_of_header() {
        let mut headers = HeaderMap::new();
        assert_eq!(pause_of(&headers, 100), None);
        headers.insert("x-ratelimit-remaining", "12".parse().unwrap());
        headers.insert("x-ratelimit-reset", "400".parse().unwrap());
        assert_eq!(pause_of(&headers, 100), None);
        headers.insert("x-ratelimit-remaining", "0".parse().unwrap());
        assert_eq!(pause_of(&headers, 100), Some(Duration::from_secs(301)));
        // A reset already past still waits a moment, never a negative time.
        assert_eq!(pause_of(&headers, 900), Some(Duration::from_secs(1)));
        headers.insert("retry-after", "30".parse().unwrap());
        assert_eq!(pause_of(&headers, 100), Some(Duration::from_secs(30)));
        // A host's own time is believed only so far.
        headers.insert("retry-after", "999999999".parse().unwrap());
        assert_eq!(pause_of(&headers, 100), Some(MAX_PAUSE));
    }
}
