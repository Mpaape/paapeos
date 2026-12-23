//! Libraries and current playback of a Jellyfin server, its catalogue as one
//! person sees it, and the applications that can be told to play from it.
//!
//! Every path and field was read in the project's own descriptions of its
//! API, for 10.9.11 and 12.4, and in the source of the same versions. The
//! oldest version with all of them is 10.9: before it these paths held the
//! user (`/Users/{userId}/Items/{itemId}`), and those were taken out.
//!
//! - <https://repo.jellyfin.org/files/openapi/stable/jellyfin-openapi-10.9.11.json>
//!   and `jellyfin-openapi-12.4.json` beside it:
//!   - players: `GET /Sessions` (`Id`, `DeviceName`, `Client`,
//!     `SupportsRemoteControl`, `PlayableMediaTypes`), and what each plays
//!     (`NowPlayingItem`: `Id`, `SeasonId`, `SeriesId`);
//!   - playing on one: `POST /Sessions/{sessionId}/Playing` (`playCommand`,
//!     `itemIds`, `startPositionTicks`);
//!   - people: `GET /Users` (`isDisabled`);
//!   - by name: `GET /Items` (`searchTerm`), see `search.rs`;
//!   - the catalogue, each with `userId`: `GET /UserViews`, `GET /Items`,
//!     `GET /Items/{itemId}`, `GET /Items/{itemId}/Ancestors`,
//!     `GET /Items/Latest`, `GET /UserItems/Resume`, `GET /Shows/NextUp`
//!     (`seriesId`, `enableResumable`; `disableFirstEpisode` is in 10.9 to
//!     10.11 and ignored after), `GET /Shows/{seriesId}/Seasons` and
//!     `GET /Shows/{seriesId}/Episodes` (`seasonId`, `isMissing`);
//!   - pictures: `GET /Items/{itemId}/Images/{imageType}` (`maxWidth`,
//!     `quality`, `format`).
//! - <https://github.com/jellyfin/jellyfin/blob/v10.9.11/Emby.Server.Implementations/Session/SessionManager.cs>
//!   and `WebSocketController.cs` in the same place: what a command does. A
//!   session the server does not know is a 404, a person who may not play the
//!   title a 400, and one whose application has closed its connection a 204,
//!   as if it had played.
//! - <https://github.com/jellyfin/jellyfin/blob/v10.9.11/Jellyfin.Api/Helpers/RequestHelpers.cs>:
//!   an API key is no person, and may ask in the name of any.
//!
//! The page of one title in the web application, for a person's browser
//! (`title_page`): `getRouteUrl` of jellyfin-web 10.9.11,
//! `src/components/router/appRouter.js`, writes
//! `#/details?id={item}&serverId={ServerId}`, and the server serves that
//! application at `/web/index.html`. Every item carries its `ServerId`. Not
//! tried in a browser against a real server.

mod players;
mod search;
#[cfg(test)]
mod stand_in;
mod titles;

use crate::http::{base, expect, json, secret, text};
use crate::player_apps::player_apps;
use async_trait::async_trait;
use futures::future::join_all;
use paapeos_core::media_catalog::{
    CatalogLibrary, CatalogPage, Picture, PictureKind, ShelfKind, Title, TitleDetail, TitlePage,
};
use paapeos_core::media_players::{Player, PlayerApp};
use paapeos_core::model::{Library, Playback};
use paapeos_core::ports::{MediaProvider, ProviderError, ProviderResult};
use reqwest::{Client, Method, RequestBuilder};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;
use tokio::sync::Mutex;

