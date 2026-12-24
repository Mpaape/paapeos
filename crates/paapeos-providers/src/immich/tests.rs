//! The Immich adapter against a fake server that answers as Immich 3.4.3
//! does, with a partner's photo and a shared album mixed in.

use super::*;
use axum::extract::Path;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use std::sync::{Arc, Mutex};

const ME: &str = "11111111-1111-4111-8111-111111111111";
const PARTNER: &str = "22222222-2222-4222-8222-222222222222";
const MINE: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const THEIRS: &str = "bbbbbbbb-0000-4000-8000-000000000002";

#[derive(Default)]
struct Seen {
    keys: Mutex<Vec<String>>,
    bodies: Mutex<Vec<Value>>,
    smart_off: bool,
}

fn asset(id: &str, owner: &str, kind: &str, name: &str) -> Value {
    json!({
        "id": id, "ownerId": owner, "type": kind, "originalFileName": name,
        "localDateTime": "2026-12-01T10:00:00.000Z", "fileCreatedAt": "2026-12-01T09:00:00.000Z",
        "isFavorite": true, "duration": if kind == "VIDEO" { json!(65_000) } else { Value::Null },
        // What the adapter must never pass on.
        "exifInfo": { "city": "Somewhere", "latitude": 1.5, "longitude": 2.5 },
        "people": [{ "id": "p1", "name": "Someone" }],
    })
}

fn search(seen: &Seen) -> Value {
    let _ = seen;
    json!({ "albums": { "total": 0, "count": 0, "items": [], "facets": [] },
            "assets": { "total": 3, "count": 3, "facets": [], "nextPage": null, "items": [
                asset(MINE, ME, "VIDEO", "clip.mov"),
                asset(THEIRS, PARTNER, "IMAGE", "partner.jpg"),
                asset("cccccccc-0000-4000-8000-000000000003", ME, "IMAGE", "beach.jpg"),
            ] } })
}

