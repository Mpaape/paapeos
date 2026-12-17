//! The Studio over HTTP and MCP: each person's photos are theirs alone, and
//! never reach the context for agents.

use super::*;
use axum::body::Body;
use axum::http::Request;
use paapeos_app::Providers;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::studio::photos::{
    Album, MediaKind, Photo, PhotoAccount, PhotoCounts, PhotoLibrary, Thumbnail,
};
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::time::Duration;
use tower::ServiceExt;

const ALICE: &str = "paapeos_alice-token-0123456789abcdef";
const CHILD: &str = "paapeos_child-token-0123456789abcdef";
const ROOT: &str = "paapeos_root-token-0123456789abcdef";

struct Library;

#[paapeos_core::async_trait]
impl PhotoLibrary for Library {
    async fn counts(&self) -> ProviderResult<PhotoCounts> {
        Ok(PhotoCounts {
            photos: 41,
            videos: 1,
        })
    }
    async fn recent(&self, _limit: usize) -> ProviderResult<Vec<Photo>> {
        Ok(vec![Photo {
            id: "a1".into(),
            kind: MediaKind::Photo,
            name: "private-birthday.jpg".into(),
            taken: None,
            favorite: false,
            duration_ms: None,
        }])
    }
    async fn albums(&self) -> ProviderResult<Vec<Album>> {
        Ok(Vec::new())
    }
    async fn search(&self, _query: &str, limit: usize) -> ProviderResult<Vec<Photo>> {
        self.recent(limit).await
    }
    async fn thumbnail(&self, id: &str) -> ProviderResult<Thumbnail> {
        if id == "a1" {
            Ok(Thumbnail {
                content_type: "image/jpeg".into(),
                bytes: vec![0xff, 0xd8, 0xff],
            })
        } else {
            Err(ProviderError::NotFound("no".into()))
        }
    }
}

fn lab() -> Router {
    let raw = format!(
        "mode = \"token\"\n\
         [[tokens]]\nname = \"alice\"\nrole = \"viewer\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"root\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"child\"\nrole = \"member\"\nsha256 = \"{}\"\n",
        auth::hash_token(ALICE),
        auth::hash_token(ROOT),
        auth::hash_token(CHILD)
    );
    let auth_settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
    let store = Arc::new(MemoryStore::default());
    let providers = Providers {
        photos: vec![PhotoAccount {
            service: "photos-alice".into(),
            name: "Immich".into(),
            person: "alice".into(),
            library: Arc::new(Library),
        }],
        ..Providers::default()
    };
    let service =
        Service::new(providers, Vec::new(), Duration::from_millis(500)).with_audit(store.clone());
    let config =
        Config::from_toml("[[sections]]\nid = \"studio\"\nicon = \"palette\"\norder = 45\nnames = { en = \"Studio\", es = \"Estudio\", pt = \"Estúdio\" }\n")
            .unwrap();
    let sections = paapeos_core::sections::SectionCatalog::new(config.sections.clone()).unwrap();
    router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config,
        server: ServerSettings::default(),
        auth: Auth::from_settings(&auth_settings).unwrap().with_sessions(
            store.clone(),
            store,
            false,
        ),
        i18n: I18n::load().unwrap(),
        sections,
        version: "test",
    })
}

async fn get(router: &Router, path: &str, token: &str) -> (StatusCode, Vec<u8>, HeaderMap) {
    let request = Request::builder()
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, bytes.to_vec(), headers)
}

