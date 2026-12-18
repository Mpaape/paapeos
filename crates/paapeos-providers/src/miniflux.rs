//! What a Miniflux feed reader has not read yet, through its REST API v1,
//! with an API key sent as `X-Auth-Token`.
//!
//! Written from Miniflux's official REST API reference
//! (`internal/api/README.md` in <https://github.com/miniflux/v2>, linked from
//! <https://miniflux.app/docs/api.html>; the reference of the releases after
//! 2.3.6):
//!
//! - `GET /v1/feeds/counters`: `unreads`, feed id to unread count (a feed
//!   with none is missing).
//! - `GET /v1/feeds`: each feed's `id`, `title`, `category.title` and
//!   `parsing_error_count`. The feed objects also carry the credentials
//!   Miniflux uses to fetch them (`username`, `password`, `cookie`): they
//!   are never kept.
//! - `GET /v1/entries?status=unread&order=published_at&direction=desc&limit=N`:
//!   `total` and `entries[]` with `title`, `url`, `published_at`,
//!   `reading_time` and `feed.title`.

use crate::http::{base, json_capped, secret};
use async_trait::async_trait;
use paapeos_core::personal::news::{FeedUnread, Headline, News};
use paapeos_core::ports::{NewsProvider, ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

/// The adapter's name, in errors.
const NAME: &str = "miniflux";
/// Unread entries listed.
const HEADLINES: &str = "10";
/// Feeds listed; the total still counts every feed.
const FEEDS: usize = 20;
/// The longest answer read.
const ANSWER_MAX: usize = 4 * 1024 * 1024;
/// The longest title kept.
const TITLE_MAX: usize = 200;

/// A Miniflux server.
pub struct Miniflux {
    client: Client,
    url: String,
    name: String,
    key_file: PathBuf,
}

impl Miniflux {
    /// A server at `url`, asked with the API key in `key_file`.
    pub fn new(client: Client, url: &str, name: Option<&str>, key_file: PathBuf) -> Miniflux {
        Miniflux {
            client,
            url: base(url),
            name: name.unwrap_or("News").to_string(),
            key_file,
        }
    }

    async fn get(&self, key: &str, path: &str, query: &[(&str, &str)]) -> ProviderResult<Value> {
        let request = self
            .client
            .get(format!("{}{path}", self.url))
            .query(query)
            .header("X-Auth-Token", key);
        json_capped(request, NAME, ANSWER_MAX).await
    }
}

#[async_trait]
impl NewsProvider for Miniflux {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn news(&self) -> ProviderResult<News> {
        // Read on every call, so a rotated key is picked up.
        let key = secret(&self.key_file, "API key").await?;
        let (counters, feeds, entries) = futures::try_join!(
            self.get(&key, "/v1/feeds/counters", &[]),
            self.get(&key, "/v1/feeds", &[]),
            self.get(
                &key,
                "/v1/entries",
                &[
                    ("status", "unread"),
                    ("order", "published_at"),
                    ("direction", "desc"),
                    ("limit", HEADLINES),
                ]
            ),
        )?;
        join(
            &parse_counters(&counters)?,
            &parse_feeds(&feeds)?,
            parse_entries(&entries)?,
        )
    }
}

/// A text of the answer, cut to [`TITLE_MAX`] characters and without
/// control characters; `None` when empty.
fn clean(value: Option<&Value>) -> Option<String> {
    let text: String = value?
        .as_str()?
        .chars()
        .filter(|c| !c.is_control())
        .take(TITLE_MAX)
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// `unreads` of `GET /v1/feeds/counters`: feed id to unread count.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the answer has no `unreads` object.
pub fn parse_counters(body: &Value) -> ProviderResult<HashMap<u64, u64>> {
    let unreads = body
        .get("unreads")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            ProviderError::Invalid(format!("{NAME}: unexpected response, no unread counters"))
        })?;
    Ok(unreads
        .iter()
        .filter_map(|(id, count)| Some((id.parse().ok()?, count.as_u64()?)))
        .collect())
}

/// A feed of `GET /v1/feeds`: only what paapeOS shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedFeed {
    /// Its id, the key of the counters.
    pub id: u64,
    /// Its title.
    pub title: String,
    /// Its category's title.
    pub category: Option<String>,
    /// Whether its last refreshes failed.
    pub failing: bool,
}

/// The feeds of `GET /v1/feeds`, without the credentials they carry.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the answer is not a list.
pub fn parse_feeds(body: &Value) -> ProviderResult<Vec<ListedFeed>> {
    let items = body.as_array().ok_or_else(|| {
        ProviderError::Invalid(format!("{NAME}: unexpected response, no feed list"))
    })?;
    Ok(items
        .iter()
        .filter_map(|feed| {
            Some(ListedFeed {
                id: feed.get("id")?.as_u64()?,
                title: clean(feed.get("title"))?,
                category: clean(feed.pointer("/category/title")),
                failing: feed
                    .get("parsing_error_count")
                    .and_then(Value::as_u64)
                    .is_some_and(|count| count > 0),
            })
        })
        .collect())
}

