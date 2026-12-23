//! Requests of an Overseerr, Jellyseerr or Seerr server, pending ones and the
//! newest in every state, through its v1 API and an API key sent as
//! `X-Api-Key`.
//!
//! A request names its media by TMDB id only, so each title is asked once
//! (`GET /api/v1/movie/{id}` or `/api/v1/tv/{id}`) and kept in memory.

use crate::http::{base, expect, json, secret, text};
use async_trait::async_trait;
use futures::future::join_all;
use paapeos_core::media_requests::{Availability, Kind, Match, Progress, Tracked};
use paapeos_core::model::{MediaRequest, Requests};
use paapeos_core::ports::{ProviderError, ProviderResult, RequestProvider};
use reqwest::Client;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use tokio::sync::Mutex;

/// Requests read.
const TAKE: &str = "20";
/// Requests followed, the most recently changed first.
const FOLLOWED: &str = "50";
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
    /// Name and release year.
    titles: Mutex<HashMap<(String, u64), (String, String)>>,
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

    /// The title and release year of a film or series, asked once.
    async fn title(&self, key: &str, kind: &str, id: u64) -> Option<(String, String)> {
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
        let date = if kind == "movie" {
            "releaseDate"
        } else {
            "firstAirDate"
        };
        let title = (parse_title(&body)?, year(&body[date]));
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

    async fn title_name(&self, kind: Kind, id: u64) -> ProviderResult<String> {
        let key = secret(&self.key_file, "API key").await?;
        let kind = match kind {
            Kind::Movie => "movie",
            Kind::Tv => "tv",
        };
        self.title(&key, kind, id)
            .await
            .map(|(title, _)| title)
            .ok_or_else(|| ProviderError::Invalid("unrecognised title".into()))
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
                title: title.map_or(found.request.title, |(title, _)| title),
                ..found.request
            }
        }))
        .await;
        Ok(Requests { items, pending })
    }

    async fn tracked(&self) -> ProviderResult<Vec<Tracked>> {
        let key = secret(&self.key_file, "API key").await?;
        // No sort direction is sent: the oldest of the three products does
        // not take one, and newest first is what they all do without it.
        let list = self
            .get(
                &key,
                "/api/v1/request",
                &[("take", FOLLOWED), ("skip", "0"), ("sort", "modified")],
            )
            .await?;
        let key = key.as_str();
        Ok(
            join_all(parse_tracked(&list)?.into_iter().map(|mut found| async {
                let kind = match found.kind {
                    Kind::Movie => "movie",
                    Kind::Tv => "tv",
                };
                if let Some(id) = found.tmdb {
                    if let Some((title, year)) = self.title(key, kind, id).await {
                        (found.title, found.year) = (title, year);
                    }
                }
                found
            }))
            .await,
        )
    }
}

