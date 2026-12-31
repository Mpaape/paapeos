//! The download queue and the missing list of a Sonarr or Radarr server,
//! through their v3 API and an API key sent as `X-Api-Key`.
//!
//! Both servers share the same API shape: `GET /api/v3/queue` for what is
//! being fetched and `GET /api/v3/wanted/missing` for what is monitored and
//! not on disk. The queue of missing items is read a page at a time, with the
//! totals from `totalRecords`; the queue that follows requests is read whole,
//! up to five pages of it.

use crate::http::{base, capped_body, expect, json, secret, send, text};
use async_trait::async_trait;
use paapeos_core::media_catalog::{picture_path, Picture, PictureKind, PICTURE_MAX};
use paapeos_core::media_requests::{Fetching, Kind};
use paapeos_core::model::{Download, Downloads, Wanted, WantedItem};
use paapeos_core::ports::{DownloadProvider, ProviderError, ProviderResult, WantedProvider};
use reqwest::Client;
use serde_json::{json, Value};
use std::path::PathBuf;

/// Items read from the queue.
const QUEUE_PAGE: &str = "50";
/// Items read at a time from the queue to follow requests: a series takes one
/// entry an episode, and a title left out would read as not being downloaded.
const FOLLOWED_PAGE: &str = "200";
/// How many such pages are read. A longer queue is an error.
const FOLLOWED_PAGES: u8 = 5;
/// Items read at a time from the missing list, and the most pages read.
const MISSING_PAGE: &str = "200";
const MISSING_PAGES: u8 = 10;

/// Which of the two servers it is: they differ in what a record embeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavour {
    /// Series and episodes.
    Sonarr,
    /// Films.
    Radarr,
}

impl Flavour {
    fn label(self) -> &'static str {
        match self {
            Flavour::Sonarr => "sonarr",
            Flavour::Radarr => "radarr",
        }
    }

    fn default_name(self) -> &'static str {
        match self {
            Flavour::Sonarr => "Sonarr",
            Flavour::Radarr => "Radarr",
        }
    }

    /// The query that makes a record carry its series and episode, or its film.
    fn includes(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Flavour::Sonarr => &[("includeSeries", "true"), ("includeEpisode", "true")],
            Flavour::Radarr => &[("includeMovie", "true")],
        }
    }
}

/// A Sonarr or Radarr server.
pub struct Arr {
    client: Client,
    url: String,
    name: String,
    flavour: Flavour,
    key_file: PathBuf,
    source_id: Option<String>,
}

impl Arr {
    /// A server at `url`, asked with the API key in `key_file`.
    pub fn new(
        client: Client,
        flavour: Flavour,
        url: &str,
        name: Option<&str>,
        key_file: PathBuf,
    ) -> Arr {
        Arr {
            client,
            url: base(url),
            name: name.unwrap_or(flavour.default_name()).to_string(),
            flavour,
            key_file,
            source_id: None,
        }
    }

    /// The service id paapeOS knows this server by.
    #[must_use]
    pub fn with_source_id(mut self, source: &str) -> Arr {
        self.source_id = Some(source.to_string());
        self
    }

    /// A poster of `item` from the server's own media cover endpoint.
    async fn picture(&self, item: &str, width: u32) -> ProviderResult<Picture> {
        let missing = || ProviderError::NotFound("no such picture".into());
        if item.is_empty() || item.len() > 32 || !item.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(missing());
        }
        let key = secret(&self.key_file, "API key").await?;
        let size = if width >= 480 { "500" } else { "250" };
        let url = format!("{}/api/v3/mediacover/{item}/poster-{size}.jpg", self.url);
        let request = self.client.get(url).header("X-Api-Key", key);
        let response = send(request, self.flavour.label()).await?;
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|header| header.to_str().ok())
            .and_then(paapeos_core::media_catalog::picture_type)
            .ok_or_else(|| ProviderError::Invalid("sonarr: not a picture".into()))?;
        let bytes = capped_body(response, self.flavour.label(), PICTURE_MAX).await?;
        Ok(Picture {
            content_type: content_type.to_owned(),
            bytes,
        })
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> ProviderResult<Value> {
        let key = secret(&self.key_file, "API key").await?;
        let request = self
            .client
            .get(format!("{}{path}", self.url))
            .query(query)
            .query(self.flavour.includes())
            .header("X-Api-Key", key);
        json(request, self.flavour.label()).await
    }
}

