//! The game libraries end to end (ADR 26): the real `paaped` binary reads
//! a `RomM` served by this test through the real adapter, with the client
//! token from its file, and shows it in the declared section `games`.

mod support;

use axum::extract::Query;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use paapeos_core::presentation::ui::{Block, Screen};
use paapeos_core::Section;
use serde_json::{json, Value};
use std::collections::HashMap;
use support::{toml_string, Lab, LabOptions, TempDir};

const ROMM_TOKEN: &str = "rmm_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn authorized(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        == Some(&format!("Bearer {ROMM_TOKEN}"))
}

async fn platforms(headers: HeaderMap) -> impl IntoResponse {
    if !authorized(&headers) {
        return (StatusCode::FORBIDDEN, Json(json!({"detail": "Forbidden"})));
    }
    (
        StatusCode::OK,
        Json(json!([
            {"id": 1, "slug": "snes", "fs_slug": "snes", "name": "Super Nintendo Entertainment System",
             "display_name": "Super Nintendo", "rom_count": 2, "fs_size_bytes": 8_388_608},
            {"id": 2, "slug": "gb", "fs_slug": "gb", "name": "Game Boy",
             "display_name": "Game Boy", "rom_count": 1, "fs_size_bytes": 65_536}
        ])),
    )
}

async fn roms(
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    if !authorized(&headers) {
        return (StatusCode::FORBIDDEN, Json(json!({"detail": "Forbidden"})));
    }
    // What the adapter asks for: the newest few, never the whole library.
    let asked: Value = json!({
        "limit": query.get("limit"),
        "order_by": query.get("order_by"),
        "order_dir": query.get("order_dir"),
    });
    assert_eq!(
        asked,
        json!({"limit": "10", "order_by": "created_at", "order_dir": "desc"})
    );
    (
        StatusCode::OK,
        Json(json!({
            "items": [
                {"id": 3, "name": "Chrono Trigger", "fs_name": "Chrono Trigger (USA).sfc",
                 "platform_display_name": "Super Nintendo", "fs_size_bytes": 4_194_304,
                 "created_at": "2026-12-10T12:00:00Z"}
            ],
            "total": 3, "limit": 10, "offset": 0
        })),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_library_shows_in_its_section() {
    let secrets = TempDir::new("games-secrets");
    let token = secrets.path().join("romm-token");
    std::fs::write(&token, format!("{ROMM_TOKEN}\n")).unwrap();
    let app = Router::new()
        .route("/api/platforms", get(platforms))
        .route("/api/roms", get(roms));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let extra = format!(
        r#"
[[services]]
id = "romm"
adapter = "romm"
url = "http://127.0.0.1:{port}"
token_file = {token}

[[sections]]
id = "games"
icon = "games"
order = 17
names = {{ en = "Games", es = "Juegos", pt = "Jogos" }}
"#,
        token = toml_string(&token.display().to_string()),
    );
    let lab = Lab::start_with(
        "games",
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await;
    let view = lab.viewer.games().await.unwrap();
    let Section::Ready(library) = &view.libraries[0].library else {
        panic!("the library reads: {view:?}\n{}", lab.server_log());
    };
    assert_eq!(library.games, 3);
    assert_eq!(library.platforms[0].name, "Super Nintendo");
    assert_eq!(library.recent[0].name, "Chrono Trigger");
    let screen: Screen = lab.viewer.get("api/v1/sections/games/apps").await.unwrap();
    assert!(
        matches!(&screen.blocks[0], Block::Hero { headline, .. } if headline == "3 games"),
        "{screen:?}"
    );
}
