//! The download queue and the missing list of a Sonarr or Radarr server,
//! through their v3 API and an API key sent as `X-Api-Key`.
//!
//! Both servers share the same API shape: `GET /api/v3/queue` for what is
//! being fetched and `GET /api/v3/wanted/missing` for what is monitored and
//! not on disk. Only the first page of each is read; the totals come from
//! `totalRecords`.

use crate::http::{base, expect, json, secret, text};
use async_trait::async_trait;
use paapeos_core::model::{Download, Downloads, Wanted, WantedItem};
use paapeos_core::ports::{DownloadProvider, ProviderResult, WantedProvider};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

/// Items read from the queue.
const QUEUE_PAGE: &str = "50";
/// Items read from the missing list.
const MISSING_PAGE: &str = "20";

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
        }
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
        parse_queue(&body, self.flavour.label())
    }
}

#[async_trait]
impl WantedProvider for Arr {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn wanted(&self) -> ProviderResult<Wanted> {
        let body = self
            .get(
                "/api/v3/wanted/missing",
                &[
                    ("page", "1"),
                    ("pageSize", MISSING_PAGE),
                    ("monitored", "true"),
                    ("sortDirection", "descending"),
                ],
            )
            .await?;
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

/// Reads `GET /api/v3/queue`.
///
/// # Errors
///
/// [`ProviderError::Invalid`](paapeos_core::ports::ProviderError::Invalid)
/// when the body has no `records` list.
pub fn parse_queue(body: &Value, provider: &str) -> ProviderResult<Downloads> {
    let (records, total) = records(body, provider)?;
    let items = records
        .iter()
        .filter_map(|item| {
            let title = match (text(item, "/series/title"), text(item, "/movie/title")) {
                (Some(series), _) => match item.get("episode").and_then(episode) {
                    Some(episode) => format!("{series} · {episode}"),
                    None => series,
                },
                (None, Some(movie)) => movie,
                (None, None) => text(item, "/title")?,
            };
            let size = whole(item.get("size"));
            let left = whole(item.get("sizeleft"));
            #[allow(clippy::cast_precision_loss)]
            let progress_percent = match (size, left) {
                (Some(size), Some(left)) if size > 0 => {
                    Some((size.saturating_sub(left) as f64 / size as f64 * 100.0).clamp(0.0, 100.0))
                }
                _ => None,
            };
            let troubled = !matches!(
                text(item, "/trackedDownloadStatus").as_deref(),
                None | Some("ok")
            );
            let issue = text(item, "/errorMessage")
                .or_else(|| text(item, "/statusMessages/0/messages/0"))
                .or_else(|| text(item, "/statusMessages/0/title"))
                .or_else(|| text(item, "/trackedDownloadStatus"))
                .filter(|_| troubled);
            Some(Download {
                title,
                progress_percent,
                state: text(item, "/trackedDownloadState")
                    .or_else(|| text(item, "/status"))
                    .unwrap_or_default(),
                size_bytes: size,
                eta_seconds: text(item, "/timeleft").and_then(|t| parse_time_left(&t)),
                download_bytes_per_second: None,
                issue,
            })
        })
        .collect();
    Ok(Downloads {
        transfer: None,
        items,
        total,
    })
}

/// Reads `GET /api/v3/wanted/missing`: episodes with their series, or films.
///
/// # Errors
///
/// [`ProviderError::Invalid`](paapeos_core::ports::ProviderError::Invalid)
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
    use paapeos_core::ports::ProviderError;

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/arr/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn a_series_queue_names_the_episode() {
        let queue = parse_queue(&fixture("sonarr-queue"), "sonarr").unwrap();
        assert_eq!(queue.total, 3);
        assert_eq!(queue.items.len(), 2);
        let first = &queue.items[0];
        assert_eq!(first.title, "Some Series · S02E05 · The Fifth");
        assert_eq!(first.state, "downloading");
        assert_eq!(first.size_bytes, Some(1_000_000_000));
        assert_eq!(first.progress_percent, Some(75.0));
        assert_eq!(first.eta_seconds, Some(754));
        assert_eq!(first.health(), Health::Up);
        let stuck = &queue.items[1];
        assert_eq!(stuck.state, "importPending");
        assert_eq!(
            stuck.issue.as_deref(),
            Some("No files found are eligible for import")
        );
        assert_eq!(stuck.health(), Health::Degraded);
    }

    #[test]
    fn a_film_queue_names_the_film() {
        let queue = parse_queue(&fixture("radarr-queue"), "radarr").unwrap();
        assert_eq!(queue.items[0].title, "A Film");
        assert_eq!(queue.items[0].eta_seconds, Some(93_784));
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