/// A [`MediaProvider`] that reads the libraries and the current playback of
/// a Jellyfin server, authenticated by an API key.
pub struct Jellyfin {
    client: Client,
    url: String,
    name: String,
    token_file: PathBuf,
    catalog_id: Option<String>,
    apps: Vec<PlayerApp>,
    /// The option `user`: a name or an id.
    user: Option<String>,
    /// The id of that user, and when the server said it.
    known_user: Mutex<Option<(String, Instant)>>,
    /// The option `public_url`: the address people open the server at.
    public_url: Option<String>,
    /// The server's own identifier, as the first title read said it.
    server_id: OnceLock<String>,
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
            catalog_id: None,
            apps: Vec::new(),
            user: None,
            known_user: Mutex::new(None),
            public_url: None,
            server_id: OnceLock::new(),
        }
    }

    /// Offer the catalogue under a stable configured service id, as `user`
    /// (a name or an id) sees it: the server's only user when `None`.
    #[must_use]
    pub fn with_catalog(mut self, id: &str, user: Option<&str>) -> Self {
        self.catalog_id = Some(id.to_owned());
        self.user = user.map(str::to_owned);
        self
    }

    /// Say which application to open on each kind of device: the project's
    /// own, or those of `option` (`tizen=<id>,android-tv=<id>`).
    ///
    /// # Errors
    ///
    /// A sentence that says how the option is written.
    pub fn with_player_apps(mut self, option: Option<&str>) -> Result<Self, String> {
        self.apps = player_apps(&players::APPS, option)?;
        Ok(self)
    }

    /// Set the address people open the server at, for the pages of titles
    /// (option `public_url`); without one there is no link.
    #[must_use]
    pub fn with_public_url(mut self, url: Option<&str>) -> Self {
        self.public_url = url.map(base);
        self
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> ProviderResult<Value> {
        json(self.request(Method::GET, path, query).await?, "jellyfin").await
    }

    /// A request to the server. The key goes in its header, never in the
    /// address.
    async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
    ) -> ProviderResult<RequestBuilder> {
        let key = secret(&self.token_file, "Jellyfin API key").await?;
        // The only scheme Jellyfin still accepts by default: `X-Emby-Token`
        // and `api_key` are off since 12.0.
        Ok(self
            .client
            .request(method, format!("{}{path}", self.url))
            .query(query)
            .header(
                reqwest::header::AUTHORIZATION,
                format!("MediaBrowser Token=\"{key}\""),
            ))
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
            Library {
                id: Some(id),
                title,
                kind,
                items,
            }
        });
        Ok(join_all(libraries).await)
    }

    async fn playing(&self) -> ProviderResult<Vec<Playback>> {
        parse_sessions(&self.get("/Sessions", &[]).await?)
    }

    async fn players(&self) -> ProviderResult<Vec<Player>> {
        self.list_players().await
    }

    async fn play_on(&self, player: &str, item: &str, resume: bool) -> ProviderResult<()> {
        self.start_on(player, item, resume).await
    }

    async fn plays(&self, player: &str, item: &str) -> ProviderResult<bool> {
        players::parse_plays(&self.get("/Sessions", &[]).await?, player, item)
    }

    fn player_apps(&self) -> Vec<PlayerApp> {
        self.apps.clone()
    }

    fn application(&self) -> Option<String> {
        Some("Jellyfin".into())
    }

    fn title_page(&self, item: &str) -> Option<String> {
        let (url, server) = (self.public_url.as_deref()?, self.server_id.get()?);
        is_id(item).then(|| format!("{url}/web/index.html#/details?id={item}&serverId={server}"))
    }

    fn catalog_id(&self) -> Option<&str> {
        self.catalog_id.as_deref()
    }

    // As `open_media` below refuses.
    fn plays_here(&self) -> bool {
        false
    }

    async fn catalog_libraries(&self) -> ProviderResult<Vec<CatalogLibrary>> {
        self.browsable().await
    }

    async fn catalog_items(
        &self,
        library: &str,
        offset: usize,
        limit: usize,
    ) -> ProviderResult<CatalogPage> {
        self.playable(library, offset, limit).await
    }

    async fn open_media(
        &self,
        _library: &str,
        _item: &str,
    ) -> ProviderResult<paapeos_core::media_catalog::MediaContent> {
        Err(ProviderError::Unsupported(
            "jellyfin: paapeOS does not play this server's files itself; watch in Jellyfin's application".into(),
        ))
    }

    async fn catalog_shelf(&self, shelf: ShelfKind, limit: usize) -> ProviderResult<Vec<Title>> {
        self.shelf(shelf, limit).await
    }

    async fn catalog_titles(
        &self,
        library: &str,
        offset: usize,
        limit: usize,
    ) -> ProviderResult<TitlePage> {
        self.titles(library, offset, limit).await
    }

    async fn catalog_title(&self, item: &str) -> ProviderResult<TitleDetail> {
        self.detail(item).await
    }

    async fn catalog_picture(
        &self,
        item: &str,
        kind: PictureKind,
        width: u32,
    ) -> ProviderResult<Picture> {
        self.picture(item, kind, width).await
    }

    async fn catalog_search(&self, query: &str, limit: usize) -> ProviderResult<Vec<Title>> {
        self.search(query, limit).await
    }

    async fn catalog_find(
        &self,
        title: &str,
        tmdb: Option<u64>,
        tvdb: Option<u64>,
    ) -> ProviderResult<Option<String>> {
        self.find(title, tmdb, tvdb).await
    }
}

/// Whether `id` is one of the server's: 32 hexadecimal digits. Nothing else
/// enters a path.
fn is_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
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
        assert!(libraries.iter().all(|library| library.id.is_some()));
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
