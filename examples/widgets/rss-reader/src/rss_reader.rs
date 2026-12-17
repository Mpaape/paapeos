//! Unread entries of an RSS reader that speaks the Miniflux API v1, with an
//! API token sent as `X-Auth-Token`.
//!
//! Two calls per refresh: `GET /v1/feeds/counters` for the unread count of
//! each feed id, and `GET /v1/feeds` for the title and category of each id.

use crate::http::{base, json, secret, text};
use async_trait::async_trait;
use paapeos_core::model::{Feed, Feeds};
use paapeos_core::ports::{FeedProvider, ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

/// Most feeds listed on the screen; the total still counts every feed.
const SHOWN: usize = 20;

/// An RSS reader with the Miniflux API.
pub struct RssReader {
    client: Client,
    url: String,
    name: String,
    token_file: PathBuf,
}

impl RssReader {
    /// A reader at `url`, asked with the API token in `token_file`.
    pub fn new(client: Client, url: &str, name: Option<&str>, token_file: PathBuf) -> RssReader {
        RssReader {
            client,
            url: base(url),
            name: name.unwrap_or("Feeds").to_string(),
            token_file,
        }
    }

    async fn get(&self, token: &str, path: &str) -> ProviderResult<Value> {
        let request = self
            .client
            .get(format!("{}{path}", self.url))
            .header("X-Auth-Token", token);
        json(request, "rss-reader").await
    }
}

#[async_trait]
impl FeedProvider for RssReader {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn feeds(&self) -> ProviderResult<Feeds> {
        // Read on every call, so a rotated token is picked up.
        let token = secret(&self.token_file, "API token").await?;
        let (counters, feeds) = futures::try_join!(
            self.get(&token, "/v1/feeds/counters"),
            self.get(&token, "/v1/feeds"),
        )?;
        let unread = parse_unread(&counters)?;
        let feeds = parse_feeds(&feeds)?;
        Ok(join(&unread, &feeds))
    }
}

/// A feed as `GET /v1/feeds` lists it, before its count is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedFeed {
    /// The feed's id, the key of the counters.
    pub id: u64,
    /// The feed, with `unread` at zero.
    pub feed: Feed,
}

/// Reads `unreads` out of `GET /v1/feeds/counters`: feed id to unread count.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `unreads` object.
pub fn parse_unread(body: &Value) -> ProviderResult<HashMap<u64, u64>> {
    let unreads = body
        .get("unreads")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            ProviderError::Invalid("rss-reader: unexpected response, no unreads".to_string())
        })?;
    Ok(unreads
        .iter()
        .filter_map(|(id, count)| Some((id.parse().ok()?, count.as_u64()?)))
        .collect())
}

/// Reads `GET /v1/feeds`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body is not a list.
pub fn parse_feeds(body: &Value) -> ProviderResult<Vec<ListedFeed>> {
    let items = body.as_array().ok_or_else(|| {
        ProviderError::Invalid("rss-reader: unexpected response, no feed list".to_string())
    })?;
    Ok(items
        .iter()
        .filter_map(|item| {
            Some(ListedFeed {
                id: item.get("id")?.as_u64()?,
                feed: Feed {
                    title: text(item, "/title")?,
                    category: text(item, "/category/title").filter(|c| !c.is_empty()),
                    site_url: text(item, "/site_url").filter(|u| !u.is_empty()),
                    unread: 0,
                },
            })
        })
        .collect())
}

/// The feeds with unread entries, most unread first (then by title), and
/// the total of every feed, listed or not.
#[must_use]
pub fn join(unread: &HashMap<u64, u64>, feeds: &[ListedFeed]) -> Feeds {
    let total = unread.values().sum();
    let mut items: Vec<Feed> = feeds
        .iter()
        .filter_map(|listed| {
            let count = *unread.get(&listed.id)?;
            (count > 0).then(|| Feed {
                unread: count,
                ..listed.feed.clone()
            })
        })
        .collect();
    items.sort_by(|a, b| b.unread.cmp(&a.unread).then_with(|| a.title.cmp(&b.title)));
    items.truncate(SHOWN);
    Feeds {
        items,
        unread: total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/rss-reader/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn unread_counts_are_joined_to_their_feeds() {
        let unread = parse_unread(&fixture("counters")).unwrap();
        let feeds = parse_feeds(&fixture("feeds")).unwrap();
        assert_eq!(feeds.len(), 3);
        let joined = join(&unread, &feeds);
        assert_eq!(joined.unread, 15);
        assert_eq!(
            joined.items.len(),
            2,
            "a feed with nothing unread is left out"
        );
        assert_eq!(joined.items[0].title, "Release notes");
        assert_eq!(joined.items[0].unread, 12);
        assert_eq!(joined.items[0].category.as_deref(), Some("Software"));
        assert_eq!(
            joined.items[1].site_url.as_deref(),
            Some("https://blog.example.com")
        );
    }

    #[test]
    fn an_unexpected_answer_is_an_error() {
        assert!(parse_unread(&serde_json::json!({"error_message": "x"})).is_err());
        assert!(parse_feeds(&serde_json::json!({"error_message": "x"})).is_err());
    }
}
