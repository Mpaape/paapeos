//! Requests of an Overseerr, Jellyseerr or Seerr server, pending ones and the
//! newest in every state, through its v1 API and an API key sent as
//! `X-Api-Key`.
//!
//! A request names its media by TMDB id only, so each title is asked once
//! (`GET /api/v1/movie/{id}` or `/api/v1/tv/{id}`) and kept in memory.
//!
//! The picture of a title comes from the server's own image proxy, never from
//! the site the server takes it from: `/imageproxy/t/p/{size}/{file}` since
//! Overseerr 1.31.0 and Jellyseerr 1.3.0, `/imageproxy/tmdb/t/p/{size}/{file}`
//! since Jellyseerr 2.6.0 and in every Seerr. Since Seerr 3.5.2 the proxy
//! answers `404` until "Enable Image Caching" is on in its settings.
//!
//! What may be asked for is in the same details of a title, as the source of
//! Overseerr 1.33 and Seerr 3 writes them (`server/models/Tv.ts`,
//! `server/entity/MediaRequest.ts`): `seasons` with `seasonNumber`,
//! `episodeCount` and `airDate`; `nextEpisodeToAir.airDate`; `releaseDate` of a
//! film; and `mediaInfo` with the `status` of each season there is something
//! of (`seasons`) and the requests that hold others (`requests`). `POST
//! /api/v1/request` takes `seasons` as numbers or `"all"`, and `DELETE
//! /api/v1/request/{id}` forgets a request and deletes no file: a download
//! manager that was already told of the title keeps looking for it.

use crate::http::{answer, base, capped_body, expect, json, secret, send, status_error, text};
use async_trait::async_trait;
use futures::future::join_all;
use paapeos_core::media_catalog::{
    picture_type, Picture, PictureKind, PICTURE_MAX, PICTURE_WIDTHS,
};
use paapeos_core::media_requests::{
    Asked, Availability, Kind, Match, Progress, Season, Tracked, WantedTitle, Withdrawn,
};
use paapeos_core::model::{MediaRequest, Requests};
use paapeos_core::ports::{ProviderError, ProviderResult, RequestProvider};
use reqwest::Client;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// Requests read.
const TAKE: &str = "20";
/// Requests followed, the most recently changed first.
const FOLLOWED: &str = "50";
/// Titles kept in memory before the cache starts over.
const TITLE_CACHE: usize = 1000;
/// How long what a title says is taken as read: one that is not out yet gets
/// its poster later, and a series its next episode.
const TITLE_TTL: Duration = Duration::from_secs(3600);
/// The same, for which seasons of a series arrived.
const ARRIVED_TTL: Duration = Duration::from_secs(60);

/// What is kept of a title.
#[derive(Clone)]
struct Known {
    title: String,
    /// Release year, empty if unknown.
    year: String,
    /// The files of its pictures, as the server names them.
    poster: Option<String>,
    backdrop: Option<String>,
    /// The day of a film's release or of a series' next episode.
    date: Option<String>,
    /// The seasons there is something of, with their status.
    seasons: Vec<(u32, u64)>,
    /// Whether the details were read: a search result has no next episode.
    whole: bool,
    read: Instant,
}

/// A request server.
pub struct Seerr {
    client: Client,
    url: String,
    name: String,
    key_file: PathBuf,
    request_id: Option<String>,
    submission: Mutex<()>,
    titles: Mutex<HashMap<(Kind, u64), Known>>,
    /// Whether the image proxy names the site before the file, as it last
    /// answered.
    names_site: AtomicBool,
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
            names_site: AtomicBool::new(false),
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

    /// What the server says of a film or series, asked at most once in
    /// `every`. One that does not answer again is what it was.
    async fn title(
        &self,
        key: &str,
        kind: Kind,
        id: u64,
        every: Duration,
    ) -> ProviderResult<Known> {
        let before = self.titles.lock().await.get(&(kind, id)).cloned();
        if let Some(known) = &before {
            if known.whole && known.read.elapsed() < every {
                return Ok(known.clone());
            }
        }
        match self.details(key, kind, id).await {
            Ok(details) => known(kind, &details)
                .ok_or_else(|| ProviderError::Invalid("seerr: a title without a name".into())),
            Err(error) => before.ok_or(error),
        }
    }

