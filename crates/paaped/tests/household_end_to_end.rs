//! The household end to end (ADR 31): the real `paaped` binary, two members
//! of the household (`ana`, who has an inbox and a deck, and `bo`, who has
//! neither), an operator and two agents with credentials of their own.
//!
//! Each member reaches their own things and nobody else's, by every route
//! a front end has: the API, the pages, the section and shell screens, the
//! action catalog, MCP, search, notifications and the event stream. An
//! agent reads a person's things only when its credential was granted them
//! by that person, and then only theirs. A member issues such a credential
//! herself (ADR 52).

mod support;

use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use paapeos_core::credentials::{ActorKind, NewCredential};
use paapeos_core::model::Role;
use paapeos_core::people::Own;
use serde_json::{json, Value};
use support::{toml_string, Lab, LabOptions, TempDir};

const MATRIX_TOKEN: &str = "syt_the_households_matrix_token";
const ANA_TOKEN: &str = "pe_test_member_ana_0123456789abcdef0123456789abcdef";
const BO_TOKEN: &str = "pe_test_member_bo_0123456789abcdef0123456789abcdef";
/// What ana's message says: it must never reach anyone but ana.
const SECRET: &str = "the birthday surprise is on saturday";
/// What ana's deck is called and a card of it says.
const ANA_DECK: &str = "Ana private deck";
const ANA_CARD: &str = "ana-only card front";
const FAMILY: &str = "!family:example.org";

fn authorized(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        == Some(&format!("Bearer {MATRIX_TOKEN}"))
}

fn message(id: &str, body: &str) -> Value {
    json!({"type": "m.room.message", "event_id": id, "sender": "@bo:example.org",
           "origin_server_ts": 1_800_000_000_000_u64,
           "content": {"msgtype": "m.text", "body": body}})
}

async fn sync(headers: HeaderMap) -> impl IntoResponse {
    if !authorized(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"errcode": "M_UNKNOWN_TOKEN"})),
        );
    }
    (
        StatusCode::OK,
        Json(json!({
            "next_batch": "s1",
            "rooms": {"join": {FAMILY: {
                "state": {"events": [
                    {"type": "m.room.name", "state_key": "", "content": {"name": "Family"}}
                ]},
                "timeline": {"events": [message("$1", SECRET)]},
                "unread_notifications": {"notification_count": 1, "highlight_count": 0}
            }}}
        })),
    )
}

async fn whoami(headers: HeaderMap) -> impl IntoResponse {
    if !authorized(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"errcode": "M_UNKNOWN_TOKEN"})),
        );
    }
    (StatusCode::OK, Json(json!({"user_id": "@ana:example.org"})))
}

async fn messages(headers: HeaderMap, Path(_room): Path<String>) -> impl IntoResponse {
    if !authorized(&headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"errcode": "M_UNKNOWN_TOKEN"})),
        );
    }
    (
        StatusCode::OK,
        Json(json!({"chunk": [message("$1", SECRET)], "start": "t1", "end": "t0"})),
    )
}

async fn state(Path((_room, _kind)): Path<(String, String)>) -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        Json(json!({"errcode": "M_NOT_FOUND"})),
    )
}

async fn accepted() -> impl IntoResponse {
    (StatusCode::OK, Json(json!({"event_id": "$sent"})))
}

