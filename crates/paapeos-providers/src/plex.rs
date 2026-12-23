//! Libraries and current playback of a Plex server, and the applications
//! that can be told to play from it.
//!
//! What the calls to players (`players.rs`) rest on, read in public documents:
//!
//! - <https://developer.plex.tv/pms/>, the server's own reference:
//!   `GET /identity` (`machineIdentifier`), `POST /playQueues` (`type`, `uri`,
//!   `continuous`; answers `playQueueID`), addresses of items as
//!   `server://{server}/{provider}/{path}`, and `/security/token?type=delegation&scope=all`:
//!   a temporary token with the caller's own access, valid for up to 48 hours
//!   and lost when the server restarts. Every verb is answered, `POST` is the
//!   one preferred. `GET /status/sessions`: each entry is the item that plays
//!   (`ratingKey`, `parentRatingKey`, `grandparentRatingKey`) with its
//!   `Player` (`machineIdentifier`, `state`). `/clients` and `/player/…` are
//!   not in it.
//! - <https://github.com/plexinc/plex-media-player/wiki/Remote-control-API>,
//!   the vendor's description of the protocol: `/clients` with
//!   `protocolCapabilities`; `playback/playMedia` with `key`, `offset`
//!   (milliseconds), `machineIdentifier`, `address`, `port`, `protocol`,
//!   `token` and `containerKey`; the headers `X-Plex-Client-Identifier` (who
//!   commands) and `X-Plex-Target-Client-Identifier` (which player; 404 when
//!   it is not that one). The token must be a temporary one of the server.
//! - <https://github.com/pushingkarmaorg/python-plexapi>, `client.py`,
//!   `playqueue.py` and `server.py`: the same command sent through the server,
//!   the play queue made before it, and the players whose answer is not valid
//!   XML.
//! - <https://forums.plex.tv/t/http-api-lists-htpc-client-twice/859139>: real
//!   entries of `/clients`, and one player listed twice.
//!
//! The page of one title in the web application, for a person's browser
//! (`title_page`): `server.py` of python-plexapi, `_buildWebURL`, writes
//! `{base}#!/server/{machineIdentifier}/details?key=/library/metadata/{id}`
//! (the key percent-encoded). `base` is the web application, which the server
//! itself serves at `/web/index.html`. Not tried against a real server.

mod players;

use crate::http::{base, capped_body, json, secret, status_error, text};
use async_trait::async_trait;
use futures::future::join_all;
use paapeos_core::media_catalog::{
    CatalogItem, CatalogLibrary, CatalogPage, MediaContent, MediaReader, MEDIA_CHUNK_MAX,
};
use paapeos_core::media_players::{Player, PlayerApp};
use paapeos_core::model::{Library, Playback};
use paapeos_core::ports::ProviderError;
use paapeos_core::ports::{MediaProvider, ProviderResult};
use reqwest::{Client, Method, RequestBuilder};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

/// A [`MediaProvider`] that reads the libraries and the current playback of
/// a Plex Media Server, authenticated by its `X-Plex-Token`.
pub struct Plex {
    series: titles::SeriesIds,
    client: Client,
    url: String,
    name: String,
    token_file: PathBuf,
    catalog_id: Option<String>,
    companion: players::Companion,
    /// The option `public_url`: the address people open the server at.
    public_url: Option<String>,
    /// The server's own identifier, read once for the pages of titles.
    identity: OnceLock<String>,
}

impl Plex {
    /// A server at `url`, shown as `name` ("Plex" when `None`). The token is
    /// read from `token_file` on every request.
    pub fn new(client: Client, url: &str, name: Option<&str>, token_file: PathBuf) -> Plex {
        Plex {
            series: titles::SeriesIds::default(),
            client,
            url: base(url),
            name: name.unwrap_or("Plex").to_string(),
            token_file,
            catalog_id: None,
            companion: players::Companion::new(url),
            public_url: None,
            identity: OnceLock::new(),
        }
    }

    /// Enable direct playback under a stable configured service id.
    #[must_use]
    pub fn with_catalog_id(mut self, id: &str) -> Self {
        self.catalog_id = Some(id.to_owned());
        self
    }

    /// Set where players reach the server (`player_url`, the server's own
    /// address when `None`) and the application to open on a kind of device
    /// (`player_apps`, as `tizen=<id>,android-tv=<id>`).
    ///
    /// # Errors
    ///
    /// A sentence that names the option that cannot be read.
    pub fn with_players(
        mut self,
        player_url: Option<&str>,
        player_apps: Option<&str>,
    ) -> Result<Self, String> {
        self.companion.configure(player_url, player_apps)?;
        Ok(self)
    }

