//! The five routes of the richer catalogue: their answers, statuses and
//! headers; and the pages and places of films and series over it (ADR 64).

use crate::auth::{self, Auth};
use crate::{router, AppState, Config, I18n, ServerSettings, Service};
use axum::body::Body;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use paapeos_app::Providers;
use paapeos_core::media_catalog::{
    CatalogLibrary, Picture, PictureKind, ShelfKind, Title, TitleDetail, TitleIds, TitleKind,
    TitlePage,
};
use paapeos_core::media_requests::{Availability, Kind, Match, Progress, Tracked};
use paapeos_core::ports::{MediaProvider, ProviderError, ProviderResult, RequestProvider, Sourced};
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";

struct Titles;

fn film() -> Title {
    Title {
        id: "5".into(),
        kind: TitleKind::Film,
        title: "Kilometre Ninety-Four".into(),
        library: Some("1".into()),
        year: Some(2021),
        summary: None,
        minutes: Some(90),
        series: None,
        series_id: None,
        season: None,
        episode: None,
        children: None,
        unwatched: None,
        watched: Some(false),
        position_secs: Some(2520),
        added: None,
        ids: TitleIds {
            tmdb: Some(94),
            ..TitleIds::default()
        },
        pictures: vec![PictureKind::Poster],
    }
}

#[paapeos_core::async_trait]
impl MediaProvider for Titles {
    fn name(&self) -> String {
        "Films".into()
    }
    async fn libraries(&self) -> ProviderResult<Vec<paapeos_core::model::Library>> {
        Ok(Vec::new())
    }
    async fn playing(&self) -> ProviderResult<Vec<paapeos_core::model::Playback>> {
        Ok(Vec::new())
    }
    fn catalog_id(&self) -> Option<&str> {
        Some("films")
    }
    async fn catalog_libraries(&self) -> ProviderResult<Vec<CatalogLibrary>> {
        Ok(vec![CatalogLibrary {
            id: "1".into(),
            title: "Films".into(),
            kind: "movie".into(),
        }])
    }
    async fn catalog_shelf(&self, shelf: ShelfKind, _: usize) -> ProviderResult<Vec<Title>> {
        match shelf {
            ShelfKind::Continue => Ok(vec![film()]),
            ShelfKind::Recent => Ok(Vec::new()),
        }
    }
    async fn catalog_titles(&self, library: &str, _: usize, _: usize) -> ProviderResult<TitlePage> {
        if library != "1" {
            return Err(ProviderError::NotFound("no such library".into()));
        }
        Ok(TitlePage {
            items: vec![film()],
            next_offset: Some(30),
        })
    }
    async fn catalog_title(&self, item: &str) -> ProviderResult<TitleDetail> {
        match item {
            "5" => Ok(TitleDetail {
                title: film(),
                next: None,
                children: Vec::new(),
            }),
            "7" => Err(ProviderError::Unreachable("the server is off".into())),
            _ => Err(ProviderError::NotFound("no such title".into())),
        }
    }
    async fn catalog_picture(&self, item: &str, _: PictureKind, _: u32) -> ProviderResult<Picture> {
        match item {
            "5" => Ok(Picture {
                content_type: "image/jpeg".into(),
                bytes: b"jpg".to_vec(),
            }),
            "7" => Ok(Picture {
                content_type: "text/html".into(),
                bytes: b"<p>".to_vec(),
            }),
            _ => Err(ProviderError::NotFound("no such picture".into())),
        }
    }
}

/// A request manager whose search finds a film and which has a request for
/// another; of the film with the number 7 it serves no picture.
struct Asks;

#[paapeos_core::async_trait]
impl RequestProvider for Asks {
    fn name(&self) -> String {
        "Requests".into()
    }
    fn request_id(&self) -> Option<&str> {
        Some("asks")
    }
    async fn requests(&self) -> ProviderResult<paapeos_core::model::Requests> {
        unreachable!()
    }
    async fn search_titles(&self, _: &str) -> ProviderResult<Vec<Match>> {
        Ok([6, 7]
            .map(|id| Match {
                id,
                kind: Kind::Movie,
                title: "A Film to Ask For".into(),
                year: String::new(),
                summary: String::new(),
                state: Availability::Missing,
                tmdb: Some(id),
                tvdb: None,
                open: None,
                poster: true,
                picture: None,
            })
            .into())
    }
    async fn tracked(&self) -> ProviderResult<Vec<Tracked>> {
        Ok(vec![Tracked {
            id: "1".into(),
            kind: Kind::Tv,
            title: "A Series on Its Way".into(),
            year: String::new(),
            tmdb: Some(1399),
            tvdb: None,
            state: Progress::Approved,
            asked_by: None,
            asked_at: None,
            poster: true,
            seasons: Vec::new(),
            date: None,
        }])
    }
    async fn wanted_picture(
        &self,
        _: Kind,
        id: u64,
        _: PictureKind,
        _: u32,
    ) -> ProviderResult<Picture> {
        if id == 7 {
            return Err(ProviderError::Unsupported("no image proxy".into()));
        }
        Ok(Picture {
            content_type: "image/jpeg".into(),
            bytes: b"jpg".to_vec(),
        })
    }
}

