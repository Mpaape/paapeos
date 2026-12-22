//! Libraries and current playback of a Jellyfin server.

use crate::http::{base, expect, json, secret, text};
use async_trait::async_trait;
use futures::future::join_all;
use paapeos_core::model::{Library, Playback};
use paapeos_core::ports::{MediaProvider, ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

/// A [`MediaProvider`] that reads the libraries and the current playback of
/// a Jellyfin server, authenticated by an API key.
pub struct Jellyfin {
    client: Client,
    url: String,
    name: String,
    token_file: PathBuf,
}

impl Jellyfin {
    /// A server at `url`, shown as `name` ("Jellyfin" when `None`). The API
    /// key is read from `token_file` on every request.
    pub fn new(client: Client, url: &str, name: Option<&str>, token_file: PathBuf) -> Jellyfin {
        Jellyfin {
            client,
            url: base(url),
            name: name.unwrap_or("Jellyfin").to_string(),
            token_file,
        }
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> ProviderResult<Value> {
        let key = secret(&self.token_file, "Jellyfin API key").await?;
        // The only scheme Jellyfin still accepts by default: `X-Emby-Token`
        // and `api_key` are off since 12.0.
        let request = self
            .client
            .get(format!("{}{path}", self.url))
            .query(query)
            .header(
                reqwest::header::AUTHORIZATION,
                format!("MediaBrowser Token=\"{key}\""),
            );
        json(request, "jellyfin").await
    }

    /// How many items of `types` the library holds; `None` when the server
    /// does not say.
    async fn count(&self, library: &str, types: &str) -> Option<u64> {
        let body = self
            .get(
                "/Items",
                &[
                    ("parentId", library),
                    ("recursive", "true"),
                    ("includeItemTypes", types),
                    // Asking for zero items returns only the total.
                    ("limit", "0"),
                    ("enableTotalRecordCount", "true"),
                ],
            )
            .await
            .ok()?;
        parse_total(&body)
    }
}

#[async_trait]
impl MediaProvider for Jellyfin {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn libraries(&self) -> ProviderResult<Vec<Library>> {
        let folders = parse_folders(&self.get("/Library/VirtualFolders", &[]).await?)?;
        let libraries = folders.into_iter().map(|(id, title, kind)| async move {
            let items = match counted_types(&kind) {
                Some(types) => self.count(&id, types).await,
                None => None,
            };
            Library { title, kind, items }
        });
        Ok(join_all(libraries).await)
    }

    async fn playing(&self) -> ProviderResult<Vec<Playback>> {
        parse_sessions(&self.get("/Sessions", &[]).await?)
    }
}

/// What counts as one item in a library of this `CollectionType`: what the
/// person sees listed in it. `None` for a kind that is not known, whose
/// count is then left unsaid.
fn counted_types(kind: &str) -> Option<&'static str> {
    match kind {
        "movies" => Some("Movie"),
        "tvshows" => Some("Series"),
        "music" => Some("MusicAlbum"),
        "musicvideos" => Some("MusicVideo"),
        "homevideos" => Some("Video,Photo"),
        "boxsets" => Some("BoxSet"),
        "books" => Some("Book,AudioBook"),
        "mixed" => Some("Movie,Series"),
        _ => None,
    }
}

/// Each library of `GET /Library/VirtualFolders` as (id, title, kind),
/// sorted by title. A mixed library may come without a `CollectionType`.
fn parse_folders(body: &Value) -> ProviderResult<Vec<(String, String, String)>> {
    let mut folders: Vec<(String, String, String)> = expect(Some(body), "jellyfin", "library")?
        .iter()
        .filter_map(|folder| {
            Some((
                text(folder, "/ItemId")?,
                text(folder, "/Name")?,
                text(folder, "/CollectionType").unwrap_or_else(|| "mixed".to_string()),
            ))
        })
        .collect();
    folders.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(folders)
}

/// The `TotalRecordCount` of a `GET /Items` answer.
fn parse_total(body: &Value) -> Option<u64> {
    body.get("TotalRecordCount").and_then(Value::as_u64)
}

/// The sessions of `GET /Sessions` that have something playing; a session
/// that is only signed in is left out.
fn parse_sessions(body: &Value) -> ProviderResult<Vec<Playback>> {
    let sessions = body.as_array().ok_or_else(|| {
        ProviderError::Invalid("jellyfin: unexpected response, no session list".to_string())
    })?;
    Ok(sessions
        .iter()
        .filter_map(|session| {
            let title = text(session, "/NowPlayingItem/Name")?;
            // An episode is shown with its series.
            let title = match text(session, "/NowPlayingItem/SeriesName") {
                Some(series) => format!("{series} · {title}"),
                None => title,
            };
            let paused = session
                .pointer("/PlayState/IsPaused")
                .and_then(Value::as_bool);
            Some(Playback {
                title,
                user: text(session, "/UserName"),
                player: text(session, "/DeviceName"),
                state: paused.map(|p| if p { "paused" } else { "playing" }.to_string()),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Fake;
    use axum::extract::{Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::get;
    use axum::{Json, Router};
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use serde_json::json;
    use std::collections::HashMap;

    const FOLDERS: &str = include_str!("../tests/fixtures/jellyfin/folders.json");
    const SESSIONS: &str = include_str!("../tests/fixtures/jellyfin/sessions.json");
    const COUNT: &str = include_str!("../tests/fixtures/jellyfin/count.json");

    fn fixture(raw: &str) -> Value {
        serde_json::from_str(raw).unwrap()
    }

    #[test]
    fn libraries_are_read_and_sorted_by_title() {
        let folders = parse_folders(&fixture(FOLDERS)).unwrap();
        let titles: Vec<(&str, &str)> = folders
            .iter()
            .map(|(_, title, kind)| (title.as_str(), kind.as_str()))
            .collect();
        assert_eq!(
            titles,
            [
                ("Films", "movies"),
                ("Music", "music"),
                ("Other", "mixed"),
                ("Shows", "tvshows")
            ]
        );
        assert_eq!(folders[0].0, "db4c1708cbb5dd1676284a40f2950aba");
        assert!(parse_folders(&json!({ "error": "x" })).is_err());
        assert_eq!(parse_total(&fixture(COUNT)), Some(1));
        assert_eq!(parse_total(&json!({ "Items": [] })), None);
        assert_eq!(counted_types("playlists"), None);
    }

    #[test]
    fn only_what_plays_is_listed_with_its_series() {
        let sessions = parse_sessions(&fixture(SESSIONS)).unwrap();
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].title, "Paper Boat");
        assert_eq!(sessions[0].user.as_deref(), Some("ana"));
        assert_eq!(sessions[0].player.as_deref(), Some("Tablet"));
        assert_eq!(sessions[0].state.as_deref(), Some("playing"));
        assert_eq!(sessions[1].title, "Paper Boats · Pilot");
        assert_eq!(sessions[1].state.as_deref(), Some("paused"));
        assert!(parse_sessions(&json!({})).is_err());
    }

    /// The screen shows the kind under its name; without one a person would
    /// read `tvshows`.
    #[test]
    fn every_kind_has_a_name_in_each_language() {
        let i18n = I18n::load().unwrap();
        for kind in [
            "movies",
            "tvshows",
            "music",
            "musicvideos",
            "homevideos",
            "boxsets",
            "books",
            "mixed",
        ] {
            assert!(counted_types(kind).is_some(), "{kind}");
            for lang in [Lang::En, Lang::Es, Lang::Pt] {
                let key = format!("media.library.{kind}");
                assert!(i18n.has(lang, &key), "{key} in {lang:?}");
            }
        }
    }

    fn authorised(headers: &HeaderMap) -> Result<(), StatusCode> {
        let sent = headers.get("authorization").and_then(|v| v.to_str().ok());
        let legacy = headers.contains_key("x-emby-token");
        if sent == Some("MediaBrowser Token=\"example-key\"") && !legacy {
            Ok(())
        } else {
            Err(StatusCode::UNAUTHORIZED)
        }
    }

    /// A server whose count fails for the shows.
    async fn server() -> String {
        async fn body(headers: HeaderMap, State(raw): State<&'static str>) -> Answer {
            authorised(&headers)?;
            Ok(Json(serde_json::from_str(raw).unwrap()))
        }
        async fn items(headers: HeaderMap, Query(query): Query<HashMap<String, String>>) -> Answer {
            authorised(&headers)?;
            assert_eq!(query["recursive"], "true");
            assert_eq!(query["limit"], "0");
            assert_eq!(query["enableTotalRecordCount"], "true");
            assert!(!query.contains_key("api_key"));
            if query["includeItemTypes"] == "Series" {
                return Err(StatusCode::INTERNAL_SERVER_ERROR);
            }
            Ok(Json(serde_json::from_str(COUNT).unwrap()))
        }
        type Answer = Result<Json<Value>, StatusCode>;
        let app = Router::new()
            .route("/Library/VirtualFolders", get(body).with_state(FOLDERS))
            .route("/Sessions", get(body).with_state(SESSIONS))
            .route("/Items", get(items));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        url
    }

    /// An adapter with `key` in its credential file, which lasts as long as
    /// the [`Fake`] that is returned with it.
    async fn jellyfin(key: &str) -> (Jellyfin, Fake) {
        let files = Fake::start(Vec::new()).await;
        let token_file = files.token(key);
        let media = Jellyfin::new(Client::new(), &server().await, None, token_file);
        (media, files)
    }

    #[tokio::test]
    async fn a_failed_count_is_unknown_not_zero() {
        let (media, _files) = jellyfin("example-key").await;
        let libraries = media.libraries().await.unwrap();
        let items: Vec<(&str, Option<u64>)> = libraries
            .iter()
            .map(|l| (l.title.as_str(), l.items))
            .collect();
        assert_eq!(
            items,
            [
                ("Films", Some(1)),
                ("Music", Some(1)),
                ("Other", Some(1)),
                ("Shows", None)
            ]
        );
        assert_eq!(media.playing().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_wrong_key_is_unauthorised() {
        let (media, _files) = jellyfin("another-key").await;
        assert!(matches!(
            media.libraries().await,
            Err(ProviderError::Unauthorized(_))
        ));
        assert!(matches!(
            media.playing().await,
            Err(ProviderError::Unauthorized(_))
        ));
    }
}