    /// Set the address people open the server at, for the pages of titles
    /// (option `public_url`); without one there is no link.
    #[must_use]
    pub fn with_public_url(mut self, url: Option<&str>) -> Self {
        self.public_url = url.map(base);
        self
    }

    /// Reads the server's identifier, when a page of a title will need it and
    /// it is not known. A server that does not say only leaves the link out.
    async fn learn_identity(&self) {
        if self.public_url.is_none() || self.identity.get().is_some() {
            return;
        }
        let answer = self.get("/identity", &[]).await;
        if let Ok(id) = answer.and_then(|body| players::parse_identity(&body)) {
            if id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                let _ = self.identity.set(id);
            }
        }
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> ProviderResult<Value> {
        json(self.request(Method::GET, path, query).await?, "plex").await
    }

    /// A request to the server. The token goes in its header, never in the
    /// address.
    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
    ) -> ProviderResult<RequestBuilder> {
        let token = secret(&self.token_file, "Plex token").await?;
        Ok(self
            .client
            .request(method, format!("{}{path}", self.url))
            .query(query)
            .header("X-Plex-Token", token)
            .header("Accept", "application/json"))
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
                id: Some(key),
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

    async fn players(&self) -> ProviderResult<Vec<Player>> {
        self.list_players().await
    }

    async fn play_on(&self, player: &str, item: &str, resume: bool) -> ProviderResult<()> {
        self.start_on(player, item, resume).await
    }

    async fn plays(&self, player: &str, item: &str) -> ProviderResult<bool> {
        let sessions = self.get("/status/sessions", &[]).await?;
        players::parse_plays(&sessions, player, item)
    }

    fn player_apps(&self) -> Vec<PlayerApp> {
        self.companion.apps()
    }

    fn application(&self) -> Option<String> {
        Some("Plex".into())
    }

    fn title_page(&self, item: &str) -> Option<String> {
        let (url, server) = (self.public_url.as_deref()?, self.identity.get()?);
        numeric_id(item).then(|| {
            format!(
                "{url}/web/index.html#!/server/{server}/details?key=%2Flibrary%2Fmetadata%2F{item}"
            )
        })
    }

    fn catalog_id(&self) -> Option<&str> {
        self.catalog_id.as_deref()
    }

    async fn catalog_libraries(&self) -> ProviderResult<Vec<CatalogLibrary>> {
        Ok(parse_sections(&self.get("/library/sections", &[]).await?)?
            .into_iter()
            .filter(|(id, _, kind)| numeric_id(id) && matches!(kind.as_str(), "movie" | "show"))
            .map(|(id, title, kind)| CatalogLibrary { id, title, kind })
            .collect())
    }

    async fn catalog_items(
        &self,
        library: &str,
        offset: usize,
        limit: usize,
    ) -> ProviderResult<CatalogPage> {
        let section = self
            .catalog_libraries()
            .await?
            .into_iter()
            .find(|section| section.id == library)
            .ok_or_else(|| ProviderError::NotFound("plex: library unavailable".into()))?;
        let kind = if section.kind == "show" { "4" } else { "1" };
        let offset_text = offset.to_string();
        let limit_text = limit.to_string();
        let body = self
            .get(
                &format!("/library/sections/{library}/all"),
                &[
                    ("type", kind),
                    ("X-Plex-Container-Start", &offset_text),
                    ("X-Plex-Container-Size", &limit_text),
                ],
            )
            .await?;
        let metadata = list(&body, "Metadata")?;
        let items = metadata
            .iter()
            .filter_map(|item| {
                let id = text(item, "/ratingKey").filter(|id| numeric_id(id))?;
                let title = text(item, "/title")?;
                let title = text(item, "/grandparentTitle")
                    .map_or_else(|| title.clone(), |series| format!("{series} · {title}"));
                Some(CatalogItem {
                    id,
                    title,
                    year: item.get("year").and_then(Value::as_u64),
                    summary: text(item, "/summary").map(|s| s.chars().take(600).collect()),
                    minutes: item
                        .get("duration")
                        .and_then(Value::as_u64)
                        .map(|v| v.div_ceil(60_000)),
                })
            })
            .collect();
        let next = offset.saturating_add(metadata.len());
        let next_offset = (!metadata.is_empty()
            && parse_total(&body).map_or(metadata.len() == limit, |total| (next as u64) < total))
        .then_some(next);
        Ok(CatalogPage { items, next_offset })
    }

    async fn catalog_find(
        &self,
        title: &str,
        tmdb: Option<u64>,
        tvdb: Option<u64>,
    ) -> ProviderResult<Option<String>> {
        self.find(title, tmdb, tvdb).await
    }

    async fn open_media(&self, library: &str, item: &str) -> ProviderResult<MediaContent> {
        if !numeric_id(library) || !numeric_id(item) {
            return Err(ProviderError::NotFound("plex: media unavailable".into()));
        }
        if !self
            .catalog_libraries()
            .await?
            .iter()
            .any(|section| section.id == library)
        {
            return Err(ProviderError::NotFound("plex: media unavailable".into()));
        }
        let body = self.get(&format!("/library/metadata/{item}"), &[]).await?;
        let (path, size, content_type) = media_part(&body, library, item)?;
        Ok(MediaContent {
            size,
            content_type,
            reader: Arc::new(PlexMedia {
                client: self.client.clone(),
                url: format!("{}{path}", self.url),
                token_file: self.token_file.clone(),
                size,
            }),
        })
    }

    async fn catalog_shelf(
        &self,
        shelf: paapeos_core::media_catalog::ShelfKind,
        limit: usize,
    ) -> ProviderResult<Vec<paapeos_core::media_catalog::Title>> {
        self.shelf(shelf, limit).await
    }

    async fn catalog_titles(
        &self,
        library: &str,
        offset: usize,
        limit: usize,
    ) -> ProviderResult<paapeos_core::media_catalog::TitlePage> {
        self.titles(library, offset, limit).await
    }

    async fn catalog_title(
        &self,
        item: &str,
    ) -> ProviderResult<paapeos_core::media_catalog::TitleDetail> {
        let (detail, ()) = futures::join!(self.detail(item), self.learn_identity());
        detail
    }

    async fn catalog_picture(
        &self,
        item: &str,
        kind: paapeos_core::media_catalog::PictureKind,
        width: u32,
    ) -> ProviderResult<paapeos_core::media_catalog::Picture> {
        self.picture(item, kind, width).await
    }

    async fn catalog_search(
        &self,
        query: &str,
        limit: usize,
    ) -> ProviderResult<Vec<paapeos_core::media_catalog::Title>> {
        self.search(query, limit).await
    }
}

