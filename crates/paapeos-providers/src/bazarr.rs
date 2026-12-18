//! Missing subtitles of a Bazarr subtitle manager, through its API and an API
//! key sent as `X-API-KEY`.
//!
//! Reads `GET /api/badges` for the providers with problems,
//! `GET /api/episodes/wanted` and `GET /api/movies/wanted` for the first
//! items missing subtitles (and their totals), and `GET /api/system/health`
//! for its health issues.

use crate::http::{base, expect, json, secret, text};
use async_trait::async_trait;
use paapeos_core::model::{SubtitleIssue, Subtitles, WantedSubtitle};
use paapeos_core::ports::{ProviderError, ProviderResult, SubtitleProvider};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

/// Wanted episodes and wanted films read, each.
const WANTED_PAGE: &str = "10";

/// A Bazarr server.
pub struct Bazarr {
    client: Client,
    url: String,
    name: String,
    key_file: PathBuf,
}

impl Bazarr {
    /// A server at `url`, asked with the API key in `key_file`.
    pub fn new(client: Client, url: &str, name: Option<&str>, key_file: PathBuf) -> Bazarr {
        Bazarr {
            client,
            url: base(url),
            name: name.unwrap_or("Bazarr").to_string(),
            key_file,
        }
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> ProviderResult<Value> {
        let key = secret(&self.key_file, "API key").await?;
        let request = self
            .client
            .get(format!("{}{path}", self.url))
            .query(query)
            .header("X-API-KEY", key);
        json(request, "bazarr").await
    }
}

#[async_trait]
impl SubtitleProvider for Bazarr {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn subtitles(&self) -> ProviderResult<Subtitles> {
        let page = [("start", "0"), ("length", WANTED_PAGE)];
        let (badges, episodes, movies, health) = futures::try_join!(
            self.get("/api/badges", &[]),
            self.get("/api/episodes/wanted", &page),
            self.get("/api/movies/wanted", &page),
            self.get("/api/system/health", &[]),
        )?;
        parse_subtitles(&badges, &episodes, &movies, &health)
    }
}

/// The missing languages of a wanted item, by name.
fn languages(item: &Value) -> Vec<String> {
    item.get("missing_subtitles")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|language| {
                    text(language, "/name")
                        .or_else(|| text(language, "/code2"))
                        .or_else(|| text(language, "/code3"))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The records of a wanted page and its `total`.
fn wanted_page<'a>(body: &'a Value, what: &str) -> ProviderResult<(&'a Vec<Value>, u64)> {
    let items = expect(body.get("data"), "bazarr", what)?;
    let total = body
        .get("total")
        .and_then(Value::as_u64)
        .unwrap_or(items.len() as u64);
    Ok((items, total))
}

/// Reads `GET /api/badges`, `GET /api/episodes/wanted`,
/// `GET /api/movies/wanted` and `GET /api/system/health`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when an answer lacks the fields or the list
/// the API returns.
pub fn parse_subtitles(
    badges: &Value,
    episodes: &Value,
    movies: &Value,
    health: &Value,
) -> ProviderResult<Subtitles> {
    let provider_issues = badges
        .get("providers")
        .and_then(Value::as_u64)
        .ok_or_else(|| {
            ProviderError::Invalid("bazarr: unexpected response, no provider count".to_string())
        })?;
    let (episode_items, episodes_total) = wanted_page(episodes, "wanted episode")?;
    let (movie_items, movies_total) = wanted_page(movies, "wanted film")?;
    let wanted = episode_items
        .iter()
        .filter_map(|item| {
            let title = text(item, "/seriesTitle")?;
            let number = text(item, "/episode_number");
            let name = text(item, "/episodeTitle");
            let detail = match (number, name) {
                (Some(number), Some(name)) => Some(format!("{number} \u{2014} {name}")),
                (Some(number), None) => Some(number),
                (None, Some(name)) => Some(name),
                (None, None) => None,
            };
            Some(WantedSubtitle {
                title,
                detail,
                languages: languages(item),
            })
        })
        .chain(movie_items.iter().filter_map(|item| {
            let title = text(item, "/title")?;
            Some(WantedSubtitle {
                title,
                detail: None,
                languages: languages(item),
            })
        }))
        .collect();
    let health = expect(health.get("data"), "bazarr", "health")?
        .iter()
        .filter_map(|item| {
            let object = text(item, "/object");
            let issue = text(item, "/issue");
            (object.is_some() || issue.is_some()).then_some(SubtitleIssue { object, issue })
        })
        .collect();
    Ok(Subtitles {
        episodes: episodes_total,
        movies: movies_total,
        provider_issues,
        wanted,
        health,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/bazarr/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn wanted_subtitles_are_read_episodes_first() {
        let parsed = parse_subtitles(
            &fixture("badges"),
            &fixture("episodes-wanted"),
            &fixture("movies-wanted"),
            &fixture("health"),
        )
        .unwrap();
        assert_eq!(parsed.episodes, 4);
        assert_eq!(parsed.movies, 1);
        assert_eq!(parsed.provider_issues, 1);
        assert_eq!(parsed.wanted.len(), 2);
        assert_eq!(parsed.wanted[0].title, "Example Show");
        assert_eq!(
            parsed.wanted[0].detail.as_deref(),
            Some("1x2 \u{2014} The Second")
        );
        assert_eq!(parsed.wanted[0].languages, ["Portuguese", "English"]);
        assert_eq!(parsed.wanted[1].title, "Example Film");
        assert_eq!(parsed.wanted[1].detail, None);
        assert_eq!(parsed.wanted[1].languages, ["English"]);
        assert_eq!(parsed.health.len(), 1);
        assert_eq!(
            parsed.health[0].object.as_deref(),
            Some("/shows/Example Show")
        );
        assert_eq!(
            parsed.health[0].issue.as_deref(),
            Some("Root folder is not accessible")
        );
    }

    #[test]
    fn an_unexpected_answer_is_an_error() {
        let empty = serde_json::json!({});
        assert!(parse_subtitles(
            &fixture("badges"),
            &empty,
            &fixture("movies-wanted"),
            &fixture("health")
        )
        .is_err());
        assert!(parse_subtitles(
            &fixture("badges"),
            &fixture("episodes-wanted"),
            &empty,
            &fixture("health")
        )
        .is_err());
        assert!(parse_subtitles(
            &fixture("badges"),
            &fixture("episodes-wanted"),
            &fixture("movies-wanted"),
            &empty
        )
        .is_err());
        assert!(parse_subtitles(
            &empty,
            &fixture("episodes-wanted"),
            &fixture("movies-wanted"),
            &fixture("health")
        )
        .is_err());
    }
}