async fn homeserver() -> u16 {
    let app = Router::new()
        .route("/_matrix/client/v3/sync", get(sync))
        .route("/_matrix/client/v3/account/whoami", get(whoami))
        .route("/_matrix/client/v3/rooms/{room}/messages", get(messages))
        .route("/_matrix/client/v3/rooms/{room}/state/{kind}", get(state))
        .route(
            "/_matrix/client/v3/rooms/{room}/read_markers",
            post(accepted),
        )
        .route(
            "/_matrix/client/v3/rooms/{room}/send/{kind}/{txn}",
            put(accepted),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    port
}

/// One request as any front end sends it: its status and its body.
async fn call(
    lab: &Lab,
    method: reqwest::Method,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> (u16, String) {
    let mut request = reqwest::Client::new()
        .request(method, format!("{}/{path}", lab.url()))
        .bearer_auth(token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.text().await.unwrap())
}

async fn get_as(lab: &Lab, path: &str, token: &str) -> (u16, String) {
    call(lab, reqwest::Method::GET, path, token, None).await
}

async fn post_as(lab: &Lab, path: &str, token: &str, body: Value) -> (u16, String) {
    call(lab, reqwest::Method::POST, path, token, Some(body)).await
}

/// The text an MCP tool answers `token` with.
async fn tool(lab: &Lab, token: &str, name: &str, arguments: Value) -> String {
    let (_, text) = post_as(
        lab,
        "mcp",
        token,
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
               "params": {"name": name, "arguments": arguments}}),
    )
    .await;
    text
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_person_reaches_their_own_things_and_nobody_elses() {
    let secrets = TempDir::new("household-secrets");
    let token = secrets.path().join("matrix-token");
    std::fs::write(&token, format!("{MATRIX_TOKEN}\n")).unwrap();
    let port = homeserver().await;
    let section = |id: &str, order: u32, extra: &str| {
        format!(
            "[[sections]]\nid = \"{id}\"\nicon = \"apps\"\norder = {order}\naudience = \"member\"\nnames = {{ en = \"{id}\", es = \"{id}\", pt = \"{id}\" }}\n{extra}\n"
        )
    };
    let extra = format!(
        r#"
[[auth.tokens]]
name = "ana"
role = "member"
sha256 = "{ana}"

[[auth.tokens]]
name = "bo"
role = "member"
sha256 = "{bo}"

[[services]]
id = "ana-matrix"
adapter = "matrix"
url = "http://127.0.0.1:{port}"
token_file = {token}
[services.options]
person = "ana"

{messages}{study}{home}{games}"#,
        ana = paapeos_web::auth::hash_token(ANA_TOKEN),
        bo = paapeos_web::auth::hash_token(BO_TOKEN),
        token = toml_string(&token.display().to_string()),
        messages = section("messages", 16, ""),
        study = section("study", 18, ""),
        home = section("home", 14, ""),
        games = section("games", 15, "[sections.readers]\npeople = [\"ana\"]"),
    );
    let lab = Lab::start_with(
        "household",
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await;

    // ---- ana, a member, reaches her own things.
    let (status, mine) = get_as(&lab, "api/v1/messages", ANA_TOKEN).await;
    assert_eq!(status, 200, "{mine}\n{}", lab.server_log());
    assert!(mine.contains(SECRET), "{mine}");
    let thread =
        "api/v1/messages/ana-matrix/thread?conversation=%21family%3Aexample.org".to_string();
    let (status, text) = get_as(&lab, &thread, ANA_TOKEN).await;
    assert_eq!(status, 200, "{text}");
    let (status, deck) = post_as(
        &lab,
        "api/v1/study/decks",
        ANA_TOKEN,
        json!({"name": ANA_DECK}),
    )
    .await;
    assert_eq!(status, 201, "{deck}");
    let deck: Value = serde_json::from_str(&deck).unwrap();
    let deck_id = deck["id"].as_u64().unwrap();
    let (status, card) = post_as(
        &lab,
        &format!("api/v1/study/decks/{deck_id}/cards"),
        ANA_TOKEN,
        json!({"front": ANA_CARD, "back": "back"}),
    )
    .await;
    assert!(status == 200 || status == 201, "{card}");
    let card_id = serde_json::from_str::<Value>(&card).unwrap()["id"]
        .as_u64()
        .unwrap();
    // Through the action catalog, as the screens' buttons do.
    let (status, replied) = post_as(
        &lab,
        "api/v1/actions/messages_reply",
        ANA_TOKEN,
        json!({"arguments": {"inbox": "ana-matrix", "conversation": FAMILY, "text": "see you"}}),
    )
    .await;
    assert_eq!(status, 200, "{replied}");
    let (status, screen) = get_as(&lab, "api/v1/sections/messages/apps", ANA_TOKEN).await;
    assert_eq!(status, 200, "{screen}");
    assert!(screen.contains(SECRET));
    // A shell window draws the section's screen.
    let (status, window) = get_as(&lab, "api/v1/sections/messages/screen", ANA_TOKEN).await;
    assert_eq!(status, 200, "{window}");
    assert!(window.contains(SECRET), "{window}");
    let (_, page) = get_as(&lab, "sections/study", ANA_TOKEN).await;
    assert!(page.contains(ANA_DECK), "{page}");
    // The home is shown to members; the games only to the readers named.
    assert_eq!(get_as(&lab, "api/v1/home", ANA_TOKEN).await.0, 200);
    assert_eq!(get_as(&lab, "api/v1/games", ANA_TOKEN).await.0, 200);

    // ---- A member who opens the overview is taken home, and reads in
    // words that a page of the lab is not theirs.
    let browser = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let asks = |path: &str| {
        browser
            .get(format!("{}/{path}", lab.url()))
            .bearer_auth(BO_TOKEN)
            .send()
    };
    let root = asks("").await.unwrap();
    assert_eq!(root.status().as_u16(), 303);
    let to = root.headers()["location"].to_str().unwrap();
    assert!(to.starts_with("/sections/"), "{to}");
    assert_eq!(asks(&to[1..]).await.unwrap().status().as_u16(), 200, "{to}");
    let refused = asks("infra").await.unwrap();
    assert_eq!(refused.status().as_u16(), 403);
    let refused = refused.text().await.unwrap();
    assert!(
        refused.contains("This page is not one of yours"),
        "{refused}"
    );
    let (status, refused) = get_as(&lab, "api/v1/infra", BO_TOKEN).await;
    assert_eq!(status, 403);
    assert!(refused.contains("\"error\""), "{refused}");

    // ---- bo, another member, reaches none of it, by any route.
    let (status, theirs) = get_as(&lab, "api/v1/messages", BO_TOKEN).await;
    assert_eq!(status, 200);
    let theirs: Value = serde_json::from_str(&theirs).unwrap();
    assert_eq!(theirs["inboxes"], json!([]));
    assert_eq!(theirs["person"], json!("bo"));
    // Their screen says it is not set up for them, and how is not theirs
    // to know.
    let (_, screen) = get_as(&lab, "api/v1/messages/ui", BO_TOKEN).await;
    assert!(screen.contains("not set up for you"), "{screen}");
    assert!(!screen.contains("[[services]]"), "{screen}");
    for path in [
        thread.clone(),
        format!("api/v1/study/decks/{deck_id}/cards"),
        format!("api/v1/study/decks/{deck_id}/due"),
        format!("api/v1/study/decks/{deck_id}/due/ui"),
    ] {
        let (status, body) = get_as(&lab, &path, BO_TOKEN).await;
        assert_eq!(status, 404, "{path}: {body}");
        assert!(!body.contains(SECRET) && !body.contains(ANA_CARD), "{body}");
    }
    for (path, body) in [
        (
            "api/v1/messages/ana-matrix/reply".to_string(),
            json!({"conversation": FAMILY, "text": "it's bo"}),
        ),
        (
            "api/v1/messages/ana-matrix/read".to_string(),
            json!({"conversation": FAMILY}),
        ),
        (
            format!("api/v1/study/cards/{card_id}/review"),
            json!({"grade": "easy"}),
        ),
    ] {
        let (status, answer) = post_as(&lab, &path, BO_TOKEN, body).await;
        assert_eq!(status, 404, "{path}: {answer}");
    }
    let (status, _) = call(
        &lab,
        reqwest::Method::DELETE,
        &format!("api/v1/study/decks/{deck_id}"),
        BO_TOKEN,
        None,
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = call(
        &lab,
        reqwest::Method::PUT,
        &format!("api/v1/study/cards/{card_id}"),
        BO_TOKEN,
        Some(json!({"front": "x", "back": "y"})),
    )
    .await;
    assert_eq!(status, 404);
    // The catalog's actions, as the buttons call them.
    for (action, arguments) in [
        (
            "messages_reply",
            json!({"inbox": "ana-matrix", "conversation": FAMILY, "text": "it's bo"}),
        ),
        (
            "messages_read",
            json!({"inbox": "ana-matrix", "conversation": FAMILY}),
        ),
        ("study_delete_deck", json!({"deck": deck_id})),
        (
            "study_update_card",
            json!({"card": card_id, "front": "x", "back": "y"}),
        ),
        ("study_review", json!({"card": card_id, "grade": "easy"})),
    ] {
        let (status, answer) = post_as(
            &lab,
            &format!("api/v1/actions/{action}"),
            BO_TOKEN,
            json!({ "arguments": arguments }),
        )
        .await;
        assert!(
            (400..500).contains(&status) && !answer.contains(SECRET),
            "{action}: {status} {answer}"
        );
    }
    let (status, study) = get_as(&lab, "api/v1/study", BO_TOKEN).await;
    assert_eq!(status, 200);
    assert!(!study.contains(ANA_DECK));
    // The section and shell screens, the page and search.
    for path in [
        "api/v1/sections/messages/apps",
        "api/v1/sections/messages/screen",
        "api/v1/sections/study/apps",
        "api/v1/sections/study/screen",
        "sections/messages",
        "sections/study",
        "api/v1/apps/search?q=family",
        "api/v1/apps/search?q=birthday",
    ] {
        let (_, body) = get_as(&lab, path, BO_TOKEN).await;
        assert!(
            !body.contains(SECRET) && !body.contains(ANA_DECK) && !body.contains("Family"),
            "{path}: {body}"
        );
    }
    // The places a shell window may open.
    for target in [
        json!({"kind": "studio", "part": "photos"}),
        json!({"kind": "module", "module": "apps"}),
    ] {
        let (_, body) = post_as(&lab, "api/v1/ui/open", BO_TOKEN, target.clone()).await;
        assert!(
            !body.contains(SECRET) && !body.contains(ANA_DECK),
            "{target}: {body}"
        );
    }
    // A section whose readers leave bo out is no section to him.
    assert_eq!(get_as(&lab, "api/v1/games", BO_TOKEN).await.0, 404);
    assert_eq!(get_as(&lab, "api/v1/games/ui", BO_TOKEN).await.0, 404);
    // MCP, notifications and the event stream.
    for name in ["messages", "messages_thread", "study", "study_due"] {
        let answer = tool(
            &lab,
            BO_TOKEN,
            name,
            json!({"inbox": "ana-matrix", "conversation": FAMILY, "deck": deck_id}),
        )
        .await;
        assert!(
            !answer.contains(SECRET) && !answer.contains(ANA_CARD),
            "{name}: {answer}"
        );
    }
    let (status, notes) = get_as(&lab, "api/v1/notifications", BO_TOKEN).await;
    assert_eq!(status, 200);
    assert!(!notes.contains(SECRET) && !notes.contains(ANA_CARD));
    for path in ["api/v1/events", "api/v1/events/stream", "context.md"] {
        let (status, body) = get_as(&lab, path, BO_TOKEN).await;
        assert_eq!(status, 403, "{path}: {body}");
    }

    // ---- An operator reads none of it either.
    let (_, theirs) = get_as(&lab, "api/v1/messages", support::OPERATOR_TOKEN).await;
    assert!(!theirs.contains(SECRET));
    let (status, _) = get_as(
        &lab,
        &format!("api/v1/study/decks/{deck_id}/cards"),
        support::OPERATOR_TOKEN,
    )
    .await;
    assert_eq!(status, 404);
    let events = lab.operator.get_json("api/v1/events").await.unwrap();
    assert!(!events.to_string().contains(SECRET));
    let notifications = lab.operator.get_json("api/v1/notifications").await.unwrap();
    assert!(!notifications.to_string().contains(SECRET));

    // ---- Agents: none reads a person's things without a grant from them.
    // A program cannot take a person's name.
    let taken = lab
        .operator
        .issue_credential(&NewCredential {
            name: "ana".into(),
            kind: ActorKind::Agent,
            role: Role::Viewer,
            expires_in_days: None,
            reads: Vec::new(),
        })
        .await;
    assert!(taken.is_err());
    let helper = lab
        .operator
        .issue_credential(&NewCredential {
            name: "helper".into(),
            kind: ActorKind::Agent,
            role: Role::Viewer,
            expires_in_days: None,
            reads: Vec::new(),
        })
        .await
        .unwrap();
    // The operator's own deck, and an agent the operator granted it.
    lab.operator.create_deck("Operator deck").await.unwrap();
    let scribe = lab
        .operator
        .issue_credential(&NewCredential {
            name: "scribe".into(),
            kind: ActorKind::Agent,
            role: Role::Viewer,
            expires_in_days: None,
            reads: vec![Own::Study],
        })
        .await
        .unwrap();
    assert_eq!(scribe.credential.reads, vec![Own::Study]);
    for agent in [&helper.token, &scribe.token] {
        let (_, inbox) = get_as(&lab, "api/v1/messages", agent).await;
        assert!(!inbox.contains(SECRET), "{inbox}");
        for path in [
            thread.clone(),
            format!("api/v1/study/decks/{deck_id}/cards"),
            "api/v1/sections/messages/apps".to_string(),
        ] {
            let (_, body) = get_as(&lab, &path, agent).await;
            assert!(
                !body.contains(SECRET) && !body.contains(ANA_CARD),
                "{path}: {body}"
            );
        }
        for name in ["messages", "messages_thread", "study_due"] {
            let answer = tool(
                &lab,
                agent,
                name,
                json!({"inbox": "ana-matrix", "conversation": FAMILY, "deck": deck_id}),
            )
            .await;
            assert!(
                !answer.contains(SECRET) && !answer.contains(ANA_CARD),
                "{answer}"
            );
        }
    }
    // Without a grant, an agent has no decks at all; with one, only its
    // granter's.
    let (status, _) = get_as(&lab, "api/v1/study", &helper.token).await;
    assert_eq!(status, 401);
    let (status, decks) = get_as(&lab, "api/v1/study", &scribe.token).await;
    assert_eq!(status, 200, "{decks}");
    assert!(
        decks.contains("Operator deck") && !decks.contains(ANA_DECK),
        "{decks}"
    );

    // ---- ana gives an agent of her own her messages, with no operator.
    let ask = |role: &str, name: &str| json!({"name": name, "kind": "agent", "role": role, "reads": ["messages"]});
    let (status, refused) = post_as(
        &lab,
        "api/v1/credentials",
        ANA_TOKEN,
        ask("viewer", "above-her"),
    )
    .await;
    assert_eq!(status, 403, "{refused}");
    let (status, issued) = post_as(
        &lab,
        "api/v1/credentials",
        ANA_TOKEN,
        ask("member", "ana-agent"),
    )
    .await;
    assert_eq!(status, 201, "{issued}");
    let issued: Value = serde_json::from_str(&issued).unwrap();
    let agent = issued["token"].as_str().unwrap();
    let agent_id = issued["credential"]["id"].as_str().unwrap();

    // It reads her messages, over the API and MCP.
    let (status, inbox) = get_as(&lab, "api/v1/messages", agent).await;
    assert_eq!(status, 200, "{inbox}");
    assert!(inbox.contains("Family"), "{inbox}");
    let (status, read) = get_as(&lab, &thread, agent).await;
    assert_eq!(status, 200, "{read}");
    assert!(read.contains(SECRET), "{read}");
    let conversation = json!({"inbox": "ana-matrix", "conversation": FAMILY});
    let answer = tool(&lab, agent, "messages_thread", conversation).await;
    assert!(answer.contains(SECRET), "{answer}");
    let answer = tool(&lab, agent, "messages", json!({})).await;
    assert!(answer.contains("Family"), "{answer}");

    // Nothing else of hers, and nothing of anyone else.
    for path in [
        "api/v1/study".to_string(),
        format!("api/v1/study/decks/{deck_id}/cards"),
    ] {
        let (_, body) = get_as(&lab, &path, agent).await;
        assert!(
            !body.contains(ANA_CARD) && !body.contains("Operator deck"),
            "{path}: {body}"
        );
    }
    let answer = tool(&lab, agent, "study_due", json!({"deck": deck_id})).await;
    assert!(answer.contains("not shown to a member"), "{answer}");
    for path in ["api/v1/inventory", "api/v1/audit", "context.md"] {
        assert_eq!(get_as(&lab, path, agent).await.0, 403, "{path}");
    }
    let (status, _) = post_as(
        &lab,
        "api/v1/credentials",
        agent,
        ask("member", "second-hand"),
    )
    .await;
    assert_eq!(status, 403);

    // She sees and revokes hers alone, and bo not even that.
    let (status, hers) = get_as(&lab, "api/v1/credentials", ANA_TOKEN).await;
    assert_eq!(status, 200, "{hers}");
    assert!(hers.contains("ana-agent"), "{hers}");
    assert!(
        !hers.contains("helper") && !hers.contains("scribe"),
        "{hers}"
    );
    let (status, his) = get_as(&lab, "api/v1/credentials", BO_TOKEN).await;
    assert_eq!(status, 200, "{his}");
    assert!(!his.contains("ana-agent"), "{his}");
    for (who, id) in [
        (ANA_TOKEN, helper.credential.id.as_str()),
        (BO_TOKEN, agent_id),
    ] {
        let path = format!("api/v1/credentials/{id}");
        let (status, body) = call(&lab, reqwest::Method::DELETE, &path, who, None).await;
        assert_eq!(status, 404, "{body}");
    }
    assert_eq!(get_as(&lab, "api/v1/whoami", agent).await.0, 200);

    // Removing her ends it.
    let (_, settings) = get_as(&lab, "api/v1/settings", support::OPERATOR_TOKEN).await;
    let version = serde_json::from_str::<Value>(&settings).unwrap()["version"]
        .as_u64()
        .unwrap();
    let (status, removed) = post_as(
        &lab,
        "api/v1/actions/people_remove",
        support::OPERATOR_TOKEN,
        json!({"arguments": {"name": "ana", "version": version}}),
    )
    .await;
    assert_eq!(status, 200, "{removed}");
    assert_eq!(get_as(&lab, "api/v1/whoami", agent).await.0, 401);
    let (_, left) = get_as(&lab, "api/v1/credentials", support::OPERATOR_TOKEN).await;
    assert!(!left.contains("ana-agent"), "{left}");

    // Nothing of ana's reached the audit log or the server's log.
    for event in lab.audit().await {
        let text = serde_json::to_string(&event).unwrap();
        assert!(!text.contains(SECRET) && !text.contains(ANA_CARD), "{text}");
    }
    assert!(!lab.server_log().contains(SECRET));
}