    /// The details of a film or series, read now, and what is kept of them.
    async fn details(&self, key: &str, kind: Kind, id: u64) -> ProviderResult<Value> {
        let path = format!("/api/v1/{}/{id}", path_of(kind));
        let details = self.get(key, &path, &[]).await?;
        if let Some(known) = known(kind, &details) {
            self.keep(kind, id, known).await;
        }
        Ok(details)
    }

    /// The details of a title that may be asked for, read now.
    async fn askable(&self, key: &str, kind: Kind, id: u64) -> ProviderResult<Value> {
        let details = self.details(key, kind, id).await?;
        if details["id"].as_u64() != Some(id) || parse_title(&details).is_none() {
            return Err(ProviderError::Invalid("unrecognised title".into()));
        }
        Ok(details)
    }

    async fn keep(&self, kind: Kind, id: u64, known: Known) {
        let mut titles = self.titles.lock().await;
        if !known.whole && titles.get(&(kind, id)).is_some_and(|before| before.whole) {
            return;
        }
        if titles.len() >= TITLE_CACHE {
            titles.clear();
        }
        titles.insert((kind, id), known);
    }

    /// The file of a picture, from the server's image proxy. It takes no key,
    /// so none is sent.
    async fn proxied(&self, size: &str, file: &str) -> ProviderResult<Picture> {
        let first = self.names_site.load(Ordering::Relaxed);
        for names_site in [first, !first] {
            let site = if names_site { "/tmdb" } else { "" };
            let url = format!("{}/imageproxy{site}/t/p/{size}{file}", self.url);
            let response = answer(self.client.get(url), "seerr").await?;
            let status = response.status();
            if status.is_server_error() || matches!(status.as_u16(), 408 | 429) {
                return Err(status_error("seerr", status.as_u16()));
            }
            let content_type = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|header| header.to_str().ok())
                .and_then(proxied_type);
            // The other name, or no proxy at all, which may also answer the
            // page of the application.
            let Some(content_type) = content_type.filter(|_| status.is_success()) else {
                continue;
            };
            self.names_site.store(names_site, Ordering::Relaxed);
            return Ok(Picture {
                content_type: content_type.to_owned(),
                bytes: capped_body(response, "seerr", PICTURE_MAX).await?,
            });
        }
        Err(ProviderError::Unsupported(
            "seerr: its image proxy serves no pictures".into(),
        ))
    }
}

/// How a kind is written in a path.
fn path_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Movie => "movie",
        Kind::Tv => "tv",
    }
}

/// What a search result or the details of a title say of it.
fn known(kind: Kind, body: &Value) -> Option<Known> {
    let date = match kind {
        Kind::Movie => "releaseDate",
        Kind::Tv => "firstAirDate",
    };
    let file = |pointer| text(body, pointer).filter(|file| safe_picture(file));
    let coming = match kind {
        Kind::Movie => &body["releaseDate"],
        Kind::Tv => &body["nextEpisodeToAir"]["airDate"],
    };
    Some(Known {
        title: parse_title(body)?,
        year: year(&body[date]),
        poster: file("/posterPath"),
        backdrop: file("/backdropPath"),
        date: day(coming),
        seasons: with_something(body),
        whole: body.get("mediaType").is_none(),
        read: Instant::now(),
    })
}

/// A calendar day as the server writes it, `2027-01-14`, with or without a
/// time after it.
fn day(date: &Value) -> Option<String> {
    let day = date.as_str()?.get(..10)?;
    let shaped = day.bytes().enumerate().all(|(at, byte)| match at {
        4 | 7 => byte == b'-',
        _ => byte.is_ascii_digit(),
    });
    shaped.then(|| day.to_owned())
}

fn season_number(item: &Value) -> Option<u32> {
    u32::try_from(item["seasonNumber"].as_u64()?).ok()
}

fn list<'a>(value: &'a Value, name: &str) -> impl Iterator<Item = &'a Value> {
    value
        .get(name)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// The seasons the server holds something of, with their status.