#[async_trait]
impl DownloadProvider for Arr {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn downloads(&self) -> ProviderResult<Downloads> {
        let body = self
            .get("/api/v3/queue", &[("page", "1"), ("pageSize", QUEUE_PAGE)])
            .await?;
        parse_queue_with(
            &body,
            self.flavour,
            self.flavour.label(),
            Some((&self.url, self.source_id.as_deref())),
        )
    }

    async fn download_picture(&self, item: &str, width: u32) -> ProviderResult<Picture> {
        self.picture(item, width).await
    }

    async fn fetching(&self) -> ProviderResult<Vec<Fetching>> {
        let mut whole: Vec<Value> = Vec::new();
        for page in 1..=FOLLOWED_PAGES {
            let page = page.to_string();
            let body = self
                .get(
                    "/api/v3/queue",
                    &[("page", &page), ("pageSize", FOLLOWED_PAGE)],
                )
                .await?;
            let (read, total) = records(&body, self.flavour.label())?;
            whole.extend_from_slice(read);
            // An empty page is the end too: the queue got shorter meanwhile.
            if read.is_empty() || whole.len() as u64 >= total {
                return parse_fetching(&json!({ "records": whole }), self.flavour);
            }
        }
        Err(ProviderError::Invalid(format!(
            "{}: the queue is too long to be read whole",
            self.flavour.label()
        )))
    }

    fn follows(&self) -> &'static [Kind] {
        match self.flavour {
            Flavour::Sonarr => &[Kind::Tv],
            Flavour::Radarr => &[Kind::Movie],
        }
    }
}

#[async_trait]
impl WantedProvider for Arr {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn wanted(&self) -> ProviderResult<Wanted> {
        let mut whole = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let mut total = 0;
        for page in 1..=MISSING_PAGES {
            let number = page.to_string();
            let body = self
                .get(
                    "/api/v3/wanted/missing",
                    &[
                        ("page", &number),
                        ("pageSize", MISSING_PAGE),
                        ("monitored", "true"),
                    ],
                )
                .await?;
            let (read, all) = records(&body, self.flavour.label())?;
            total = all;
            let before = whole.len();
            for item in read {
                let key = item
                    .get("id")
                    .map_or_else(|| item.to_string(), Value::to_string);
                if seen.contains(&key) {
                    continue;
                }
                seen.push(key);
                whole.push(item.clone());
            }
            if whole.len() as u64 >= total || whole.len() == before || read.is_empty() {
                break;
            }
        }
        let body = json!({ "records": whole, "totalRecords": total });
        parse_missing(&body, self.flavour.label())
    }
}

fn whole(value: Option<&Value>) -> Option<u64> {
    let number = value?.as_f64()?;
    // Finite and non-negative; sizes fit in u64.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    (number.is_finite() && number >= 0.0).then(|| number.round() as u64)
}

/// `S01E02 · Title` for an episode.
fn episode(item: &Value) -> Option<String> {
    let season = item.get("seasonNumber")?.as_u64()?;
    let number = item.get("episodeNumber")?.as_u64()?;
    Some(match text(item, "/title") {
        Some(title) => format!("S{season:02}E{number:02} · {title}"),
        None => format!("S{season:02}E{number:02}"),
    })
}

/// The time left as the servers write it, `[d.]hh:mm:ss`, in seconds.
#[must_use]
pub fn parse_time_left(text: &str) -> Option<u64> {
    let (days, clock) = match text.split_once('.') {
        Some((days, clock)) if !days.contains(':') => (days.parse::<u64>().ok()?, clock),
        _ => (0, text),
    };
    let mut parts = clock.split(':');
    let hours = parts.next()?.parse::<u64>().ok()?;
    let minutes = parts.next()?.parse::<u64>().ok()?;
    let seconds = parts.next()?.split('.').next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(((days * 24 + hours) * 60 + minutes) * 60 + seconds)
}

