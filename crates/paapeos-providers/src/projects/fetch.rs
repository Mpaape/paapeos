//! The one way the project adapters ask a code host: a `GET` that keeps
//! what an adapter uses of every answer with an `ETag` and asks again with
//! `If-None-Match`, reads at most a bounded body, and stops asking a host
//! that limits the rate until the time the host gives.
//!
//! An answer is cut down to the fields its adapter reads (`Shape`)
//! before it is kept or handed over: a code host sends whole users,
//! repositories and descriptions with every item, and none of it is used.
//! What is kept is bounded in bytes, oldest out first.

use crate::http::{next_link, status_error};
use paapeos_core::model::time;
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, ETAG, IF_NONE_MATCH};
use reqwest::{Client, StatusCode, Url};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

/// Most requests one host is sent at the same time, over every
/// repository of every service that asks it. The rest wait their turn.
pub(crate) const AT_ONCE: usize = 4;
/// The largest answer read.
pub(crate) const MAX_BODY: usize = 4 * 1024 * 1024;
/// The most bytes of answers kept, as JSON text, after cutting each down.
const CACHE_BYTES: usize = 4 * 1024 * 1024;
/// An answer larger than this, after cutting down, is not kept.
const CACHE_ENTRY: usize = 512 * 1024;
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

/// What of an answer its adapter reads; the rest is dropped before the
/// answer is kept or handed over.
#[derive(Clone, Copy)]
pub(crate) enum Shape {
    /// The answer is one object, cut down by the function.
    One(fn(&mut Value)),
    /// The answer is a list, each item cut down by the function.
    Each(fn(&mut Value)),
}

impl Shape {
    fn apply(self, body: &mut Value) {
        match (self, body) {
            (Shape::Each(item), Value::Array(items)) => items.iter_mut().for_each(item),
            // Not a list: left for the adapter to refuse.
            (Shape::Each(_), _) => {}
            (Shape::One(whole), body) => whole(body),
        }
    }
}

/// Why an answer was not read.
#[derive(Debug)]
pub(crate) enum Trouble {
    /// The answer is longer than [`MAX_BODY`]: fewer items a page may fit.
    TooLong,
    /// Anything else.
    Failed(ProviderError),
}

/// The answers kept, bounded in bytes; the oldest leaves first.
#[derive(Default)]
pub(crate) struct Kept {
    entries: HashMap<String, (String, Page, usize)>,
    order: VecDeque<String>,
    bytes: usize,
}

impl Kept {
    fn get(&self, key: &str) -> Option<(String, Page)> {
        self.entries
            .get(key)
            .map(|(etag, page, _)| (etag.clone(), page.clone()))
    }

    fn remove(&mut self, key: &str) {
        if let Some((_, _, cost)) = self.entries.remove(key) {
            self.bytes -= cost;
            self.order.retain(|own| own != key);
        }
    }

    /// Keeps `page` under `key`, unless it alone is larger than an entry
    /// may be; makes room by dropping the oldest.
    pub(crate) fn insert(&mut self, key: String, etag: String, page: Page) {
        self.remove(&key);
        let cost = serde_json::to_string(&*page.body).map_or(usize::MAX, |text| text.len());
        if cost > CACHE_ENTRY {
            return;
        }
        while self.bytes + cost > CACHE_BYTES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some((_, _, freed)) = self.entries.remove(&oldest) {
                self.bytes -= freed;
            }
        }
        self.bytes += cost;
        self.order.push_back(key.clone());
        self.entries.insert(key, (etag, page, cost));
    }

    /// How many bytes are kept, and how many answers.
    #[cfg(test)]
    pub(crate) fn size(&self) -> (usize, usize) {
        (self.bytes, self.entries.len())
    }
}

/// What every service that asks the same host shares: a host limits and
/// counts by who asks, not by which `[[services]]` entry asked.
pub(crate) struct HostShare {
    /// The turns of [`AT_ONCE`].
    turns: tokio::sync::Semaphore,
    /// How many repositories are read from this host without a token, over
    /// every service: they share one allowance.
    anonymous: AtomicUsize,
}