/// The year of a date such as `2025-11-20`, empty when there is none.
fn year(date: &Value) -> String {
    date.as_str()
        .and_then(|s| s.get(..4))
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or_default()
        .to_owned()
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
    let year = year(&item[date]);
    let id = item["id"].as_u64().filter(|id| *id > 0)?;
    // A result's id is its id on TMDB; only a series has one on TVDB, and
    // only once the manager has taken it in.
    let tvdb = item["mediaInfo"]["tvdbId"]
        .as_u64()
        .filter(|tvdb| kind == Kind::Tv && *tvdb > 0);
    Some(Match {
        id,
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
        tmdb: Some(id),
        tvdb,
        open: None,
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

/// Reads `GET /api/v1/request` as requests to follow. A request's own
/// `status` is 1 pending, 2 approved, 3 declined, 4 failed and 5 completed;
/// its media's is 4 partly and 5 wholly available, 6 and 7 blocked or deleted.
/// A 4K request reads the media's 4K status. Titles are `TMDB <id>` until the
/// real ones are asked. A completed request whose media is gone again is left
/// out, as is a record that says neither.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `results` list.
pub fn parse_tracked(body: &Value) -> ProviderResult<Vec<Tracked>> {
    let number = |item: &Value, pointer: &str| item.pointer(pointer).and_then(Value::as_u64);
    Ok(expect(body.get("results"), "seerr", "request")?
        .iter()
        .filter_map(|item| {
            let kind = match text(item, "/type")
                .or_else(|| text(item, "/media/mediaType"))?
                .as_str()
            {
                "movie" => Kind::Movie,
                "tv" => Kind::Tv,
                _ => return None,
            };
            let media = if item["is4k"].as_bool() == Some(true) {
                number(item, "/media/status4k")
            } else {
                number(item, "/media/status")
            };
            let state = match (number(item, "/status")?, media) {
                (1, _) => Progress::Asked,
                (3, _) => Progress::Declined,
                (4, _) => Progress::Failed,
                (2 | 5, Some(4)) => Progress::Partial,
                (2, Some(5)) => Progress::Available,
                (2, _) => Progress::Approved,
                (5, Some(6 | 7)) => return None,
                (5, _) => Progress::Available,
                _ => return None,
            };
            let tmdb = number(item, "/media/tmdbId").filter(|id| *id > 0);
            Some(Tracked {
                id: number(item, "/id")?.to_string(),
                kind,
                title: tmdb.map_or_else(|| "?".to_string(), |id| format!("TMDB {id}")),
                year: String::new(),
                tmdb,
                tvdb: number(item, "/media/tvdbId").filter(|id| *id > 0),
                state,
                // Who never chose a name is shown by their e-mail, which is
                // not for the other people of the house.
                asked_by: text(item, "/requestedBy/displayName")
                    .or_else(|| text(item, "/requestedBy/username"))
                    .filter(|name| !name.is_empty() && !name.contains('@')),
                asked_at: text(item, "/createdAt"),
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
    fn a_search_says_each_title_by_its_ids_in_public_databases() {
        let found: Vec<_> = fixture("search")["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(search_item)
            .collect();
        let ids: Vec<_> = found
            .iter()
            .map(|one| (one.kind, one.tmdb, one.tvdb, one.state))
            .collect();
        assert_eq!(
            ids,
            [
                (Kind::Movie, Some(603), None, Availability::Available),
                (Kind::Tv, Some(1399), Some(121_361), Availability::Partial),
                (Kind::Movie, Some(604), None, Availability::Missing),
            ]
        );
        assert!(found.iter().all(|one| one.open.is_none()));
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
    fn a_request_is_read_in_each_state() {
        let found = parse_tracked(&fixture("followed")).unwrap();
        let states: Vec<_> = found
            .iter()
            .map(|one| (one.id.as_str(), one.state))
            .collect();
        assert_eq!(
            states,
            [
                ("48", Progress::Asked),
                ("47", Progress::Approved),
                ("46", Progress::Partial),
                ("45", Progress::Available),
                ("44", Progress::Declined),
                ("43", Progress::Failed),
                // A 4K request is where its 4K copy is; 41 arrived and was
                // deleted, so there is nothing left to follow.
                ("42", Progress::Available),
            ]
        );
        assert_eq!(found[0].kind, Kind::Tv);
        assert_eq!((found[0].tmdb, found[0].tvdb), (Some(1399), Some(121_361)));
        assert_eq!((found[1].tmdb, found[1].tvdb), (Some(603), None));
        assert_eq!(found[0].asked_by.as_deref(), Some("Guest"));
        assert_eq!(found[1].asked_by.as_deref(), Some("owner"));
        // Without a name the server answers the person's e-mail.
        assert_eq!(found[3].asked_by, None);
        assert_eq!(
            found[0].asked_at.as_deref(),
            Some("2026-02-08T21:00:00.000Z")
        );
        assert!(parse_tracked(&serde_json::json!({"error": "x"})).is_err());
    }

    #[tokio::test]
    async fn the_newest_requests_are_followed_with_their_titles() {
        use axum::extract::RawQuery;
        use axum::routing::get;
        let app = axum::Router::new()
            .route(
                "/api/v1/request",
                get(|RawQuery(query): RawQuery| async move {
                    assert_eq!(query.as_deref(), Some("take=50&skip=0&sort=modified"));
                    axum::Json(fixture("followed"))
                }),
            )
            .route(
                "/api/v1/movie/603",
                get(|| async { axum::Json(fixture("movie")) }),
            )
            .route(
                "/api/v1/tv/1399",
                get(|| async { axum::Json(fixture("tv")) }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let key_file =
            std::env::temp_dir().join(format!("paapeos-seerr-followed-{}", std::process::id()));
        std::fs::write(&key_file, "fixture-key").unwrap();
        let seerr = Seerr::new(
            Client::new(),
            &format!("http://{address}"),
            None,
            key_file.clone(),
        );
        let found = seerr.tracked().await.unwrap();
        assert_eq!(found[0].title, "A Requested Series");
        assert_eq!(found[0].year, "2011");
        assert_eq!(found[1].title, "A Requested Film");
        assert_eq!(found[1].year, "1999");
        // A title the server does not answer for keeps its number.
        assert_eq!(
            (found[2].title.as_str(), found[2].year.as_str()),
            ("TMDB 95479", "")
        );
        server.abort();
        std::fs::remove_file(key_file).unwrap();
    }

    #[test]
    fn an_unexpected_answer_is_an_error() {
        assert!(parse_pending(&serde_json::json!({"error": "x"})).is_err());
        assert!(parse_requests(&serde_json::json!({"error": "x"})).is_err());
    }
}