async fn fake(smart_off: bool) -> (String, Arc<Seen>) {
    let seen = Arc::new(Seen {
        smart_off,
        ..Seen::default()
    });
    let keep = |seen: Arc<Seen>, headers: &HeaderMap| {
        seen.keys.lock().unwrap().push(
            headers
                .get("x-api-key")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string(),
        );
    };
    let s = seen.clone();
    let app = Router::new()
        .route(
            "/api/users/me",
            get({
                let s = s.clone();
                move |headers: HeaderMap| async move {
                    keep(s, &headers);
                    Json(json!({ "id": ME, "name": "Alice", "email": "alice@example.org" }))
                }
            }),
        )
        .route(
            "/api/assets/statistics",
            get({
                let s = s.clone();
                move |headers: HeaderMap| async move {
                    keep(s, &headers);
                    Json(json!({ "images": 120, "videos": 7, "total": 127 }))
                }
            }),
        )
        .route(
            "/api/search/metadata",
            post({
                let s = s.clone();
                move |headers: HeaderMap, Json(body): Json<Value>| async move {
                    keep(s.clone(), &headers);
                    s.bodies.lock().unwrap().push(body);
                    Json(search(&s))
                }
            }),
        )
        .route(
            "/api/search/smart",
            post({
                let s = s.clone();
                move |headers: HeaderMap, Json(body): Json<Value>| async move {
                    keep(s.clone(), &headers);
                    s.bodies.lock().unwrap().push(body);
                    if s.smart_off {
                        (StatusCode::BAD_REQUEST, "{\"message\":\"Smart search is not enabled\"}").into_response()
                    } else {
                        Json(search(&s)).into_response()
                    }
                }
            }),
        )
        .route(
            "/api/albums",
            get(|| async {
                Json(json!([
                    { "id": "dddddddd-0000-4000-8000-000000000004", "albumName": "Trip", "assetCount": 12,
                      "albumThumbnailAssetId": MINE, "updatedAt": "2026-11-02T00:00:00.000Z",
                      "albumUsers": [{ "role": "owner", "user": { "id": ME } }] },
                    { "id": "eeeeeeee-0000-4000-8000-000000000005", "albumName": "Their trip", "assetCount": 3,
                      "updatedAt": "2026-12-02T00:00:00.000Z",
                      "albumUsers": [{ "role": "owner", "user": { "id": PARTNER } }] },
                    { "id": "ffffffff-0000-4000-8000-000000000006", "albumName": "Old", "assetCount": 1,
                      "ownerId": ME, "updatedAt": "2025-01-01T00:00:00.000Z" }
                ]))
            }),
        )
        .route(
            "/api/assets/{id}",
            get(|Path(id): Path<String>| async move {
                let owner = if id == MINE { ME } else { PARTNER };
                Json(asset(&id, owner, "IMAGE", "x.jpg"))
            }),
        )
        .route(
            "/api/assets/{id}/thumbnail",
            get(|Path(id): Path<String>| async move {
                if id == "html00000-0000" {
                    return ([(header::CONTENT_TYPE, "text/html")], "<script>").into_response();
                }
                ([(header::CONTENT_TYPE, "image/webp")], vec![1u8, 2, 3]).into_response()
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (url, seen)
}

fn library(files: &tempfile::TempDir, url: &str) -> Immich {
    static FILES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let path = files.path().join(format!(
        "paapeos-immich-{}-{}",
        std::process::id(),
        FILES.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    std::fs::write(&path, "the-key\n").unwrap();
    Immich::new(Client::new(), url, path)
}

#[tokio::test]
async fn counts_recent_and_albums_are_the_persons_own() {
    let files = tempfile::TempDir::with_prefix("paapeos-immich-").unwrap();
    let (url, seen) = fake(false).await;
    let immich = library(&files, &url);
    let counts = immich.counts().await.unwrap();
    assert_eq!((counts.photos, counts.videos), (120, 7));
    let recent = immich.recent(10).await.unwrap();
    let names: Vec<&str> = recent.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        names,
        ["clip.mov", "beach.jpg"],
        "a partner's photo is dropped"
    );
    assert_eq!(recent[0].kind, MediaKind::Video);
    assert_eq!(recent[0].duration_ms, Some(65_000));
    assert_eq!(recent[1].duration_ms, None);
    // Nothing about places or people is asked for or kept.
    let body = seen.bodies.lock().unwrap()[0].clone();
    assert_eq!(body["withExif"], json!(false));
    assert_eq!(body["withPeople"], json!(false));
    let text = serde_json::to_string(&recent).unwrap();
    for word in ["Somewhere", "latitude", "Someone", "people", "city"] {
        assert!(!text.contains(word), "{word} leaked: {text}");
    }
    let albums = immich.albums().await.unwrap();
    let names: Vec<&str> = albums.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(
        names,
        ["Trip", "Old"],
        "newest first, a shared album dropped"
    );
    assert!(seen.keys.lock().unwrap().iter().all(|key| key == "the-key"));
}

#[tokio::test]
async fn search_falls_back_to_file_names_without_smart_search() {
    let files = tempfile::TempDir::with_prefix("paapeos-immich-").unwrap();
    let (url, seen) = fake(true).await;
    let found = library(&files, &url).search("beach", 5).await.unwrap();
    assert_eq!(found.len(), 2);
    let bodies = seen.bodies.lock().unwrap().clone();
    assert_eq!(bodies[0]["query"], json!("beach"));
    assert_eq!(bodies[1]["originalFileName"], json!("beach"));
    let (url, _) = fake(false).await;
    assert_eq!(
        library(&files, &url)
            .search("beach", 1)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_thumbnail_is_served_only_of_the_persons_own_image() {
    let files = tempfile::TempDir::with_prefix("paapeos-immich-").unwrap();
    let (url, _) = fake(false).await;
    let immich = library(&files, &url);
    let mine = immich.thumbnail(MINE).await.unwrap();
    assert_eq!(mine.content_type, "image/webp");
    assert_eq!(mine.bytes, vec![1, 2, 3]);
    assert!(matches!(
        immich.thumbnail(THEIRS).await,
        Err(ProviderError::NotFound(_))
    ));
    assert!(matches!(
        immich.thumbnail("../users").await,
        Err(ProviderError::NotFound(_))
    ));
}

#[tokio::test]
async fn errors_name_the_product_never_a_value() {
    let files = tempfile::TempDir::with_prefix("paapeos-immich-").unwrap();
    let immich = Immich::new(
        Client::new(),
        "http://127.0.0.1:9",
        std::path::PathBuf::from("/nonexistent/key"),
    );
    let error = immich.counts().await.unwrap_err().to_string();
    assert!(error.contains("immich API key"), "{error}");
    let (url, _) = fake(false).await;
    let error = library(&files, &format!("{url}/missing"))
        .counts()
        .await
        .unwrap_err();
    assert!(matches!(error, ProviderError::NotFound(_)));
    assert_eq!(error.to_string(), "immich: HTTP 404");
}

#[test]
fn old_durations_are_read() {
    assert_eq!(clock_ms("0:01:05.500000"), Some(65_500));
    assert_eq!(clock_ms("bad"), None);
}

/// What Immich 4.0.1 answered, a partner's photo first, given one item a page.
const REAL: &str = include_str!("../../tests/fixtures/immich/search.json");

#[tokio::test]
async fn a_partners_newer_photos_do_not_hide_the_persons_own() {
    let files = tempfile::TempDir::with_prefix("paapeos-immich-").unwrap();
    let one_a_page = |Json(body): Json<Value>| async move {
        let page = body["page"].as_u64().unwrap_or(1);
        let mut answer: Value = serde_json::from_str(REAL).unwrap();
        let items = answer["assets"]["items"].as_array().unwrap().clone();
        let at = usize::try_from(page).unwrap() - 1;
        answer["assets"]["items"] = json!([items[at]]);
        if at + 1 < items.len() {
            answer["assets"]["nextPage"] = json!((page + 1).to_string());
        }
        Json(answer)
    };
    let app = Router::new()
        .route("/api/users/me", get(|| async { Json(json!({ "id": ME })) }))
        .route("/api/search/metadata", post(one_a_page))
        .route("/api/search/smart", post(one_a_page));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let immich = library(&files, &url);
    let names = |photos: Vec<Photo>| -> Vec<String> {
        photos.into_iter().map(|photo| photo.name).collect()
    };
    assert_eq!(names(immich.recent(1).await.unwrap()), ["garden.png"]);
    let all = ["garden.png", "harbour.png"];
    assert_eq!(names(immich.recent(10).await.unwrap()), all);
    assert_eq!(names(immich.search("x", 10).await.unwrap()), all);
}
