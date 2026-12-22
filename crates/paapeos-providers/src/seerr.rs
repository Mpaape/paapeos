//! Pending requests of an Overseerr, Jellyseerr or Seerr server, through its
//! v1 API and an API key sent as `X-Api-Key`.
//!
//! A request names its media by TMDB id only, so each title is asked once
//! (`GET /api/v1/movie/{id}` or `/api/v1/tv/{id}`) and kept in memory.

use crate::http::{base, expect, json, secret, text};
use async_trait::async_trait;
use futures::future::join_all;
use paapeos_core::media_requests::{Availability, Kind, Match};
use paapeos_core::model::{MediaRequest, Requests};
use paapeos_core::ports::{ProviderError, ProviderResult, RequestProvider};
use reqwest::Client;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use tokio::sync::Mutex;

/// Requests read.
const TAKE: &str = "20";
/// Titles kept in memory before the cache starts over.
const TITLE_CACHE: usize = 1000;

/// A request server.
pub struct Seerr {
    client: Client,
    url: String,
    name: String,
    key_file: PathBuf,
    request_id: Option<String>,
    submission: Mutex<()>,
    titles: Mutex<HashMap<(String, u64), String>>,
}

impl Seerr {
    /// A server at `url`, asked with the API key in `key_file`.
    pub fn new(client: Client, url: &str, name: Option<&str>, key_file: PathBuf) -> Seerr {
        Seerr {
            client,
            url: base(url),
            name: name.unwrap_or("Requests").to_string(),
            key_file,
            request_id: None,
            submission: Mutex::new(()),
            titles: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn with_request_id(mut self, id: &str) -> Self {
        self.request_id = Some(id.to_owned());
        self
    }

    async fn get(&self, key: &str, path: &str, query: &[(&str, &str)]) -> ProviderResult<Value> {
        let request = self
            .client
            .get(format!("{}{path}", self.url))
            .query(query)
            .header("X-Api-Key", key);
        json(request, "seerr").await
    }

    /// The title of a film or series, asked once.
    async fn title(&self, key: &str, kind: &str, id: u64) -> Option<String> {
        // The kind comes from the server and ends up in a path: only these two.
        if !matches!(kind, "movie" | "tv") {
            return None;
        }
        if let Some(title) = self.titles.lock().await.get(&(kind.to_string(), id)) {
            return Some(title.clone());
        }
        let body = self
            .get(key, &format!("/api/v1/{kind}/{id}"), &[])
            .await
            .ok()?;
        let title = parse_title(&body)?;
        let mut titles = self.titles.lock().await;
        if titles.len() >= TITLE_CACHE {
            titles.clear();
        }
        titles.insert((kind.to_string(), id), title.clone());
        Some(title)
    }
}

#[async_trait]
impl RequestProvider for Seerr {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }

    fn request_url(&self) -> Option<String> {
        let url = url::Url::parse(&self.url).ok()?;
        (matches!(url.scheme(), "https" | "http")
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none())
        .then(|| url.to_string())
    }

    async fn search_titles(&self, query: &str) -> ProviderResult<Vec<Match>> {
        let key = secret(&self.key_file, "API key").await?;
        let found = self
            .get(&key, "/api/v1/search", &[("query", query), ("page", "1")])
            .await?;
        let results = found["results"]
            .as_array()
            .ok_or_else(|| ProviderError::Invalid("invalid search results".into()))?;
        Ok(results.iter().filter_map(search_item).take(20).collect())
    }

    async fn request_title(&self, kind: Kind, id: u64) -> ProviderResult<Availability> {
        // Serialise the read-before-write check on this source. Repeated taps
        // cannot both observe the title missing before the first POST.
        let _guard = self.submission.lock().await;
        let key = secret(&self.key_file, "API key").await?;
        let path = match kind {
            Kind::Movie => "movie",
            Kind::Tv => "tv",
        };
        let details = self.get(&key, &format!("/api/v1/{path}/{id}"), &[]).await?;
        if details["id"].as_u64() != Some(id) || parse_title(&details).is_none() {
            return Err(ProviderError::Invalid("unrecognised title".into()));
        }
        let state = availability(&details)
            .ok_or_else(|| ProviderError::Unsupported("title unavailable for requests".into()))?;
        if state != Availability::Missing {
            return Ok(state);
        }
        let request = self
            .client
            .post(format!("{}/api/v1/request", self.url))
            .header("X-Api-Key", key)
            .json(&submission(kind, id));
        let receipt = json(request, "seerr").await?;
        if receipt["id"].as_u64().is_none()
            || !matches!(receipt["status"].as_u64(), Some(1 | 2 | 5))
        {
            return Err(ProviderError::Invalid("request not confirmed".into()));
        }
        Ok(Availability::Requested)
    }

    async fn requests(&self) -> ProviderResult<Requests> {
        let key = secret(&self.key_file, "API key").await?;
        let (count, list) = futures::try_join!(
            self.get(&key, "/api/v1/request/count", &[]),
            self.get(
                &key,
                "/api/v1/request",
                &[
                    ("take", TAKE),
                    ("skip", "0"),
                    ("filter", "pending"),
                    ("sort", "added")
                ],
            ),
        )?;
        let pending = parse_pending(&count)?;
        let found = parse_requests(&list)?;
        let key = key.as_str();
        let items = join_all(found.into_iter().map(|found| async move {
            let title = match found.tmdb_id {
                Some(id) => self.title(key, &found.request.kind, id).await,
                None => None,
            };
            MediaRequest {
                title: title.unwrap_or(found.request.title),
                ..found.request
            }
        }))
        .await;
        Ok(Requests { items, pending })
    }
}

fn submission(kind: Kind, id: u64) -> Value {
    let mut payload = serde_json::json!({"mediaType":kind, "mediaId":id});
    if kind == Kind::Tv {
        payload["seasons"] = Value::String("all".into());
    }
    payload
}

/// Unknown records are not requestable. A missing mediaInfo is expected
/// when the title has never been managed by this instance.
fn availability(item: &Value) -> Option<Availability> {
    if item["adult"].as_bool() == Some(true) {
        return None;
    }
    let info = &item["mediaInfo"];
    if info.is_null() {
        return Some(Availability::Missing);
    }
    match info["status"].as_u64()? {
        1 | 7 => Some(Availability::Missing),
        2 | 3 => Some(Availability::Requested),
        4 => Some(Availability::Partial),
        5 => Some(Availability::Available),
        _ => None,
    }
}

fn search_item(item: &Value) -> Option<Match> {
    let (kind, date) = match item["mediaType"].as_str()? {
        "movie" => (Kind::Movie, "releaseDate"),
        "tv" => (Kind::Tv, "firstAirDate"),
        _ => return None,
    };
    let year = item[date]
        .as_str()
        .and_then(|s| s.get(..4))
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or_default()
        .to_owned();
    Some(Match {
        id: item["id"].as_u64().filter(|id| *id > 0)?,
        kind,
        title: parse_title(item)?,
        year,
        summary: item["overview"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(450)
            .collect(),
        state: availability(item)?,
    })
}

/// A request as listed, before its title is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundRequest {
    /// The request; its title is `TMDB <id>` until the real one is asked.
    pub request: MediaRequest,
    /// The id of its media on TMDB.
    pub tmdb_id: Option<u64>,
}

/// Reads `pending` out of `GET /api/v1/request/count`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when it is not there.
pub fn parse_pending(body: &Value) -> ProviderResult<u64> {
    body.get("pending").and_then(Value::as_u64).ok_or_else(|| {
        ProviderError::Invalid("seerr: unexpected response, no pending count".to_string())
    })
}

/// Reads `GET /api/v1/request`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `results` list.
pub fn parse_requests(body: &Value) -> ProviderResult<Vec<FoundRequest>> {
    Ok(expect(body.get("results"), "seerr", "request")?
        .iter()
        .filter_map(|item| {
            let kind = text(item, "/type").or_else(|| text(item, "/media/mediaType"))?;
            let tmdb_id = item.pointer("/media/tmdbId").and_then(Value::as_u64);
            Some(FoundRequest {
                request: MediaRequest {
                    title: tmdb_id.map_or_else(|| "?".to_string(), |id| format!("TMDB {id}")),
                    requested_by: text(item, "/requestedBy/displayName")
                        .or_else(|| text(item, "/requestedBy/username"))
                        .filter(|name| !name.is_empty()),
                    requested_at: text(item, "/createdAt"),
                    kind,
                },
                tmdb_id,
            })
        })
        .collect())
}

/// The title of `GET /api/v1/movie/{id}` (`title`) or `/api/v1/tv/{id}` (`name`).
#[must_use]
pub fn parse_title(body: &Value) -> Option<String> {
    text(body, "/title").or_else(|| text(body, "/name"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_excludes_people_and_unrequestable_titles() {
        let mut title = serde_json::json!({"mediaType":"tv","name":"Example","id":7,"firstAirDate":"2025-01-01"});
        let found = search_item(&title).unwrap();
        assert_eq!(found.year, "2025");
        assert_eq!(found.state, Availability::Missing);
        for (n, state) in [
            (1, Availability::Missing),
            (2, Availability::Requested),
            (3, Availability::Requested),
            (4, Availability::Partial),
            (5, Availability::Available),
        ] {
            title["mediaInfo"] = serde_json::json!({"status":n});
            assert_eq!(search_item(&title).unwrap().state, state);
        }
        for n in [6, 99] {
            title["mediaInfo"] = serde_json::json!({"status":n});
            assert!(search_item(&title).is_none());
        }
        title["mediaInfo"] = Value::Null;
        title["mediaType"] = "person".into();
        assert!(search_item(&title).is_none());
    }

    #[test]
    fn only_a_series_sends_the_seasons_field() {
        assert_eq!(
            submission(Kind::Tv, 7),
            serde_json::json!({"mediaId":7,"mediaType":"tv","seasons":"all"})
        );
        assert_eq!(
            submission(Kind::Movie, 8),
            serde_json::json!({"mediaId":8,"mediaType":"movie"})
        );
    }

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/seerr/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn pending_requests_are_read_with_who_asked() {
        assert_eq!(parse_pending(&fixture("count")).unwrap(), 3);
        let found = parse_requests(&fixture("requests")).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].tmdb_id, Some(1399));
        assert_eq!(found[0].request.kind, "tv");
        assert_eq!(found[0].request.title, "TMDB 1399");
        assert_eq!(found[0].request.requested_by.as_deref(), Some("Guest"));
        assert_eq!(
            found[0].request.requested_at.as_deref(),
            Some("2026-01-04T20:15:00.000Z")
        );
        assert_eq!(found[1].request.requested_by.as_deref(), Some("owner"));
    }

    #[test]
    fn titles_come_from_the_film_or_the_series() {
        assert_eq!(
            parse_title(&fixture("movie")).as_deref(),
            Some("A Requested Film")
        );
        assert_eq!(
            parse_title(&fixture("tv")).as_deref(),
            Some("A Requested Series")
        );
    }

    #[test]
    fn an_unexpected_answer_is_an_error() {
        assert!(parse_pending(&serde_json::json!({"error": "x"})).is_err());
        assert!(parse_requests(&serde_json::json!({"error": "x"})).is_err());
    }
}
