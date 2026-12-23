//! The pictures of titles, from a stand-in for the server and its image
//! proxy that writes down every path asked of it.

use super::*;
use crate::http::{client, HttpSettings};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::sync::{Arc, Mutex as SyncMutex};

/// How the image proxy of the stand-in is.
#[derive(Clone, Copy, PartialEq)]
enum Proxy {
    /// `/imageproxy/t/p/...`, which names a JPEG after its extension.
    Plain,
    /// `/imageproxy/tmdb/t/p/...`, which refuses the other name.
    NamesSite,
    /// No such route, and the application's page in its place.
    Page,
    /// Turned off in the settings.
    Off,
    /// It could not reach the site.
    Fails,
    /// It sends whoever asks to another host.
    Elsewhere,
}

struct StandIn {
    seerr: Seerr,
    asked: Arc<SyncMutex<Vec<String>>>,
    server: tokio::task::JoinHandle<()>,
    key_file: PathBuf,
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.server.abort();
        let _ = std::fs::remove_file(&self.key_file);
    }
}

impl StandIn {
    /// The pictures asked of the proxy since the last look.
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }

    async fn poster(&self, id: u64, width: u32) -> ProviderResult<Picture> {
        self.seerr
            .wanted_picture(Kind::Movie, id, PictureKind::Poster, width)
            .await
    }
}

fn reply(proxy: Proxy, path: &str, headers: &HeaderMap) -> Response {
    let picture = |kind: &'static str| ([(header::CONTENT_TYPE, kind)], "bytes").into_response();
    if let Some(id) = path.strip_prefix("/api/v1/movie/") {
        assert_eq!(headers["X-Api-Key"], "fixture-key");
        let poster = match id {
            "603" => json!("/aFilmsPoster.jpg"),
            "1" => json!("https://elsewhere.example.org/poster.jpg"),
            "2" => json!("//elsewhere.example.org/poster.jpg"),
            "3" => json!("/../../api/v1/settings/main"),
            "4" => json!("/poster.jpg?size=1"),
            _ => Value::Null,
        };
        let body = json!({"id": 1, "title": "A Film", "posterPath": poster,
                          "backdropPath": "/aFilmsBackdrop.jpg"});
        return axum::Json(body).into_response();
    }
    if path == "/api/v1/search" {
        let film = json!({"id": 603, "mediaType": "movie", "title": "A Film",
                          "posterPath": "/aFilmsPoster.jpg"});
        return axum::Json(json!({ "results": [film] })).into_response();
    }
    assert!(!headers.contains_key("X-Api-Key"), "the proxy takes no key");
    let names_site = path.starts_with("/imageproxy/tmdb/t/p/");
    let known = names_site || path.starts_with("/imageproxy/t/p/");
    match proxy {
        _ if !known => StatusCode::NOT_FOUND.into_response(),
        Proxy::Plain if !names_site => picture("image/jpg"),
        Proxy::NamesSite if names_site => picture("image/jpeg"),
        Proxy::Plain | Proxy::Fails => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Proxy::NamesSite => StatusCode::BAD_REQUEST.into_response(),
        Proxy::Page => picture("text/html; charset=utf-8"),
        Proxy::Off => StatusCode::NOT_FOUND.into_response(),
        Proxy::Elsewhere => (
            StatusCode::FOUND,
            [(header::LOCATION, "http://192.0.2.7/poster.jpg")],
        )
            .into_response(),
    }
}

async fn stand_in(proxy: Proxy) -> StandIn {
    let asked = Arc::new(SyncMutex::new(Vec::new()));
    let told = asked.clone();
    let app = axum::Router::new().fallback(move |uri: Uri, headers: HeaderMap| {
        let path = uri.path().to_owned();
        told.lock().unwrap().push(path.clone());
        async move { reply(proxy, &path, &headers) }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let key_file = std::env::temp_dir().join(format!(
        "paapeos-seerr-pictures-{}-{}",
        std::process::id(),
        address.port()
    ));
    std::fs::write(&key_file, "fixture-key").unwrap();
    let http = client(&HttpSettings::default(), None).unwrap();
    let seerr = Seerr::new(http, &format!("http://{address}/"), None, key_file.clone());
    StandIn {
        seerr,
        asked,
        server,
        key_file,
    }
}

#[tokio::test]
async fn a_poster_comes_from_the_manager_s_own_proxy_under_either_name() {
    let old = stand_in(Proxy::Plain).await;
    let picture = old.poster(603, 320).await.unwrap();
    assert_eq!(picture.content_type, "image/jpeg");
    assert_eq!(picture.bytes, b"bytes");
    old.poster(603, 160).await.unwrap();
    let wide = old
        .seerr
        .wanted_picture(Kind::Movie, 603, PictureKind::Backdrop, 480)
        .await;
    assert!(wide.is_ok());
    // The title was asked for once.
    assert_eq!(
        old.asked(),
        [
            "/api/v1/movie/603",
            "/imageproxy/t/p/w342/aFilmsPoster.jpg",
            "/imageproxy/t/p/w185/aFilmsPoster.jpg",
            "/imageproxy/t/p/w780/aFilmsBackdrop.jpg",
        ]
    );

    let new = stand_in(Proxy::NamesSite).await;
    new.poster(603, 480).await.unwrap();
    new.poster(603, 1920).await.unwrap();
    // The name that answered is the first one tried from then on.
    assert_eq!(
        new.asked(),
        [
            "/api/v1/movie/603",
            "/imageproxy/t/p/w500/aFilmsPoster.jpg",
            "/imageproxy/tmdb/t/p/w500/aFilmsPoster.jpg",
            "/imageproxy/tmdb/t/p/w780/aFilmsPoster.jpg",
        ]
    );
}

#[tokio::test]
async fn the_poster_of_a_title_that_was_found_needs_no_more_of_it() {
    let server = stand_in(Proxy::Plain).await;
    server.seerr.search_titles("film").await.unwrap();
    server.poster(603, 320).await.unwrap();
    assert_eq!(
        server.asked(),
        ["/api/v1/search", "/imageproxy/t/p/w342/aFilmsPoster.jpg"]
    );
}

#[tokio::test]
async fn a_manager_without_the_proxy_says_so_and_one_that_fails_is_asked_again() {
    for proxy in [Proxy::Page, Proxy::Off, Proxy::Elsewhere] {
        let refused = stand_in(proxy).await.poster(603, 320).await;
        assert!(
            matches!(refused, Err(ProviderError::Unsupported(_))),
            "{refused:?}"
        );
    }
    let failed = stand_in(Proxy::Fails).await.poster(603, 320).await;
    assert!(failed.is_err_and(|error| error.is_transient()));
}

#[tokio::test]
async fn only_a_file_the_manager_names_is_asked_for() {
    let server = stand_in(Proxy::Plain).await;
    for id in [1, 2, 3, 4, 5] {
        let refused = server.poster(id, 320).await;
        assert!(
            matches!(refused, Err(ProviderError::NotFound(_))),
            "{id}: {refused:?}"
        );
    }
    let still = server
        .seerr
        .wanted_picture(Kind::Movie, 603, PictureKind::Still, 320);
    assert!(still.await.is_err());
    assert!(server.poster(603, 321).await.is_err());
    assert!(
        server
            .asked()
            .iter()
            .all(|path| path.starts_with("/api/v1/movie/")),
        "nothing was asked of the proxy"
    );
}