fn with_something(details: &Value) -> Vec<(u32, u64)> {
    list(&details["mediaInfo"], "seasons")
        .filter_map(|season| Some((season_number(season)?, season["status"].as_u64()?)))
        .collect()
}

/// The seasons of a series that have episodes, but the specials, each with
/// where it is: what the server refuses is said to be on its way or there.
fn seasons(details: &Value) -> Vec<Season> {
    let held = with_something(details);
    // A request that is over holds nothing more: the season's own status does.
    let asked: HashSet<u32> = list(&details["mediaInfo"], "requests")
        .filter(|request| {
            request["is4k"].as_bool() != Some(true)
                && matches!(request["status"].as_u64(), Some(1 | 2 | 4))
        })
        .flat_map(|request| list(request, "seasons").filter_map(season_number))
        .collect();
    list(details, "seasons")
        .filter_map(|season| {
            let number = season_number(season).filter(|number| *number > 0)?;
            let episodes = season["episodeCount"]
                .as_u64()
                .and_then(|count| u32::try_from(count).ok());
            if episodes == Some(0) {
                return None;
            }
            let status = held.iter().find(|(held, _)| *held == number);
            let state = match status.map(|(_, status)| *status) {
                Some(5) => Availability::Available,
                Some(4) => Availability::Partial,
                Some(2 | 3 | 6) => Availability::Requested,
                _ if asked.contains(&number) => Availability::Requested,
                _ => Availability::Missing,
            };
            Some(Season {
                number,
                episodes,
                date: day(&season["airDate"]),
                state,
            })
        })
        .collect()
}

/// One file name under `/` and nothing else: no other place, no query, no
/// escape, no climbing.
fn safe_picture(file: &str) -> bool {
    file.strip_prefix('/').is_some_and(|name| {
        name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && !name.contains("..")
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    })
}

/// The media type of a proxied picture. The proxy makes it of the file's
/// extension, so a JPEG may be `image/jpg`.
fn proxied_type(content_type: &str) -> Option<&'static str> {
    if content_type.eq_ignore_ascii_case("image/jpg") {
        return Some("image/jpeg");
    }
    picture_type(content_type)
}