mod find;

fn numeric_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|byte| byte.is_ascii_digit())
}

fn media_part(body: &Value, library: &str, item: &str) -> ProviderResult<(String, u64, String)> {
    let unavailable = || ProviderError::NotFound("plex: media unavailable".into());
    let metadata = list(body, "Metadata")?
        .iter()
        .find(|entry| text(entry, "/ratingKey").as_deref() == Some(item))
        .ok_or_else(unavailable)?;
    if !matches!(
        text(metadata, "/type").as_deref(),
        Some("movie" | "episode")
    ) {
        return Err(unavailable());
    }
    let section_id = metadata
        .get("librarySectionID")
        .or_else(|| body.pointer("/MediaContainer/librarySectionID"));
    let belongs = section_id.is_some_and(|id| {
        id.as_str() == Some(library) || id.as_u64().is_some_and(|id| id.to_string() == library)
    });
    if !belongs {
        return Err(unavailable());
    }
    let media = metadata
        .get("Media")
        .and_then(Value::as_array)
        .and_then(|media| media.first())
        .ok_or_else(unavailable)?;
    let part = media
        .get("Part")
        .and_then(Value::as_array)
        .filter(|parts| parts.len() == 1)
        .and_then(|parts| parts.first())
        .ok_or_else(unavailable)?;
    let path = text(part, "/key")
        .filter(|path| {
            path.starts_with("/library/parts/")
                && !path.contains(['?', '#', '%', '\\'])
                && !path
                    .split('/')
                    .any(|segment| segment == ".." || segment == ".")
        })
        .ok_or_else(unavailable)?;
    let size = part
        .get("size")
        .and_then(Value::as_u64)
        .filter(|size| *size > 0)
        .ok_or_else(unavailable)?;
    let content_type = match text(media, "/container").as_deref() {
        Some("mkv") => "video/x-matroska",
        Some("mp4" | "m4v") => "video/mp4",
        Some("mpegts" | "ts") => "video/mp2t",
        _ => {
            return Err(ProviderError::Unsupported(
                "plex: media container is not supported for direct play".into(),
            ))
        }
    };
    Ok((path, size, content_type.to_owned()))
}

struct PlexMedia {
    client: Client,
    url: String,
    token_file: PathBuf,
    size: u64,
}