/// The shares of the hosts in use, by scheme, host and port.
static HOSTS: OnceLock<Mutex<HashMap<String, Weak<HostShare>>>> = OnceLock::new();

/// The share of the host of `base`: the same for every address of the same
/// scheme, host and port, whatever its path or its capitals. An address
/// that cannot be read gets a share of its own.
fn share_of(base: &str) -> Arc<HostShare> {
    let new = || {
        Arc::new(HostShare {
            turns: tokio::sync::Semaphore::new(AT_ONCE),
            anonymous: AtomicUsize::new(0),
        })
    };
    let Some(key) = Url::parse(base).ok().and_then(|url| {
        Some(format!(
            "{}://{}:{}",
            url.scheme(),
            url.host_str()?.to_ascii_lowercase(),
            url.port_or_known_default()?
        ))
    }) else {
        return new();
    };
    let mut hosts = HOSTS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    hosts.retain(|_, share| share.strong_count() > 0);
    if let Some(share) = hosts.get(&key).and_then(Weak::upgrade) {
        return share;
    }
    let share = new();
    hosts.insert(key, Arc::downgrade(&share));
    share
}

/// The asker of one service's host.
pub(crate) struct Fetch {
    client: Client,
    provider: &'static str,
    /// Headers every request carries.
    headers: Vec<(&'static str, &'static str)>,
    cache: Mutex<Kept>,
    paused: Mutex<Option<Instant>>,
    /// What is shared with the other services of the same host.
    host: Arc<HostShare>,
    /// The repositories this service reads without a token, counted in
    /// the host's share until it is dropped.
    claimed: usize,
}

impl Drop for Fetch {
    fn drop(&mut self) {
        self.host
            .anonymous
            .fetch_sub(self.claimed, Ordering::SeqCst);
    }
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
    /// The asker of the host at `base`, for a service that reads
    /// `anonymous` repositories of it without a token.
    pub(crate) fn new(
        client: Client,
        provider: &'static str,
        headers: Vec<(&'static str, &'static str)>,
        base: &str,
        anonymous: usize,
    ) -> Fetch {
        let host = share_of(base);
        host.anonymous.fetch_add(anonymous, Ordering::SeqCst);
        Fetch {
            client,
            provider,
            headers,
            cache: Mutex::default(),
            paused: Mutex::default(),
            host,
            claimed: anonymous,
        }
    }