/// The smallest size the proxied site offers that fills `width`, or its
/// largest one below the original.
fn size_of(picture: PictureKind, width: u32) -> Option<&'static str> {
    if !PICTURE_WIDTHS.contains(&width) {
        return None;
    }
    match (picture, width) {
        (PictureKind::Poster, ..=185) => Some("w185"),
        (PictureKind::Poster, ..=342) => Some("w342"),
        (PictureKind::Poster, ..=500) => Some("w500"),
        (PictureKind::Poster, _) | (PictureKind::Backdrop, 301..=780) => Some("w780"),
        (PictureKind::Backdrop, ..=300) => Some("w300"),
        (PictureKind::Backdrop, _) => Some("w1280"),
        (PictureKind::Still, _) => None,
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
        let mut matches = Vec::new();
        for item in results {
            let Some(found) = search_item(item) else {
                continue;
            };
            // Its picture is then known without asking for the title.
            if let Some(known) = known(found.kind, item) {
                self.keep(found.kind, found.id, known).await;
            }
            matches.push(found);
            if matches.len() == 20 {
                break;
            }
        }
        Ok(matches)
    }

    async fn wanted_picture(
        &self,
        kind: Kind,
        id: u64,
        picture: PictureKind,
        width: u32,
    ) -> ProviderResult<Picture> {
        let missing = || ProviderError::NotFound("seerr: no such picture".into());
        let size = size_of(picture, width).ok_or_else(missing)?;
        let key = secret(&self.key_file, "API key").await?;
        // A search result names its pictures: the title is not asked for then.
        let kept = self.titles.lock().await.get(&(kind, id)).cloned();
        let known = match kept.filter(|known| known.read.elapsed() < TITLE_TTL) {
            Some(known) => known,
            None => self.title(&key, kind, id, TITLE_TTL).await?,
        };
        let file = match picture {
            PictureKind::Poster => known.poster,
            PictureKind::Backdrop => known.backdrop,
            PictureKind::Still => None,
        };
        self.proxied(size, &file.ok_or_else(missing)?).await
    }

    async fn request_title(&self, kind: Kind, id: u64) -> ProviderResult<Availability> {
        Ok(self.request_title_as(kind, id, None).await?.state)
    }

    async fn request_title_as(
        &self,
        kind: Kind,
        id: u64,
        wanted: Option<&[u32]>,
    ) -> ProviderResult<Asked> {
        // Serialise the read-before-write check on this source. Repeated taps
        // cannot both observe the title missing before the first POST.
        let _guard = self.submission.lock().await;
        let key = secret(&self.key_file, "API key").await?;
        let details = self.askable(&key, kind, id).await?;
        let state = availability(&details)
            .ok_or_else(|| ProviderError::Unsupported("title unavailable for requests".into()))?;
        let missing = match wanted {
            None if state != Availability::Missing => {
                return Ok(Asked {
                    state,
                    request: None,
                })
            }
            None => None,
            Some(wanted) => {
                let there = seasons(&details);
                let mut missing = Vec::new();
                let mut state = Availability::Available;
                for number in wanted {
                    let season = there
                        .iter()
                        .find(|season| season.number == *number)
                        .ok_or_else(|| ProviderError::NotFound("seerr: no such season".into()))?;
                    match season.state {
                        Availability::Missing => missing.push(*number),
                        Availability::Requested => state = Availability::Requested,
                        Availability::Partial if state == Availability::Available => {
                            state = Availability::Partial;
                        }
                        _ => {}
                    }
                }
                if missing.is_empty() {
                    return Ok(Asked {
                        state,
                        request: None,
                    });
                }
                Some(missing)
            }
        };
        let request = self
            .client
            .post(format!("{}/api/v1/request", self.url))
            .header("X-Api-Key", key)
            .json(&submission(kind, id, missing.as_deref()));
        let receipt = json(request, "seerr").await?;
        let request = receipt["id"]
            .as_u64()
            .filter(|_| matches!(receipt["status"].as_u64(), Some(1 | 2 | 5)))
            .ok_or_else(|| ProviderError::Invalid("request not confirmed".into()))?;
        Ok(Asked {
            state: Availability::Requested,
            request: Some(request.to_string()),
        })
    }

    fn tells_titles(&self) -> bool {
        true
    }

    async fn wanted_title(&self, kind: Kind, id: u64) -> ProviderResult<WantedTitle> {
        let key = secret(&self.key_file, "API key").await?;
        let details = self.askable(&key, kind, id).await?;
        let missing = || ProviderError::NotFound("seerr: no such title".into());
        let state = availability(&details).ok_or_else(missing)?;
        let known = known(kind, &details).ok_or_else(missing)?;
        let imdb = text(&details, "/externalIds/imdbId")
            .or_else(|| text(&details, "/imdbId"))
            .filter(|id| !id.is_empty());
        Ok(WantedTitle {
            id,
            kind,
            title: known.title,
            year: known.year,
            summary: summary(&details),
            state,
            tvdb: details["externalIds"]["tvdbId"]
                .as_u64()
                .filter(|tvdb| kind == Kind::Tv && *tvdb > 0),
            imdb,
            date: known.date,
            seasons: if kind == Kind::Tv {
                seasons(&details)
            } else {
                Vec::new()
            },
            poster: known.poster.is_some(),
            picture: None,
        })
    }

    fn withdraws(&self) -> bool {
        true
    }

    async fn withdraw(&self, request: &str) -> ProviderResult<Withdrawn> {
        // Only ever a number in the path, whatever was asked for.
        let id: u64 = request
            .parse()
            .map_err(|_| ProviderError::NotFound("seerr: no such request".into()))?;
        let key = secret(&self.key_file, "API key").await?;
        let path = format!("/api/v1/request/{id}");
        let item = self.get(&key, &path, &[]).await?;
        let asked = tracked(&item).filter(|found| found.id == id.to_string());
        let open = asked.is_some_and(|mut found| {
            if found.state == Progress::Partial && item["is4k"].as_bool() != Some(true) {
                let held = with_something(&serde_json::json!({ "mediaInfo": item["media"] }));
                found.state = arrived(&found.seasons, &held);
            }
            found.state.is_open()
        });
        if !open {
            return Ok(Withdrawn::Finished);
        }
        let request = self
            .client
            .delete(format!("{}{path}", self.url))
            .header("X-Api-Key", key);
        send(request, "seerr").await?;
        Ok(Withdrawn::Done)
    }

    async fn title_name(&self, kind: Kind, id: u64) -> ProviderResult<String> {
        let key = secret(&self.key_file, "API key").await?;
        Ok(self.title(&key, kind, id, TITLE_TTL).await?.title)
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
            let kind = match found.request.kind.as_str() {
                "movie" => Some(Kind::Movie),
                "tv" => Some(Kind::Tv),
                _ => None,
            };
            let title = match (kind, found.tmdb_id) {
                (Some(kind), Some(id)) => self.title(key, kind, id, TITLE_TTL).await.ok(),
                _ => None,
            };
            MediaRequest {
                title: title.map_or(found.request.title, |known| known.title),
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
        // The status of a 4K copy is another field: its seasons are not told.
        let other: HashSet<String> = expect(list.get("results"), "seerr", "request")?
            .iter()
            .filter(|item| item["is4k"].as_bool() == Some(true))
            .filter_map(|item| Some(item["id"].as_u64()?.to_string()))
            .collect();
        let other = &other;
        Ok(
            join_all(parse_tracked(&list)?.into_iter().map(|mut found| async {
                let Some(id) = found.tmdb else { return found };
                // Part of a series arrived: which part, only its details say.
                let part = found.state == Progress::Partial
                    && found.kind == Kind::Tv
                    && !found.seasons.is_empty()
                    && !other.contains(&found.id);
                let every = if part { ARRIVED_TTL } else { TITLE_TTL };
                if let Ok(known) = self.title(key, found.kind, id, every).await {
                    if part {
                        found.state = arrived(&found.seasons, &known.seasons);
                    }
                    found.poster = known.poster.is_some();
                    found.date = known.date;
                    (found.title, found.year) = (known.title, known.year);
                }
                found
            }))
            .await,
        )
    }
}