#[async_trait]
impl MediaReader for PlexMedia {
    async fn read(&self, offset: u64, length: usize) -> ProviderResult<Vec<u8>> {
        if length == 0 || length > MEDIA_CHUNK_MAX || offset >= self.size {
            return Err(ProviderError::Invalid("plex: invalid media range".into()));
        }
        let end = offset.saturating_add(length as u64 - 1).min(self.size - 1);
        let length = usize::try_from(end - offset + 1)
            .map_err(|_| ProviderError::Invalid("plex: invalid media range".into()))?;
        let token = secret(&self.token_file, "Plex token").await?;
        let response = self
            .client
            .get(&self.url)
            .header("X-Plex-Token", token)
            .header(reqwest::header::RANGE, format!("bytes={offset}-{end}"))
            .header(reqwest::header::ACCEPT_ENCODING, "identity")
            .send()
            .await
            .map_err(|_| ProviderError::Unreachable("plex: media request failed".into()))?;
        let expected = format!("bytes {offset}-{end}/{}", self.size);
        if response.status() != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(status_error("plex", response.status().as_u16()));
        }
        if response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|header| header.to_str().ok())
            != Some(expected.as_str())
        {
            return Err(ProviderError::Invalid("plex: media range changed".into()));
        }
        let bytes = capped_body(response, "plex", length).await?;
        if bytes.len() != length {
            return Err(ProviderError::Invalid("plex: truncated media range".into()));
        }
        Ok(bytes)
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

mod search;
mod titles;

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

    #[test]
    fn direct_play_resolves_only_the_selected_library_item_and_safe_part() {
        let mut body = json!({"MediaContainer": {"Metadata": [{
            "ratingKey": "12", "type": "movie", "librarySectionID": 3,
            "Media": [{"container": "mkv", "Part": [{"key": "/library/parts/9/10/file.mkv", "size": 123}]}]
        }]}});
        assert_eq!(
            media_part(&body, "3", "12").unwrap(),
            (
                "/library/parts/9/10/file.mkv".into(),
                123,
                "video/x-matroska".into()
            )
        );
        assert!(media_part(&body, "2", "12").is_err());
        assert!(media_part(&body, "3", "14").is_err());
        body["MediaContainer"]["Metadata"][0]["Media"][0]["Part"][0]["key"] =
            json!("/library/parts/../secrets");
        assert!(media_part(&body, "3", "12").is_err());
    }

    #[tokio::test]
    async fn direct_play_reads_only_the_resolved_range_with_the_upstream_token() {
        use axum::http::{HeaderMap, StatusCode};
        use axum::response::IntoResponse;
        use axum::routing::get;
        const TOKEN: &str = "fixture-plex-token";
        let app = axum::Router::new()
            .route("/library/sections", get(|| async { axum::Json(json!({"MediaContainer":{"Directory":[{"key":"1","title":"Films","type":"movie"}]}})) }))
            .route("/library/sections/1/all", get(|| async { axum::Json(json!({"MediaContainer":{"Metadata":[{"ratingKey":"2","title":"Film"}],"totalSize":1}})) }))
            .route("/library/metadata/2", get(|| async { axum::Json(json!({"MediaContainer":{"Metadata":[{"ratingKey":"2","librarySectionID":1,"type":"movie","Media":[{"container":"mkv","Part":[{"key":"/library/parts/3/file.mkv","size":10}]}]}]}})) }))
            .route("/library/parts/3/file.mkv", get(|headers: HeaderMap| async move {
                assert_eq!(headers["x-plex-token"], TOKEN);
                assert_eq!(headers["range"], "bytes=3-5");
                (StatusCode::PARTIAL_CONTENT, [("content-range", "bytes 3-5/10")], "def").into_response()
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let token_file =
            std::env::temp_dir().join(format!("paapeos-plex-catalog-{}", std::process::id()));
        std::fs::write(&token_file, TOKEN).unwrap();
        let plex = Plex::new(
            Client::new(),
            &format!("http://{address}"),
            None,
            token_file.clone(),
        )
        .with_catalog_id("media");
        let libraries = plex.catalog_libraries().await.unwrap();
        assert_eq!(libraries[0].title, "Films");
        // The two ways to list them name each by the same id.
        let listed = plex.libraries().await.unwrap();
        assert_eq!(listed[0].id.as_ref(), Some(&libraries[0].id));
        assert_eq!(plex.application().as_deref(), Some("Plex"));
        let page = plex.catalog_items("1", 0, 30).await.unwrap();
        assert_eq!(page.items[0].title, "Film");
        assert_eq!(page.next_offset, None);
        let media = plex.open_media("1", "2").await.unwrap();
        assert_eq!(media.content_type, "video/x-matroska");
        assert_eq!(media.reader.read(3, 3).await.unwrap(), b"def");
        task.abort();
        std::fs::remove_file(token_file).unwrap();
    }
}
