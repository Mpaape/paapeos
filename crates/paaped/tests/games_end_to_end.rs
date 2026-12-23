//! The game libraries end to end (ADR 26): the real `paaped` binary reads
//! a `RomM` served by this test through the real adapter, with the client
//! token from its file, shows it in the declared section `games`, and
//! searches it over the API, MCP and the client, and serves its covers
//! (ADR 50).

mod support;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use paapeos_core::games::{GameQuery, PAGE_MAX};
use paapeos_core::presentation::ui::{Block, CardStyle, Command, Screen};
use paapeos_core::studio::photos::THUMBNAIL_MAX;
use paapeos_core::Section;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use support::{toml_string, Lab, LabOptions, TempDir, VIEWER_TOKEN};

/// A member without the games section.
const MEMBER_TOKEN: &str = "member-token-of-the-games-test";

/// Where the fake library keeps the cover of game 3, as `RomM` writes it.
const COVER: &str = "/assets/romm/resources/roms/1/3/cover/small.png?ts=2026-12-10 12:00:00+00:00";
/// What that file holds: only its type is read.
const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\nthe cover";

/// The parameters of every search the fake library was asked.
type Searches = Arc<Mutex<Vec<HashMap<String, String>>>>;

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
    State(searches): State<Searches>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    if !authorized(&headers) {
        return (StatusCode::FORBIDDEN, Json(json!({"detail": "Forbidden"})));
    }
    if query.get("order_by").map(String::as_str) == Some("name") {
        searches.lock().unwrap().push(query);
        return (
            StatusCode::OK,
            Json(json!({
                "items": [
                    {"id": 3, "name": "Chrono Trigger", "fs_name": "Chrono Trigger (USA).sfc",
                     "platform_slug": "snes", "platform_display_name": "Super Nintendo",
                     "fs_size_bytes": 4_194_304, "path_cover_small": COVER}
                ],
                "total": 2, "limit": 1, "offset": 0
            })),
        );
    }
    if query.get("last_played").map(String::as_str) == Some("true") {
        return (
            StatusCode::OK,
            Json(json!({
                "items": [
                    {"id": 4, "name": "Echo Dungeon", "platform_display_name": "Game Boy",
                     "rom_user": {"rom_id": 4, "last_played": "2026-12-22T21:00:00Z"}}
                ],
                "total": 1, "limit": 10, "offset": 0
            })),
        );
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

/// `GET /api/roms/{id}`: 3 has a cover; the others go wrong, each its way.
async fn rom(
    State(searches): State<Searches>,
    headers: HeaderMap,
    Path(id): Path<u64>,
) -> impl IntoResponse {
    if !authorized(&headers) {
        return (StatusCode::FORBIDDEN, Json(json!({"detail": "Forbidden"})));
    }
    searches.lock().unwrap().push(HashMap::new());
    let cover = match id {
        3 => COVER,
        4 => "",
        5 => "/assets/romm/resources/roms/1/5/cover/small.png",
        6 => "/assets/romm/resources/roms/1/6/cover/small.png",
        7 => "http://127.0.0.1:1/cover.png",
        8 => "/assets/romm/resources/../../../api/platforms",
        _ => return (StatusCode::NOT_FOUND, Json(json!({"detail": "none"}))),
    };
    (
        StatusCode::OK,
        Json(json!({"id": id, "path_cover_small": cover,
            "url_cover": "http://127.0.0.1:1/third-party.png"})),
    )
}

/// The files of the covers: a picture, a page and one far too large.
async fn cover_file(Path(id): Path<u64>) -> impl IntoResponse {
    match id {
        3 => ([("content-type", "image/png")], PICTURE.to_vec()),
        5 => ([("content-type", "text/html")], b"<script>".to_vec()),
        _ => ([("content-type", "image/png")], vec![0; THUMBNAIL_MAX + 1]),
    }
}

/// `GET path` with `token`: the status and the body.
async fn get_as(lab: &Lab, path: &str, token: &str) -> (u16, String) {
    let response = reqwest::Client::new()
        .get(format!("{}/{path}", lab.url()))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.text().await.unwrap())
}

