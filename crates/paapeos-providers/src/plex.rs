//! Libraries and current playback of a Plex server.

use crate::http::{base, json, secret, text};
use async_trait::async_trait;
use futures::future::join_all;
use paapeos_core::model::{Library, Playback};
use paapeos_core::ports::ProviderError;
use paapeos_core::ports::{MediaProvider, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

/// A [`MediaProvider`] that reads the libraries and the current playback of
/// a Plex Media Server, authenticated by its `X-Plex-Token`.
pub struct Plex {
    client: Client,
    url: String,
    name: String,
    token_file: PathBuf,
}

impl Plex {
    /// A server at `url`, shown as `name` ("Plex" when `None`). The token is
    /// read from `token_file` on every request.
    pub fn new(client: Client, url: &str, name: Option<&str>, token_file: PathBuf) -> Plex {
        Plex {
            client,
            url: base(url),
            name: name.unwrap_or("Plex").to_string(),
            token_file,
        }
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> ProviderResult<Value> {
        let token = secret(&self.token_file, "Plex token").await?;
        let request = self
            .client
            .get(format!("{}{path}", self.url))
            .query(query)
            .header("X-Plex-Token", token)
            .header("Accept", "application/json");
        json(request, "plex").await
    }
}

#[async_trait]
impl MediaProvider for Plex {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn libraries(&self) -> ProviderResult<Vec<Library>> {
        let sections = parse_sections(&self.get("/library/sections", &[]).await?)?;
        let libraries = sections.into_iter().map(|(key, title, kind)| async move {
            // Asking for zero items returns only the total.
            let count = self
                .get(
                    &format!("/library/sections/{key}/all"),
                    &[
                        ("X-Plex-Container-Start", "0"),
                        ("X-Plex-Container-Size", "0"),
                    ],
                )
                .await
                .ok();
            Library {
                title,
                kind,
                items: count.as_ref().and_then(parse_total),
            }
        });
        Ok(join_all(libraries).await)
    }

    async fn playing(&self) -> ProviderResult<Vec<Playback>> {
        parse_sessions(&self.get("/status/sessions", &[]).await?)
    }
}

/// The list under `MediaContainer`. Plex leaves the list out when it is
/// empty, but a body without `MediaContainer` is not a Plex answer.
fn list<'a>(body: &'a Value, key: &str) -> ProviderResult<&'a [Value]> {
    let container = body
        .get("MediaContainer")
        .filter(|container| container.is_object())
        .ok_or_else(|| {
            ProviderError::Invalid("plex: unexpected response, no MediaContainer".to_string())
        })?;
    Ok(container
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default())
}

/// Each library as (key, title, kind), sorted by title.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `MediaContainer`.
pub fn parse_sections(body: &Value) -> ProviderResult<Vec<(String, String, String)>> {
    let mut sections: Vec<(String, String, String)> = list(body, "Directory")?
        .iter()
        .filter_map(|item| {
            Some((
                text(item, "/key")?,
                text(item, "/title")?,
                text(item, "/type").unwrap_or_default(),
            ))
        })
        .collect();
    sections.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(sections)
}

/// The `totalSize` of a `MediaContainer` answer: how many items a library
/// holds when asked for zero of them.
///
/// # Examples
///
/// ```
/// use paapeos_providers::plex::parse_total;
///
/// let body = serde_json::json!({"MediaContainer": {"totalSize": 42}});
/// assert_eq!(parse_total(&body), Some(42));
/// assert_eq!(parse_total(&serde_json::json!({})), None);
/// ```
pub fn parse_total(body: &Value) -> Option<u64> {
    body.pointer("/MediaContainer/totalSize")
        .and_then(Value::as_u64)
}

/// What is playing, from `GET /status/sessions`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `MediaContainer`.
pub fn parse_sessions(body: &Value) -> ProviderResult<Vec<Playback>> {
    Ok(list(body, "Metadata")?
        .iter()
        .filter_map(|item| {
            let title = text(item, "/title")?;
            // An episode is shown with its series.
            let title = match text(item, "/grandparentTitle") {
                Some(series) => format!("{series} · {title}"),
                None => title,
            };
            Some(Playback {
                title,
                user: text(item, "/User/title"),
                player: text(item, "/Player/title"),
                state: text(item, "/Player/state"),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn libraries_are_sorted_by_title() {
        let body = json!({ "MediaContainer": { "Directory": [
            { "key": "2", "title": "Shows", "type": "show" },
            { "key": "1", "title": "Films", "type": "movie" },
            { "title": "no key" }
        ]}});
        assert_eq!(
            parse_sections(&body).unwrap(),
            vec![
                ("1".to_string(), "Films".to_string(), "movie".to_string()),
                ("2".to_string(), "Shows".to_string(), "show".to_string()),
            ]
        );
        assert!(parse_sections(&json!({ "MediaContainer": {} }))
            .unwrap()
            .is_empty());
        assert!(parse_sections(&json!({ "errors": [] })).is_err());
    }

    #[test]
    fn the_total_comes_from_the_container() {
        let body = json!({ "MediaContainer": { "size": 0, "totalSize": 42 } });
        assert_eq!(parse_total(&body), Some(42));
        assert_eq!(parse_total(&json!({})), None);
    }

    #[test]
    fn an_episode_is_named_with_its_series() {
        let body = json!({ "MediaContainer": { "size": 2, "Metadata": [
            { "title": "Pilot", "grandparentTitle": "Some Series",
              "User": { "title": "ana" }, "Player": { "title": "TV", "state": "playing" } },
            { "title": "A Film" }
        ]}});
        let sessions = parse_sessions(&body).unwrap();
        assert_eq!(sessions[0].title, "Some Series · Pilot");
        assert_eq!(sessions[0].user.as_deref(), Some("ana"));
        assert_eq!(sessions[0].state.as_deref(), Some("playing"));
        assert_eq!(sessions[1].title, "A Film");
        assert_eq!(sessions[1].player, None);
        assert!(parse_sessions(&json!({ "MediaContainer": { "size": 0 } }))
            .unwrap()
            .is_empty());
    }
}