    /// How many repositories are read from this host without a token, over
    /// every service that asks it.
    pub(crate) fn anonymous_on_host(&self) -> usize {
        self.host.anonymous.load(Ordering::SeqCst)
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

    /// `GET url`, cut down to `shape`; from the cache when the host says it
    /// did not change.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] that names the host and never the address's
    /// query or the credential.
    pub(crate) async fn get(&self, url: Url, auth: &Auth, shape: Shape) -> ProviderResult<Page> {
        self.try_get(url, auth, shape)
            .await
            .map_err(|trouble| match trouble {
                Trouble::Failed(error) => error,
                Trouble::TooLong => ProviderError::Invalid(format!(
                    "{}: the answer is longer than {MAX_BODY} bytes",
                    self.provider
                )),
            })
    }

    /// As [`get`](Fetch::get), telling an answer that is too long apart, so
    /// a list can be asked for again in smaller pages.
    pub(crate) async fn try_get(
        &self,
        url: Url,
        auth: &Auth,
        shape: Shape,
    ) -> Result<Page, Trouble> {
        self.fetch(url, auth, shape).await
    }

    async fn fetch(&self, url: Url, auth: &Auth, shape: Shape) -> Result<Page, Trouble> {
        let failed = Trouble::Failed;
        // One turn from the request to the end of its answer. Whoever
        // waited is told of a limit the host set meanwhile.
        let _turn = self.host.turns.acquire().await.map_err(|_| {
            failed(ProviderError::Unreachable(format!(
                "{}: no longer asking",
                self.provider
            )))
        })?;
        if let Some(left) = self.paused() {
            return Err(failed(self.limited(left)));
        }
        let key = url.as_str().to_string();
        let cached = self
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key);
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
                failed(ProviderError::Invalid(format!(
                    "{}: the token file does not hold a token",
                    self.provider
                )))
            })?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        if let Some((etag, _)) = &cached {
            request = request.header(IF_NONE_MATCH, etag);
        }
        let dropped = |error: reqwest::Error| {
            failed(if error.is_timeout() {
                ProviderError::Timeout(format!("{}: timed out", self.provider))
            } else {
                ProviderError::Unreachable(format!("{}: request failed", self.provider))
            })
        };
        let mut response = request.send().await.map_err(dropped)?;
        let status = response.status();
        let headers = response.headers().clone();
        let wait = pause_of(&headers, time::now_unix());
        let refused = status == StatusCode::TOO_MANY_REQUESTS
            || (status == StatusCode::FORBIDDEN && wait.is_some());
        if refused {
            let wait = wait.unwrap_or(DEFAULT_PAUSE);
            self.pause(wait);
            return Err(failed(self.limited(wait)));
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
            return Err(failed(status_error(self.provider, status.as_u16())));
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_BODY as u64)
        {
            return Err(Trouble::TooLong);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(dropped)? {
            if bytes.len() + chunk.len() > MAX_BODY {
                return Err(Trouble::TooLong);
            }
            bytes.extend_from_slice(&chunk);
        }
        let mut body: Value = serde_json::from_slice(&bytes).map_err(|_| {
            failed(ProviderError::Invalid(format!(
                "{}: response is not valid JSON",
                self.provider
            )))
        })?;
        drop(bytes);
        shape.apply(&mut body);
        let page = Page {
            body: Arc::new(body),
            next: next_link(&headers),
            total: headers
                .get("x-total-count")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse().ok()),
        };
        if let Some(etag) = headers.get(ETAG).and_then(|value| value.to_str().ok()) {
            self.cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key, etag.to_string(), page.clone());
        }
        Ok(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(bytes: usize) -> Page {
        Page {
            body: Arc::new(Value::String("x".repeat(bytes))),
            next: None,
            total: None,
        }
    }

    #[test]
    fn what_is_kept_is_bounded_in_bytes_and_the_oldest_leaves_first() {
        let mut kept = Kept::default();
        let each = 400 * 1024;
        for number in 0..20 {
            kept.insert(format!("url-{number}"), "\"tag\"".into(), page(each));
            assert!(kept.size().0 <= CACHE_BYTES, "{:?}", kept.size());
        }
        // Ten fit; the first ten made room for the last ten.
        assert_eq!(kept.size().1, 10);
        assert!(kept.get("url-0").is_none() && kept.get("url-9").is_none());
        assert!(kept.get("url-10").is_some() && kept.get("url-19").is_some());
        // The same address again replaces its answer, it does not add one.
        kept.insert("url-19".into(), "\"new\"".into(), page(10));
        assert_eq!(kept.size().1, 10);
        assert_eq!(kept.get("url-19").unwrap().0, "\"new\"");
        // An answer too large to keep is not kept, and drops nothing.
        kept.insert("huge".into(), "\"tag\"".into(), page(CACHE_ENTRY + 1));
        assert!(kept.get("huge").is_none());
        assert_eq!(kept.size().1, 10);
    }

    #[test]
    fn an_answer_is_cut_down_to_what_is_read() {
        fn only_name(item: &mut Value) {
            if let Value::Object(map) = item {
                map.retain(|key, _| key == "name");
            }
        }
        let mut list = serde_json::json!([{"name": "a", "user": {"login": "x"}}, {"name": "b"}]);
        Shape::Each(only_name).apply(&mut list);
        assert_eq!(list, serde_json::json!([{"name": "a"}, {"name": "b"}]));
        // Not a list where one was expected: untouched, for the adapter
        // to refuse as an unexpected answer.
        let mut error = serde_json::json!({"message": "Not Found"});
        Shape::Each(only_name).apply(&mut error);
        assert_eq!(error, serde_json::json!({"message": "Not Found"}));
        let mut one = serde_json::json!({"name": "a", "big": "..."});
        Shape::One(only_name).apply(&mut one);
        assert_eq!(one, serde_json::json!({"name": "a"}));
    }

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