/// The headlines of `GET /v1/entries`, and its `total`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the answer has no `entries` list.
pub fn parse_entries(body: &Value) -> ProviderResult<(u64, Vec<Headline>)> {
    let entries = body
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ProviderError::Invalid(format!("{NAME}: unexpected response, no entry list"))
        })?;
    let headlines = entries
        .iter()
        .filter_map(|entry| {
            Some(Headline {
                title: clean(entry.get("title"))?,
                url: entry
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|url| {
                        (url.starts_with("https://") || url.starts_with("http://"))
                            && url.len() <= 2048
                            && !url.chars().any(char::is_control)
                    })
                    .map(str::to_string),
                feed: clean(entry.pointer("/feed/title")).unwrap_or_default(),
                published: clean(entry.get("published_at")),
                minutes: entry.get("reading_time").and_then(Value::as_u64),
            })
        })
        .collect();
    let total = body.get("total").and_then(Value::as_u64).unwrap_or(0);
    Ok((total, headlines))
}

/// The feeds with unread entries, most first, joined to their counts; the
/// unread total of every feed, listed or not.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the total does not fit.
pub fn join(
    unread: &HashMap<u64, u64>,
    feeds: &[ListedFeed],
    (total, headlines): (u64, Vec<Headline>),
) -> ProviderResult<News> {
    let counted = unread
        .values()
        .try_fold(0u64, |sum, count| sum.checked_add(*count))
        .ok_or_else(|| ProviderError::Invalid(format!("{NAME}: the unread total is too large")))?;
    let mut listed: Vec<FeedUnread> = feeds
        .iter()
        .filter_map(|feed| {
            let count = *unread.get(&feed.id)?;
            (count > 0).then(|| FeedUnread {
                title: feed.title.clone(),
                category: feed.category.clone(),
                unread: count,
            })
        })
        .collect();
    listed.sort_by(|a, b| b.unread.cmp(&a.unread).then_with(|| a.title.cmp(&b.title)));
    listed.truncate(FEEDS);
    Ok(News {
        unread: counted.max(total),
        headlines,
        feeds: listed,
        failing: feeds.iter().filter(|feed| feed.failing).count() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query;
    use axum::http::HeaderMap;
    use axum::routing::get;
    use axum::{Json, Router};
    use std::sync::{Arc, Mutex};

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/miniflux/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn unread_counts_feeds_and_headlines_are_joined() {
        let news = join(
            &parse_counters(&fixture("counters")).unwrap(),
            &parse_feeds(&fixture("feeds")).unwrap(),
            parse_entries(&fixture("entries")).unwrap(),
        )
        .unwrap();
        assert_eq!(news.unread, 15);
        assert_eq!(
            news.feeds.len(),
            2,
            "a feed with nothing unread is left out"
        );
        assert_eq!(news.feeds[0].title, "Release notes");
        assert_eq!(news.feeds[0].unread, 12);
        assert_eq!(news.failing, 1);
        assert_eq!(
            news.headlines.len(),
            2,
            "an entry without a title is left out"
        );
        assert_eq!(news.headlines[0].feed, "Release notes");
        assert_eq!(news.headlines[0].minutes, Some(3));
        assert_eq!(news.headlines[1].url, None, "only http and https addresses");
        // The feeds' fetch credentials are never kept.
        let json = serde_json::to_string(&news).unwrap();
        assert!(
            !json.contains("feed-secret") && !json.contains("session="),
            "{json}"
        );
    }

    #[test]
    fn an_unexpected_answer_is_an_error() {
        assert!(parse_counters(&serde_json::json!({"error_message": "x"})).is_err());
        assert!(parse_feeds(&serde_json::json!({"error_message": "x"})).is_err());
        assert!(parse_entries(&serde_json::json!([])).is_err());
    }

    #[tokio::test]
    async fn the_key_goes_in_its_header_and_the_newest_unread_are_asked() {
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = asked.clone();
        let route = move |name: &'static str| {
            let log = log.clone();
            get(
                move |Query(query): Query<Vec<(String, String)>>, headers: HeaderMap| {
                    let log = log.clone();
                    async move {
                        let key = headers
                            .get("x-auth-token")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or_default();
                        log.lock().unwrap().push(format!("{name} {query:?} {key}"));
                        Json(fixture(name))
                    }
                },
            )
        };
        let app = Router::new()
            .route("/v1/feeds/counters", route("counters"))
            .route("/v1/feeds", route("feeds"))
            .route("/v1/entries", route("entries"));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = std::env::temp_dir().join(format!("paapeos-miniflux-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("key"), "key-123\n").unwrap();
        let miniflux = Miniflux::new(
            Client::new(),
            &format!("http://{address}"),
            None,
            dir.join("key"),
        );
        assert_eq!(miniflux.name(), "News");
        let news = miniflux.news().await.unwrap();
        assert_eq!(news.unread, 15);
        let mut asked = asked.lock().unwrap().clone();
        asked.sort();
        assert_eq!(
            asked,
            [
                "counters [] key-123",
                "entries [(\"status\", \"unread\"), (\"order\", \"published_at\"), (\"direction\", \"desc\"), (\"limit\", \"10\")] key-123",
                "feeds [] key-123",
            ]
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn failures_are_typed() {
        let routes = || {
            vec![
                (
                    "GET /v1/feeds/counters",
                    crate::fake::Reply::fixture("miniflux", "counters.json"),
                ),
                (
                    "GET /v1/feeds",
                    crate::fake::Reply::fixture("miniflux", "feeds.json"),
                ),
                (
                    "GET /v1/entries",
                    crate::fake::Reply::fixture("miniflux", "entries.json"),
                ),
            ]
        };
        crate::fake::check_failures(routes, 1, ANSWER_MAX, |client, url, key| async move {
            Miniflux::new(client, &url, None, key).news().await
        })
        .await;
    }
}