async fn json_of(router: &Router, path: &str, token: &str) -> (StatusCode, Value) {
    let (status, bytes, _) = get(router, path, token).await;
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn mcp(router: &Router, token: &str, arguments: &Value) -> Value {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "studio_photos", "arguments": arguments } });
    let request = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn a_person_reads_their_own_photos_and_an_operator_none() {
    let lab = lab();
    let (status, mine) = json_of(&lab, "/api/v1/studio/photos", ALICE).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(mine["libraries"][0]["counts"]["data"]["photos"], 41);
    let (_, root) = json_of(&lab, "/api/v1/studio/photos", ROOT).await;
    assert_eq!(root["configured"], true);
    assert_eq!(root["libraries"], json!([]));
    let (_, found) = json_of(&lab, "/api/v1/studio/photos/search?q=birthday", ROOT).await;
    assert_eq!(found["libraries"], json!([]));
    let (_, found) = json_of(&lab, "/api/v1/studio/photos/search?q=birthday", ALICE).await;
    assert_eq!(
        found["libraries"][0]["found"]["data"][0]["name"],
        "private-birthday.jpg"
    );
    let (status, _) = json_of(&lab, "/api/v1/studio/photos/search?q=%07", ALICE).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn a_thumbnail_goes_only_to_its_person_and_stays_on_this_site() {
    let lab = lab();
    let path = "/api/v1/studio/photos/photos-alice/a1/thumbnail";
    let (status, bytes, headers) = get(&lab, path, ALICE).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, vec![0xff, 0xd8, 0xff]);
    assert_eq!(headers["content-type"], "image/jpeg");
    assert_eq!(headers["cross-origin-resource-policy"], "same-origin");
    assert!(headers["cache-control"]
        .to_str()
        .unwrap()
        .starts_with("private"));
    let (status, bytes, _) = get(&lab, path, ROOT).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!String::from_utf8_lossy(&bytes).contains("alice"));
    let (status, _, _) = get(
        &lab,
        "/api/v1/studio/photos/photos-alice/zz/thumbnail",
        ALICE,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn photos_never_reach_the_context_or_another_persons_agent() {
    let lab = lab();
    for path in ["/context.md", "/api/v1/context"] {
        for token in [ALICE, ROOT] {
            let (_, bytes, _) = get(&lab, path, token).await;
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("private-birthday"), "{path}");
        }
    }
    let answer = mcp(&lab, ROOT, &json!({})).await;
    assert_eq!(
        answer["result"]["structuredContent"]["libraries"],
        json!([])
    );
    let answer = mcp(&lab, ALICE, &json!({ "query": "birthday" })).await;
    let data = &answer["result"]["structuredContent"];
    assert!(data["untrusted"].is_string());
    assert_eq!(
        data["libraries"][0]["found"]["data"][0]["name"],
        "private-birthday.jpg"
    );
}

#[tokio::test]
async fn the_studio_section_is_calm_and_each_part_has_its_own_page() {
    let lab = lab();
    let (status, screen) = json_of(&lab, "/api/v1/sections/studio/apps", ALICE).await;
    assert_eq!(status, StatusCode::OK);
    // One hero, then one card per part that leads to its details.
    assert_eq!(screen["blocks"][0]["type"], "hero");
    assert_eq!(screen["blocks"][1]["type"], "cards");
    let cards = screen["blocks"][1]["cards"].as_array().unwrap();
    let parts: Vec<&str> = cards
        .iter()
        .map(|card| card["target"]["part"].as_str().unwrap())
        .collect();
    assert_eq!(parts, ["photos", "images", "videos", "games"]);
    assert_eq!(cards[0]["subtitle"], "42 photos and videos");
    assert!(
        !screen.to_string().contains("private-birthday"),
        "details stay on the part's page"
    );
    let (_, screen) = json_of(&lab, "/api/v1/sections/studio/apps", ROOT).await;
    assert!(!screen.to_string().contains("42 photos"));

    let (status, bytes, _) = get(&lab, "/sections/studio", ALICE).await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&bytes).contains("href=\"/studio/photos\""));
    let (status, bytes, _) = get(&lab, "/studio/photos", ALICE).await;
    assert_eq!(status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&bytes).contains("private-birthday.jpg"));
    let (status, bytes, _) = get(&lab, "/studio/photos", ROOT).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!String::from_utf8_lossy(&bytes).contains("private-birthday"));
    let (status, _, _) = get(&lab, "/studio/nothing", ALICE).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Any front end opens a part as the card carried it.
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/ui/open")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {ALICE}"))
        .body(Body::from(
            json!({ "kind": "studio", "part": "photos" }).to_string(),
        ))
        .unwrap();
    let response = lab.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("private-birthday.jpg"));
}

#[tokio::test]
async fn a_member_sees_no_studio_unless_the_owner_shows_its_section() {
    let lab = lab();
    for path in ["/api/v1/sections/studio/apps", "/sections/studio"] {
        let (status, _, _) = get(&lab, path, CHILD).await;
        assert!(
            matches!(status, StatusCode::NOT_FOUND | StatusCode::CONFLICT),
            "{path}: {status}"
        );
    }
    for path in [
        "/api/v1/studio/ui",
        "/api/v1/studio/images",
        "/studio/games",
    ] {
        let (status, _, _) = get(&lab, path, CHILD).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/ui/open")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {CHILD}"))
        .body(Body::from(
            json!({ "kind": "studio", "part": "images" }).to_string(),
        ))
        .unwrap();
    let response = lab.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}