/// Calls the MCP tool `games` with `arguments`, as the viewer.
async fn mcp_games(lab: &Lab, arguments: Value) -> Value {
    reqwest::Client::new()
        .post(format!("{}/mcp", lab.url()))
        .bearer_auth(VIEWER_TOKEN)
        .header("accept", "application/json, text/event-stream")
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "games", "arguments": arguments}}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_library_shows_in_its_section_and_is_searched() {
    let secrets = TempDir::new("games-secrets");
    let token = secrets.path().join("romm-token");
    std::fs::write(&token, format!("{ROMM_TOKEN}\n")).unwrap();
    let searches = Searches::default();
    let app = Router::new()
        .route("/api/platforms", get(platforms))
        .route("/api/roms", get(roms))
        .route("/api/roms/{id}", get(rom))
        .route(
            "/assets/romm/resources/roms/1/{id}/cover/small.png",
            get(cover_file),
        )
        .with_state(searches.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let extra = format!(
        r#"
[[auth.tokens]]
name = "kid"
role = "member"
sha256 = "{member}"

[[services]]
id = "romm"
adapter = "romm"
url = "http://127.0.0.1:{port}"
token_file = {token}
[services.options]
public_url = "http://games.example.org"

[[sections]]
id = "games"
icon = "games"
order = 17
names = {{ en = "Games", es = "Juegos", pt = "Jogos" }}
"#,
        token = toml_string(&token.display().to_string()),
        member = paapeos_web::auth::hash_token(MEMBER_TOKEN),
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
    let Section::Ready(played) = &view.libraries[0].played else {
        panic!("what was played reads: {view:?}\n{}", lab.server_log());
    };
    assert_eq!(
        played[0].last_played.as_deref(),
        Some("2026-12-22T21:00:00Z")
    );
    let screen: Screen = lab.viewer.get("api/v1/sections/games/apps").await.unwrap();
    // What was played last comes first.
    assert!(
        matches!(&screen.blocks[0], Block::Cards { style: CardStyle::Shelf, cards, .. }
            if cards[0].title == "Echo Dungeon"),
        "{screen:?}"
    );
    // The section's screen searches: a form that opens the library.
    assert!(
        matches!(
            &screen.blocks[1],
            Block::Form {
                command: Command::Open { .. },
                ..
            }
        ),
        "{screen:?}"
    );
    assert!(
        matches!(&screen.blocks[3], Block::Hero { headline, .. } if headline == "3 games"),
        "{screen:?}"
    );

    // Search, platform, favourites and playable reach the library, the
    // limit capped.
    let found = lab
        .viewer
        .games_library(&GameQuery {
            search: Some("chrono & co".into()),
            platform: Some("snes".into()),
            favourites: true,
            playable: true,
            offset: 0,
            limit: Some(5000),
        })
        .await
        .unwrap();
    assert_eq!(found.libraries[0].id, "romm");
    let Section::Ready(page) = &found.libraries[0].page else {
        panic!("the search reads: {found:?}\n{}", lab.server_log());
    };
    // The link is for people: the public address, never the one the
    // server reaches the library at.
    let url = "http://games.example.org/rom/3".to_string();
    assert_eq!(page.games[0].url.as_deref(), Some(url.as_str()));
    assert_eq!((page.total, page.next_offset), (2, Some(1)));
    let asked = searches.lock().unwrap().pop().unwrap();
    let cap = PAGE_MAX.to_string();
    for (key, value) in [
        ("search_term", "chrono & co"),
        ("platform_ids", "1"),
        ("favorite", "true"),
        ("playable", "true"),
        ("limit", cap.as_str()),
        ("offset", "0"),
        ("with_provider_metadata", "false"),
    ] {
        assert_eq!(asked.get(key).map(String::as_str), Some(value), "{key}");
    }

    // The same through MCP.
    let answer = mcp_games(&lab, json!({"search": "chrono", "limit": 1})).await;
    assert_eq!(answer["result"]["isError"], false, "{answer}");
    assert!(answer.to_string().contains(&url), "{answer}");
    let asked = searches.lock().unwrap().pop().unwrap();
    assert_eq!(asked.get("search_term").map(String::as_str), Some("chrono"));
    assert_eq!(asked.get("limit").map(String::as_str), Some("1"));
    assert_eq!(asked.get("favorite"), None);
    // Without arguments the overview; the first page is still a page.
    let overview = mcp_games(&lab, json!({})).await;
    assert!(overview.to_string().contains("recent"), "{overview}");
    let first = mcp_games(&lab, json!({"offset": 0})).await;
    assert!(first.to_string().contains("next_offset"), "{first}");
    assert!(searches.lock().unwrap().pop().is_some());

    // The screen's posters lead to the game's page and show its cover.
    let screen = lab
        .viewer
        .games_library_screen(&GameQuery::default())
        .await
        .unwrap();
    assert!(
        matches!(&screen.blocks[3], Block::Cards { cards, .. }
            if cards[0].url.as_deref() == Some(url.as_str())
                && cards[0].own_image() == Some("/api/v1/games/romm/3/cover")),
        "{screen:?}"
    );
    covers(&lab).await;
    places(&lab, &searches).await;
    searches.lock().unwrap().clear();

    // A misspelt parameter is refused rather than ignored.
    let (status, body) = get_as(&lab, "api/v1/games/library?serach=x", VIEWER_TOKEN).await;
    assert_eq!(status, 400, "{body}");

    // Control characters are refused and nothing is asked.
    let (status, body) = get_as(&lab, "api/v1/games/library?search=a%00b", VIEWER_TOKEN).await;
    assert_eq!(status, 422, "{body}");
    let (status, body) = get_as(&lab, "api/v1/games/library/ui?platform=a%0A", VIEWER_TOKEN).await;
    assert_eq!(status, 422, "{body}");
    let answer = mcp_games(&lab, json!({"search": "a\u{7}"})).await;
    assert_eq!(answer["result"]["isError"], true, "{answer}");

    // A member without the section is told there is nothing.
    for path in ["api/v1/games/library", "api/v1/games/library/ui"] {
        let (status, body) = get_as(&lab, &format!("{path}?search=chrono"), MEMBER_TOKEN).await;
        assert_eq!(status, 404, "{path}: {body}");
    }
    let (status, body) = get_as(&lab, "api/v1/games/romm/3/cover", MEMBER_TOKEN).await;
    assert_eq!(status, 404, "{body}");
    assert!(searches.lock().unwrap().is_empty());
}

/// What the screens' forms and links open: a search by name, a platform and
/// the next page, as a place and as the classic page, for nobody the section
/// is not shown to.
async fn places(lab: &Lab, searches: &Searches) {
    searches.lock().unwrap().clear();
    let place =
        json!({"kind": "game_library", "search": "chrono", "platform": "snes", "offset": 1});
    let response = post_as(lab, "api/v1/ui/open", VIEWER_TOKEN, &place).await;
    assert_eq!(response.0, 200, "{}", response.1);
    assert!(response.1.contains("Chrono Trigger"), "{}", response.1);
    let asked = searches.lock().unwrap().pop().unwrap();
    for (key, value) in [
        ("search_term", "chrono"),
        ("platform_ids", "1"),
        ("offset", "1"),
    ] {
        assert_eq!(asked.get(key).map(String::as_str), Some(value), "{key}");
    }
    let (status, body) = get_as(
        lab,
        "games/library?search=chrono&platform=snes",
        VIEWER_TOKEN,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("Chrono Trigger"), "{body}");
    assert!(
        body.contains("method=\"get\" action=\"/games/library\""),
        "{body}"
    );
    searches.lock().unwrap().clear();
    let (status, body) = post_as(lab, "api/v1/ui/open", MEMBER_TOKEN, &place).await;
    assert_eq!(status, 404, "{body}");
    let (status, body) = get_as(lab, "games/library?search=chrono", MEMBER_TOKEN).await;
    assert_eq!(status, 404, "{body}");
    assert!(searches.lock().unwrap().is_empty());
}

async fn post_as(lab: &Lab, path: &str, token: &str, body: &Value) -> (u16, String) {
    let response = reqwest::Client::new()
        .post(format!("{}/{path}", lab.url()))
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .unwrap();
    (response.status().as_u16(), response.text().await.unwrap())
}

/// A cover arrives with its type, and what is not one is refused.
async fn covers(lab: &Lab) {
    let (kind, bytes) = lab.viewer.game_cover("romm", 3).await.unwrap();
    assert_eq!((kind.as_str(), bytes.as_slice()), ("image/png", PICTURE));
    let response = reqwest::Client::new()
        .get(format!("{}/api/v1/games/romm/3/cover", lab.url()))
        .bearer_auth(VIEWER_TOKEN)
        .send()
        .await
        .unwrap();
    let headers = response.headers();
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["cross-origin-resource-policy"], "same-origin");
    assert!(headers["cache-control"]
        .to_str()
        .unwrap()
        .contains("private"));

    for (path, expected, why) in [
        ("romm/4", 404, "a game without a cover"),
        ("romm/5", 502, "a page in place of a picture"),
        ("romm/6", 502, "a picture too large"),
        ("romm/7", 404, "another site's address"),
        ("romm/8", 404, "a path that climbs out"),
        ("romm/9", 404, "no such game"),
        ("other/3", 404, "no such library"),
        ("romm/..%2F3", 400, "an id that is not a number"),
    ] {
        let path = format!("api/v1/games/{path}/cover");
        let (status, body) = get_as(lab, &path, VIEWER_TOKEN).await;
        assert_eq!(status, expected, "{why}: {body}");
    }

    // Several at once, as text: a television's way. One with no cover is
    // missing; one that could not be read is in neither list.
    let (status, group) = get_as(lab, "api/v1/games/romm/covers?ids=3,4,5", VIEWER_TOKEN).await;
    assert_eq!(status, 200, "{group}");
    let group: serde_json::Value = serde_json::from_str(&group).unwrap();
    assert_eq!(group["pictures"].as_array().unwrap().len(), 1, "{group}");
    assert_eq!(group["pictures"][0]["item"], "3", "{group}");
    assert_eq!(group["pictures"][0]["type"], "image/png", "{group}");
    assert_eq!(group["missing"], json!(["4"]), "{group}");
    let many = ["3"; 25].join(",");
    for ids in ["three", many.as_str()] {
        let path = format!("api/v1/games/romm/covers?ids={ids}");
        let (status, body) = get_as(lab, &path, VIEWER_TOKEN).await;
        assert_eq!(status, 422, "{body}");
    }
    let (status, body) = get_as(lab, "api/v1/games/romm/covers?ids=3", MEMBER_TOKEN).await;
    assert_eq!(status, 404, "{body}");
}