/// Where an approved request for some seasons is, of a series the house has a
/// part of: that part may be of other seasons.
fn arrived(asked: &[u32], held: &[(u32, u64)]) -> Progress {
    if asked.is_empty() || held.is_empty() {
        return Progress::Partial;
    }
    let status = |number: &u32| held.iter().find(|(held, _)| held == number);
    if asked
        .iter()
        .all(|number| matches!(status(number), Some((_, 5))))
    {
        Progress::Available
    } else if asked
        .iter()
        .any(|number| matches!(status(number), Some((_, 4 | 5))))
    {
        Progress::Partial
    } else {
        Progress::Approved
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

/// What asks for a title: of a series, `seasons` or all of them.
fn submission(kind: Kind, id: u64, seasons: Option<&[u32]>) -> Value {
    let mut payload = serde_json::json!({"mediaType":kind, "mediaId":id});
    if kind == Kind::Tv {
        payload["seasons"] = match seasons {
            Some(seasons) => serde_json::json!(seasons),
            None => Value::String("all".into()),
        };
    }
    payload
}

fn summary(item: &Value) -> String {
    let overview = item["overview"].as_str().unwrap_or_default();
    overview.chars().take(450).collect()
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
    let kind = match item["mediaType"].as_str()? {
        "movie" => Kind::Movie,
        "tv" => Kind::Tv,
        _ => return None,
    };
    let known = known(kind, item)?;
    let id = item["id"].as_u64().filter(|id| *id > 0)?;
    // A result's id is its id on TMDB; only a series has one on TVDB, and
    // only once the manager has taken it in.
    let tvdb = item["mediaInfo"]["tvdbId"]
        .as_u64()
        .filter(|tvdb| kind == Kind::Tv && *tvdb > 0);
    Some(Match {
        id,
        kind,
        title: known.title,
        year: known.year,
        summary: summary(item),
        state: availability(item)?,
        tmdb: Some(id),
        tvdb,
        open: None,
        poster: known.poster.is_some(),
        picture: None,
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
/// Of a series only some seasons are asked for, so a completed request is
/// complete although others are missing. A 4K request reads the media's 4K status. Titles are `TMDB <id>` until the
/// real ones are asked. A completed request whose media is gone again is left
/// out, as is a record that says neither.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `results` list.
pub fn parse_tracked(body: &Value) -> ProviderResult<Vec<Tracked>> {
    Ok(expect(body.get("results"), "seerr", "request")?
        .iter()
        .filter_map(tracked)
        .collect())
}

fn tracked(item: &Value) -> Option<Tracked> {
    let number = |pointer: &str| item.pointer(pointer).and_then(Value::as_u64);
    let kind = match text(item, "/type")
        .or_else(|| text(item, "/media/mediaType"))?
        .as_str()
    {
        "movie" => Kind::Movie,
        "tv" => Kind::Tv,
        _ => return None,
    };
    let media = if item["is4k"].as_bool() == Some(true) {
        number("/media/status4k")
    } else {
        number("/media/status")
    };
    let state = match (number("/status")?, media) {
        (1, _) => Progress::Asked,
        (3, _) => Progress::Declined,
        (4, _) => Progress::Failed,
        (2, Some(4)) => Progress::Partial,
        (2, Some(5)) => Progress::Available,
        (2, _) => Progress::Approved,
        (5, Some(6 | 7)) => return None,
        (5, _) => Progress::Available,
        _ => return None,
    };
    let tmdb = number("/media/tmdbId").filter(|id| *id > 0);
    let mut seasons: Vec<u32> = list(item, "seasons").filter_map(season_number).collect();
    seasons.sort_unstable();
    Some(Tracked {
        id: number("/id")?.to_string(),
        kind,
        title: tmdb.map_or_else(|| "?".to_string(), |id| format!("TMDB {id}")),
        year: String::new(),
        tmdb,
        tvdb: number("/media/tvdbId").filter(|id| *id > 0),
        state,
        // Who never chose a name is shown by their e-mail, which is
        // not for the other people of the house.
        asked_by: text(item, "/requestedBy/displayName")
            .or_else(|| text(item, "/requestedBy/username"))
            .filter(|name| !name.is_empty() && !name.contains('@')),
        asked_at: text(item, "/createdAt"),
        poster: false,
        seasons,
        date: None,
    })
}

/// The title of `GET /api/v1/movie/{id}` (`title`) or `/api/v1/tv/{id}` (`name`).
#[must_use]
pub fn parse_title(body: &Value) -> Option<String> {
    text(body, "/title").or_else(|| text(body, "/name"))
}

#[cfg(test)]
#[path = "seerr/pictures_tests.rs"]
mod pictures_tests;

#[cfg(test)]
#[path = "seerr/asking_tests.rs"]
mod asking_tests;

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
            submission(Kind::Tv, 7, None),
            serde_json::json!({"mediaId":7,"mediaType":"tv","seasons":"all"})
        );
        assert_eq!(
            submission(Kind::Tv, 7, Some(&[2, 3])),
            serde_json::json!({"mediaId":7,"mediaType":"tv","seasons":[2, 3]})
        );
        assert_eq!(
            submission(Kind::Movie, 8, None),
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
        // The last one has none, and the address is the application's to give.
        let posters: Vec<_> = found.iter().map(|one| one.poster).collect();
        assert_eq!(posters, [true, true, false]);
        assert!(found.iter().all(|one| one.picture.is_none()));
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
                // Every season asked for arrived; others are missing.
                ("46", Progress::Available),
                ("45", Progress::Available),
                ("44", Progress::Declined),
                ("43", Progress::Failed),
                // A 4K request is where its 4K copy is; 41 arrived and was
                // deleted, so there is nothing left to follow.
                ("42", Progress::Available),
            ]
        );
        assert_eq!(found[2].seasons, [2, 3]);
        let mut going_on = fixture("followed");
        going_on["results"][2]["status"] = 2.into();
        let going_on = parse_tracked(&going_on).unwrap();
        assert_eq!(going_on[2].state, Progress::Partial);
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
        assert!(found[1].poster && !found[2].poster);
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