/// The records of a paged answer, and its `totalRecords`.
fn records<'a>(body: &'a Value, provider: &str) -> ProviderResult<(&'a Vec<Value>, u64)> {
    let items = expect(body.get("records"), provider, "records")?;
    let total = body
        .get("totalRecords")
        .and_then(Value::as_u64)
        .unwrap_or(items.len() as u64);
    Ok((items, total))
}

/// Reads `GET /api/v3/queue`, one item for each series or film.
///
/// # Errors
///
/// [`ProviderError::Invalid`]
/// when the body has no `records` list.
pub fn parse_queue(body: &Value, provider: &str) -> ProviderResult<Downloads> {
    let flavour = if provider == "radarr" {
        Flavour::Radarr
    } else {
        Flavour::Sonarr
    };
    parse_queue_with(body, flavour, provider, None)
}

struct QueueTitle {
    title: String,
    item: Option<String>,
    slug: Option<String>,
    size: Option<(u64, u64)>,
    eta: Option<u64>,
    speed: Option<u64>,
    state: Option<String>,
    issue: Option<String>,
}

fn safe_slug(slug: &str) -> Option<&str> {
    (!slug.is_empty()
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')))
    .then_some(slug)
}

fn parse_queue_with(
    body: &Value,
    flavour: Flavour,
    provider: &str,
    link: Option<(&str, Option<&str>)>,
) -> ProviderResult<Downloads> {
    let (records, total) = records(body, provider)?;
    let mut titles: Vec<(String, QueueTitle)> = Vec::new();
    for item in records {
        let series_id = item
            .get("seriesId")
            .and_then(Value::as_u64)
            .or_else(|| item.pointer("/series/id").and_then(Value::as_u64));
        let movie_id = item
            .get("movieId")
            .and_then(Value::as_u64)
            .or_else(|| item.pointer("/movie/id").and_then(Value::as_u64));
        let release = text(item, "/title");
        let (key, item_id, slug, title) = if let Some(id) = series_id {
            let title = text(item, "/series/title").or(release).unwrap_or_default();
            (
                format!("series:{id}"),
                Some(id.to_string()),
                text(item, "/series/titleSlug"),
                title,
            )
        } else if let Some(id) = movie_id {
            let title = text(item, "/movie/title").or(release).unwrap_or_default();
            (
                format!("movie:{id}"),
                Some(id.to_string()),
                text(item, "/movie/titleSlug"),
                title,
            )
        } else {
            let title = text(item, "/series/title")
                .or_else(|| text(item, "/movie/title"))
                .or(release)
                .unwrap_or_default();
            (format!("title:{title}"), None, None, title)
        };
        if title.is_empty() {
            continue;
        }
        let index = match titles
            .iter()
            .position(|(known, _)| known.as_str() == key.as_str())
        {
            Some(index) => index,
            None => {
                titles.push((
                    key,
                    QueueTitle {
                        title,
                        item: item_id,
                        slug,
                        size: Some((0, 0)),
                        eta: None,
                        speed: None,
                        state: None,
                        issue: None,
                    },
                ));
                titles.len() - 1
            }
        };
        let known = &mut titles[index].1;
        let size = whole(item.get("size"));
        let left = whole(item.get("sizeleft"));
        known.size = known.size.and_then(|(total_size, total_left)| {
            let (size, left) = (size?, left?);
            Some((
                total_size.saturating_add(size),
                total_left.saturating_add(left.min(size)),
            ))
        });
        let eta = text(item, "/timeleft").and_then(|t| parse_time_left(&t));
        known.eta = known.eta.max(eta);
        let rate = whole(item.get("dlspeed")).or_else(|| {
            left.zip(eta)
                .filter(|(_, eta)| *eta > 0)
                .map(|(left, eta)| left / eta)
        });
        if let Some(rate) = rate {
            known.speed = Some(known.speed.unwrap_or(0).saturating_add(rate));
        }
        let state = text(item, "/trackedDownloadState")
            .or_else(|| text(item, "/status"))
            .unwrap_or_default();
        let troubled = !matches!(
            text(item, "/trackedDownloadStatus").as_deref(),
            None | Some("ok")
        );
        let issue = text(item, "/errorMessage")
            .or_else(|| text(item, "/statusMessages/0/messages/0"))
            .or_else(|| text(item, "/statusMessages/0/title"))
            .or_else(|| text(item, "/trackedDownloadStatus"))
            .filter(|_| troubled);
        if let Some(issue) = issue {
            if known.issue.is_none() {
                known.issue = Some(issue);
                known.state = Some(state);
            }
        } else if known.state.is_none() {
            known.state = Some(state);
        }
    }
    let items = titles
        .into_iter()
        .map(|(_, title)| {
            #[allow(clippy::cast_precision_loss)]
            let progress_percent = match title.size {
                Some((size, left)) if size > 0 => {
                    Some((size.saturating_sub(left) as f64 / size as f64 * 100.0).clamp(0.0, 100.0))
                }
                _ => None,
            };
            let speed = title.speed.or_else(|| {
                let (_, left) = title.size?;
                let eta = title.eta.filter(|eta| *eta > 0)?;
                Some(left / eta)
            });
            let (url, picture) = match link {
                Some((base, source)) => {
                    let id = title.item.as_deref();
                    let page = match flavour {
                        Flavour::Sonarr => safe_slug(title.slug.as_deref().unwrap_or_default())
                            .or(id)
                            .map(|one| format!("{base}/series/{one}")),
                        Flavour::Radarr => safe_slug(title.slug.as_deref().unwrap_or_default())
                            .or(id)
                            .map(|one| format!("{base}/movie/{one}")),
                    };
                    let picture = source.zip(id).and_then(|(source, id)| {
                        picture_path(source, id, PictureKind::Poster, 320)
                    });
                    (Some(page.unwrap_or_else(|| base.to_string())), picture)
                }
                None => (None, None),
            };
            Download {
                title: title.title,
                progress_percent,
                state: title.state.unwrap_or_default(),
                size_bytes: title.size.map(|(size, _)| size),
                eta_seconds: title.eta,
                download_bytes_per_second: speed,
                issue: title.issue,
                url,
                picture,
            }
        })
        .collect();
    Ok(Downloads {
        transfer: None,
        items,
        total,
    })
}

/// The sentence a queue record gives when something is wrong with it: its
/// download is warned or failed, or its import is blocked, or pending with
/// messages. A record that says nothing more gives the word of its state.
fn stuck(item: &Value) -> Option<String> {
    let word = |pointer: &str| text(item, pointer).unwrap_or_default();
    let tracked = word("/trackedDownloadStatus");
    let state = word("/trackedDownloadState");
    let status = word("/status");
    let messages: Vec<String> = item["statusMessages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| text(entry, "/messages/0"))
        .collect();
    // What to say when the record has no sentence of its own.
    let word = if matches!(state.as_str(), "importBlocked" | "failed" | "failedPending") {
        &state
    } else if matches!(tracked.as_str(), "warning" | "error") {
        &tracked
    } else if matches!(
        status.as_str(),
        "warning" | "failed" | "downloadClientUnavailable"
    ) {
        &status
    } else if state == "importPending" && !messages.is_empty() {
        &state
    } else {
        return None;
    };
    text(item, "/errorMessage")
        .into_iter()
        .chain(messages.iter().cloned())
        .chain(text(item, "/statusMessages/0/title"))
        .find(|sentence| !sentence.trim().is_empty())
        .or_else(|| Some(word.clone()))
}

/// The entries of one title, added up.
#[derive(Default)]
struct Title {
    tmdb: Option<u64>,
    tvdb: Option<u64>,
    size: u64,
    left: u64,
    unsized_entry: bool,
    eta_secs: Option<u64>,
    stuck: Option<String>,
}

/// Reads `GET /api/v3/queue` by title: a film by its TMDB id, a series by its
/// TVDB id. The entries of one title become one, with their sizes added, the
/// longest time left and the first sentence; one entry of unknown size leaves
/// the title without a percentage.
///
/// # Errors
///
/// [`ProviderError::Invalid`]
/// when the body has no `records` list.
pub fn parse_fetching(body: &Value, flavour: Flavour) -> ProviderResult<Vec<Fetching>> {
    let (records, _) = records(body, flavour.label())?;
    let id = |item: &Value, pointer: &str| {
        item.pointer(pointer)
            .and_then(Value::as_u64)
            .filter(|id| *id > 0)
    };
    let mut titles: Vec<Title> = Vec::new();
    for item in records {
        let (tmdb, tvdb) = match flavour {
            Flavour::Radarr => (id(item, "/movie/tmdbId"), None),
            Flavour::Sonarr => (None, id(item, "/series/tvdbId")),
        };
        if tmdb.is_none() && tvdb.is_none() {
            continue;
        }
        let index = titles
            .iter()
            .position(|title| (title.tmdb, title.tvdb) == (tmdb, tvdb))
            .unwrap_or_else(|| {
                titles.push(Title {
                    tmdb,
                    tvdb,
                    ..Title::default()
                });
                titles.len() - 1
            });
        let title = &mut titles[index];
        match (whole(item.get("size")), whole(item.get("sizeleft"))) {
            (Some(size), Some(left)) if size > 0 => {
                title.size = title.size.saturating_add(size);
                title.left = title.left.saturating_add(left.min(size));
            }
            _ => title.unsized_entry = true,
        }
        let eta = text(item, "/timeleft").and_then(|t| parse_time_left(&t));
        title.eta_secs = title.eta_secs.max(eta);
        if title.stuck.is_none() {
            title.stuck = stuck(item);
        }
    }
    Ok(titles
        .into_iter()
        .map(|title| {
            let percent = (!title.unsized_entry && title.size > 0).then(|| {
                let done = u128::from(title.size - title.left) * 100 / u128::from(title.size);
                u8::try_from(done).unwrap_or(100)
            });
            Fetching {
                tmdb: title.tmdb,
                tvdb: title.tvdb,
                percent,
                eta_secs: title.eta_secs,
                stuck: title.stuck,
            }
        })
        .collect())
}

/// Reads `GET /api/v3/wanted/missing`: episodes with their series, or films.
///
/// # Errors
///
/// [`ProviderError::Invalid`]
/// when the body has no `records` list.
pub fn parse_missing(body: &Value, provider: &str) -> ProviderResult<Wanted> {
    let (records, total) = records(body, provider)?;
    let items = records
        .iter()
        .filter_map(|item| match text(item, "/series/title") {
            Some(series) => Some(WantedItem {
                title: series,
                detail: episode(item),
                released: text(item, "/airDateUtc"),
            }),
            None => Some(WantedItem {
                title: text(item, "/title")?,
                detail: item
                    .get("year")
                    .and_then(Value::as_u64)
                    .filter(|year| *year > 0)
                    .map(|year| year.to_string()),
                released: text(item, "/digitalRelease")
                    .or_else(|| text(item, "/physicalRelease"))
                    .or_else(|| text(item, "/inCinemas")),
            }),
        })
        .collect();
    Ok(Wanted { items, total })
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::Health;

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/arr/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn a_series_queue_names_the_series() {
        let queue = parse_queue(&fixture("sonarr-queue"), "sonarr").unwrap();
        assert_eq!(queue.total, 3);
        assert_eq!(queue.items.len(), 2);
        let first = &queue.items[0];
        assert_eq!(first.title, "Some Series");
        assert_eq!(first.state, "downloading");
        assert_eq!(first.size_bytes, Some(1_000_000_000));
        assert_eq!(first.progress_percent, Some(75.0));
        assert_eq!(first.eta_seconds, Some(754));
        assert_eq!(first.download_bytes_per_second, Some(331_564));
        assert_eq!(first.health(), Health::Up);
        let stuck = &queue.items[1];
        assert_eq!(stuck.title, "Other Series");
        assert_eq!(stuck.state, "importPending");
        assert_eq!(
            stuck.issue.as_deref(),
            Some("No files found are eligible for import")
        );
        assert_eq!(stuck.health(), Health::Degraded);
    }

    #[test]
    fn the_entries_of_one_title_are_one_line_with_its_cover_and_page() {
        let record = |left: u64, eta: &str| {
            json!({
                "seriesId": 12,
                "series": { "title": "Some Series", "titleSlug": "some-series" },
                "size": 1000,
                "sizeleft": left,
                "timeleft": eta,
                "trackedDownloadStatus": "ok",
                "trackedDownloadState": "downloading"
            })
        };
        let body = json!({
            "totalRecords": 2,
            "records": [record(500, "00:00:10"), record(250, "00:00:05")]
        });
        let queue = parse_queue_with(
            &body,
            Flavour::Sonarr,
            "sonarr",
            Some(("https://sonarr.example.org", Some("series-manager"))),
        )
        .unwrap();
        assert_eq!(queue.items.len(), 1);
        let item = &queue.items[0];
        assert_eq!(item.title, "Some Series");
        assert_eq!(item.size_bytes, Some(2000));
        assert_eq!(item.progress_percent, Some(62.5));
        assert_eq!(item.eta_seconds, Some(10));
        assert_eq!(
            item.url.as_deref(),
            Some("https://sonarr.example.org/series/some-series")
        );
        assert_eq!(
            item.picture.as_deref(),
            Some("/api/v1/media/catalog/series-manager/picture/12?kind=poster&width=320")
        );
    }

    #[test]
    fn a_film_queue_names_the_film() {
        let queue = parse_queue(&fixture("radarr-queue"), "radarr").unwrap();
        assert_eq!(queue.items[0].title, "A Film");
        assert_eq!(queue.items[0].eta_seconds, Some(93_784));
    }

    #[test]
    fn a_film_is_followed_by_its_tmdb_id() {
        let found = parse_fetching(&fixture("radarr-follow"), Flavour::Radarr).unwrap();
        assert_eq!(
            found,
            [Fetching {
                tmdb: Some(603),
                tvdb: None,
                percent: Some(37),
                eta_secs: Some(1260),
                stuck: None,
            }]
        );
    }

    /// The titles followed in a queue of `entries` films, and the pages asked.
    async fn followed(entries: u64) -> (ProviderResult<Vec<Fetching>>, usize) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        let app = axum::Router::new().fallback(move |uri: axum::http::Uri| {
            let count = count.clone();
            async move {
                count.fetch_add(1, Ordering::SeqCst);
                let number = |name: &str| -> u64 {
                    url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
                        .find(|(key, _)| key == name)
                        .and_then(|(_, value)| value.parse().ok())
                        .unwrap()
                };
                let size = number("pageSize");
                let first = (number("page") - 1) * size;
                let records: Vec<Value> = (first..entries.min(first + size))
                    .map(|n| json!({"size": 100, "sizeleft": 50, "movie": {"tmdbId": n + 1}}))
                    .collect();
                axum::Json(json!({"totalRecords": entries, "records": records}))
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let key = tempfile::TempDir::with_prefix("paapeos-arr-").unwrap();
        let key = key.path().join("d");
        std::fs::write(&key, "fixture-key").unwrap();
        let films = Arr::new(
            Client::new(),
            Flavour::Radarr,
            &format!("http://{address}"),
            None,
            key.clone(),
        );
        let found = films.fetching().await;
        (found, asked.load(Ordering::SeqCst))
    }

    #[tokio::test]
    async fn a_queue_is_followed_page_after_page_and_never_in_part() {
        let (found, asked) = followed(450).await;
        let found = found.unwrap();
        assert_eq!((found.len(), asked), (450, 3));
        assert_eq!(found[449].tmdb, Some(450));
        let (found, asked) = followed(0).await;
        assert_eq!((found.unwrap().len(), asked), (0, 1));
        let (found, asked) = followed(1_000).await;
        assert_eq!((found.unwrap().len(), asked), (1_000, 5));
        let (found, asked) = followed(1_200).await;
        assert!(matches!(found, Err(ProviderError::Invalid(_))));
        assert_eq!(asked, 5);
    }

    #[test]
    fn a_series_is_one_however_many_entries_it_has() {
        let found = parse_fetching(&fixture("sonarr-follow"), Flavour::Sonarr).unwrap();
        assert_eq!(found.len(), 4);
        // Three entries: 4 GB of which 2.75 GB are left, the longest time.
        assert_eq!(
            (found[0].tmdb, found[0].tvdb, found[0].percent),
            (None, Some(377_543), Some(31))
        );
        assert_eq!((found[0].eta_secs, &found[0].stuck), (Some(2400), &None));
        assert_eq!(
            found[1].stuck.as_deref(),
            Some("The download is stalled with no connections")
        );
        assert_eq!(found[1].percent, Some(20));
        assert_eq!(
            found[2].stuck.as_deref(),
            Some("No files found are eligible for import in /downloads/complete/Series.14.S01E01.1080p")
        );
        assert_eq!(found[2].percent, Some(100));
        // No size: no percentage, neither 0 nor 100.
        assert_eq!((found[3].percent, &found[3].stuck), (None, &None));
    }

    #[test]
    fn only_something_wrong_is_stuck() {
        let record = |state: &str, tracked: &str, status: &str, messages: &[&str]| {
            serde_json::json!({
                "trackedDownloadState": state,
                "trackedDownloadStatus": tracked,
                "status": status,
                "statusMessages": [{"title": "Release.Name", "messages": messages}],
            })
        };
        assert_eq!(stuck(&record("downloading", "ok", "queued", &[])), None);
        assert_eq!(stuck(&record("importing", "ok", "completed", &[])), None);
        assert_eq!(
            stuck(&record("importPending", "ok", "completed", &["Sample"])).as_deref(),
            Some("Sample")
        );
        assert_eq!(
            stuck(&serde_json::json!({"status": "downloadClientUnavailable"})).as_deref(),
            Some("downloadClientUnavailable")
        );
        assert_eq!(
            stuck(&serde_json::json!({"trackedDownloadState": "importBlocked"})).as_deref(),
            Some("importBlocked")
        );
    }

    #[test]
    fn missing_episodes_and_films() {
        let series = parse_missing(&fixture("sonarr-missing"), "sonarr").unwrap();
        assert_eq!(series.total, 42);
        assert_eq!(series.items[0].title, "Some Series");
        assert_eq!(
            series.items[0].detail.as_deref(),
            Some("S02E06 · The Sixth")
        );
        assert_eq!(
            series.items[0].released.as_deref(),
            Some("2026-01-05T02:00:00Z")
        );
        let films = parse_missing(&fixture("radarr-missing"), "radarr").unwrap();
        assert_eq!(films.total, 1);
        assert_eq!(films.items[0].title, "Another Film");
        assert_eq!(films.items[0].detail.as_deref(), Some("2025"));
        assert_eq!(
            films.items[0].released.as_deref(),
            Some("2025-11-20T00:00:00Z")
        );
    }

    #[test]
    fn an_unexpected_answer_is_an_error() {
        let error = parse_queue(&serde_json::json!({"message": "x"}), "sonarr").unwrap_err();
        assert!(matches!(error, ProviderError::Invalid(_)));
        assert!(parse_missing(&serde_json::json!([]), "radarr").is_err());
    }

    #[test]
    fn time_left_is_read_with_or_without_days() {
        assert_eq!(parse_time_left("00:12:34"), Some(754));
        assert_eq!(parse_time_left("1.02:03:04"), Some(93_784));
        assert_eq!(parse_time_left("00:00:05.1234567"), Some(5));
        assert_eq!(parse_time_left("soon"), None);
    }
}