fn server() -> Router {
    let settings: auth::AuthSettings = toml::from_str(&format!(
        "mode = \"token\"\n[[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n",
        auth::hash_token(VIEWER)
    ))
    .unwrap();
    let providers = Providers {
        media: vec![Sourced::new("films", Arc::new(Titles))],
        requests: vec![Sourced::new("asks", Arc::new(Asks))],
        ..Providers::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_secs(5))
        .with_audit(Arc::new(MemoryStore::default()));
    router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&settings).unwrap(),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    })
}

async fn get(server: &Router, path: &str, token: bool) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut request = Request::builder().uri(path);
    if token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {VIEWER}"));
    }
    let response = server
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, headers, body.to_vec())
}

async fn answer(server: &Router, path: &str) -> (StatusCode, Value) {
    let (status, _, body) = get(server, path, true).await;
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

const ROUTES: [&str; 6] = [
    "/api/v1/media/home",
    "/api/v1/media/catalog/films/titles/1",
    "/api/v1/media/catalog/films/title/5",
    "/api/v1/media/catalog/films/picture/5?kind=poster&width=320",
    "/api/v1/media/catalog/films/pictures?kind=poster&width=320&items=5",
    "/api/v1/media/requests/asks/picture/tv-1399?kind=poster&width=320",
];

#[tokio::test]
async fn nobody_reads_the_catalogue() {
    let server = server();
    for path in ROUTES {
        let (status, _, _) = get(&server, path, false).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
    }
}

#[tokio::test]
async fn the_home_the_titles_and_a_title_answer_in_their_shapes() {
    let server = server();
    let title = json!({
        "id": "5", "kind": "film", "title": "Kilometre Ninety-Four", "library": "1",
        "year": 2021, "minutes": 90, "watched": false, "position_secs": 2520,
        "ids": {"tmdb": 94}, "pictures": ["poster"]
    });
    let (status, home) = answer(&server, ROUTES[0]).await;
    assert_eq!(status, StatusCode::OK, "{home}");
    assert_eq!(
        home,
        json!({
            "hero": {"source": "films", "title": title},
            "shelves": [
                {"id": "continue", "kind": "continue", "source": "films", "title": null,
                 "library": null, "items": [title], "more": false},
                {"id": "films/1", "kind": "library", "source": "films", "title": "Films",
                 "library": "1", "library_kind": "movie", "items": [title], "more": true}
            ],
            "sources": [{"id": "films", "name": "Films", "error": null}]
        })
    );
    let (status, page) = answer(&server, "/api/v1/media/catalog/films/titles/1?offset=0").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page, json!({"items": [title], "next_offset": 30}));
    let (status, detail) = answer(&server, ROUTES[2]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail, json!({"title": title, "children": []}));
}

#[tokio::test]
async fn a_title_the_house_lacks_has_its_picture_once_it_was_shown() {
    let server = server();
    let (status, headers, body) = get(&server, ROUTES[5], true).await;
    assert_eq!((status, body.as_slice()), (StatusCode::OK, &b"jpg"[..]));
    assert_eq!(headers[header::CONTENT_TYPE], "image/jpeg");
    assert_eq!(headers[header::CACHE_CONTROL], "private, max-age=86400");

    let picture = "/api/v1/media/requests/asks/picture/movie-6?kind=poster&width=320";
    let group = "/api/v1/media/catalog/asks/pictures?kind=poster&width=320&items=movie-6,movie-7,movie-8,tv-1399";
    let (status, _) = answer(&server, picture).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "nobody was shown it");
    let (_, before) = answer(&server, group).await;
    assert_eq!(before["missing"], json!(["movie-6", "movie-7", "movie-8"]));

    let (_, found) = answer(&server, "/api/v1/media/search?q=film").await;
    assert_eq!(found["ask"]["sources"][0]["items"][0]["picture"], picture);
    let (status, _, body) = get(&server, picture, true).await;
    assert_eq!((status, body.as_slice()), (StatusCode::OK, &b"jpg"[..]));
    let (_, after) = answer(&server, group).await;
    assert_eq!(
        after,
        json!({"pictures": [{"item": "movie-6", "type": "image/jpeg", "data": "anBn"},
                            {"item": "tv-1399", "type": "image/jpeg", "data": "anBn"}],
               "missing": ["movie-7", "movie-8"]})
    );
    for (path, expected) in [
        (
            "movie-7?kind=poster&width=320",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        ("movie-8?kind=poster&width=320", StatusCode::NOT_FOUND),
        ("6?kind=poster&width=320", StatusCode::NOT_FOUND),
        (
            "movie-6?kind=banner&width=320",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "movie-6?kind=poster&width=321",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let path = format!("/api/v1/media/requests/asks/picture/{path}");
        assert_eq!(answer(&server, &path).await.0, expected, "{path}");
    }
}

#[tokio::test]
async fn a_picture_is_bytes_kept_for_its_reader_and_a_group_is_text() {
    let server = server();
    let (status, headers, body) = get(&server, ROUTES[3], true).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"jpg");
    assert_eq!(headers[header::CONTENT_TYPE], "image/jpeg");
    assert_eq!(headers[header::CACHE_CONTROL], "private, max-age=86400");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(headers["cross-origin-resource-policy"], "same-origin");
    let (status, group) = answer(
        &server,
        "/api/v1/media/catalog/films/pictures?kind=poster&width=320&items=5,9",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        group,
        json!({"pictures": [{"item": "5", "type": "image/jpeg", "data": "anBn"}],
               "missing": ["9"]})
    );
}

#[tokio::test]
async fn refusals_have_their_statuses() {
    let server = server();
    let many: Vec<String> = (1..=25).map(|item| item.to_string()).collect();
    let many = many.join(",");
    let many = format!("pictures?kind=poster&width=320&items={many}");
    for (path, expected) in [
        ("title/404", StatusCode::NOT_FOUND),
        ("title/7", StatusCode::BAD_GATEWAY),
        ("titles/9", StatusCode::NOT_FOUND),
        ("picture/9?kind=poster&width=320", StatusCode::NOT_FOUND),
        ("picture/7?kind=poster&width=320", StatusCode::BAD_GATEWAY),
        (
            "picture/5?kind=poster&width=321",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "picture/5?kind=banner&width=320",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "pictures?kind=banner&width=320&items=5",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "pictures?kind=poster&width=9&items=5",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (many.as_str(), StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let (status, body) = answer(&server, &format!("/api/v1/media/catalog/films/{path}")).await;
        assert_eq!(status, expected, "{path}");
        assert!(body["error"].is_string(), "{path}: {body}");
    }
    let (status, _) = answer(&server, "/api/v1/media/catalog/other/title/5").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_pages_of_films_answer_with_the_status_of_what_was_asked() {
    let server = server();
    for (path, expected, reads) in [
        ("/media/titles", StatusCode::OK, "in Films"),
        (
            "/media/titles/films/1",
            StatusCode::OK,
            "/media/titles/films/1?offset=30",
        ),
        (
            "/media/titles/films/1?offset=30",
            StatusCode::OK,
            "Kilometre Ninety-Four",
        ),
        (
            "/media/title/films/5",
            StatusCode::OK,
            "Stopped at 42:00, 48 min left",
        ),
        (
            "/media/title/films/404",
            StatusCode::NOT_FOUND,
            "This is not here.",
        ),
        (
            "/media/title/other/5",
            StatusCode::NOT_FOUND,
            "This is not here.",
        ),
        (
            "/media/title/films/a.b",
            StatusCode::NOT_FOUND,
            "This is not here.",
        ),
        (
            "/media/titles/films/9",
            StatusCode::NOT_FOUND,
            "This is not here.",
        ),
        (
            "/media/title/films/7",
            StatusCode::BAD_GATEWAY,
            "Films did not answer.",
        ),
    ] {
        let (status, _, body) = get(&server, path, true).await;
        let body = String::from_utf8(body).unwrap();
        assert_eq!(status, expected, "{path}: {body}");
        assert!(body.contains(reads), "{path}, {reads}: {body}");
        assert!(!body.contains("the server is off"), "{path}: {body}");
        assert!(!body.contains("style="), "{path}: {body}");
    }
    let (status, _, _) = get(&server, "/media/titles", false).await;
    assert_ne!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_place_of_films_opens_from_what_a_screen_carries() {
    let server = server();
    for (place, expected) in [
        (json!({"kind": "media_home"}), StatusCode::OK),
        (
            json!({"kind": "media_library", "source": "films", "library": "1"}),
            StatusCode::OK,
        ),
        (
            json!({"kind": "media_title", "source": "films", "item": "5"}),
            StatusCode::OK,
        ),
        (
            json!({"kind": "media_title", "source": "films", "item": "../5"}),
            StatusCode::NOT_FOUND,
        ),
    ] {
        let request = Request::builder()
            .method("POST")
            .uri("/api/v1/ui/open")
            .header(header::AUTHORIZATION, format!("Bearer {VIEWER}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(place.to_string()))
            .unwrap();
        let response = server.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), expected, "{place}");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let screen: Value = serde_json::from_slice(&body).unwrap();
        assert!(screen["blocks"].is_array(), "{place}: {screen}");
    }
}
