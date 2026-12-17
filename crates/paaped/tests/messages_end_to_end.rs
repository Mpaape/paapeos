//! A person's messages end to end (ADR 26): the real `paaped` binary reads
//! a Matrix homeserver served by this test through the real adapter. The
//! inbox's person reads it, replies and marks read; an operator, who may
//! do everything else, sees none of it: not in the API, not in MCP, not in
//! the section, not in the context for agents, the audit log, the event log
//! or the server's log. An encrypted room is said to be encrypted and is
//! not answered.

mod support;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use paapeos_core::messages::{MessageKind, ReadRequest, ReplyRequest};
use paapeos_core::Section;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use support::{toml_string, Lab, LabOptions, TempDir};

const MATRIX_TOKEN: &str = "syt_a_matrix_access_token_for_the_test";
/// What a message says, which must never leave the person's own answers.
const SECRET: &str = "the spare key is under the blue pot";
const FAMILY: &str = "!family:example.org";
const LOCKED: &str = "!locked:example.org";

/// The HTTP status of a refusal.
fn status(error: &paapeos_client::ClientError) -> Option<u16> {
    match error {
        paapeos_client::ClientError::Status { status, .. } => Some(*status),
        _ => None,
    }
}

#[derive(Default)]
struct Homeserver {
    sent: Mutex<Vec<(String, Value)>>,
    read: Mutex<Vec<(String, Value)>>,
}

fn authorized(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        == Some(&format!("Bearer {MATRIX_TOKEN}"))
}

fn forbidden() -> (StatusCode, Json<Value>) {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({"errcode": "M_UNKNOWN_TOKEN", "error": "Unknown access token"})),
    )
}

fn text_event(id: &str, sender: &str, body: &str) -> Value {
    json!({"type": "m.room.message", "event_id": id, "sender": sender,
           "origin_server_ts": 1_800_000_000_000_u64,
           "content": {"msgtype": "m.text", "body": body}})
}

async fn sync(headers: HeaderMap) -> impl IntoResponse {
    if !authorized(&headers) {
        return forbidden();
    }
    (
        StatusCode::OK,
        Json(json!({
            "next_batch": "s72595_4483_1934",
            "rooms": {"join": {
                FAMILY: {
                    "state": {"events": [
                        {"type": "m.room.name", "state_key": "", "content": {"name": "Family"}}
                    ]},
                    "timeline": {"events": [text_event("$1", "@ana:example.org", SECRET)]},
                    "unread_notifications": {"notification_count": 2, "highlight_count": 0}
                },
                LOCKED: {
                    "state": {"events": [
                        {"type": "m.room.encryption", "state_key": "",
                         "content": {"algorithm": "m.megolm.v1.aes-sha2"}}
                    ]},
                    "timeline": {"events": [
                        {"type": "m.room.encrypted", "event_id": "$9", "sender": "@bo:example.org",
                         "origin_server_ts": 1_799_000_000_000_u64, "content": {"ciphertext": "AwgA"}}
                    ]},
                    "summary": {"m.heroes": ["@bo:example.org"]},
                    "unread_notifications": {"notification_count": 1}
                }
            }}
        })),
    )
}

async fn whoami(headers: HeaderMap) -> impl IntoResponse {
    if !authorized(&headers) {
        return forbidden();
    }
    (
        StatusCode::OK,
        Json(json!({"user_id": "@viewer:example.org"})),
    )
}

async fn messages(headers: HeaderMap, Path(room): Path<String>) -> impl IntoResponse {
    if !authorized(&headers) {
        return forbidden();
    }
    let chunk = if room == FAMILY {
        vec![
            text_event("$2", "@viewer:example.org", "On my way"),
            text_event("$1", "@ana:example.org", SECRET),
        ]
    } else {
        vec![
            json!({"type": "m.room.encrypted", "event_id": "$9", "sender": "@bo:example.org",
                    "content": {"ciphertext": "AwgA"}}),
        ]
    };
    (
        StatusCode::OK,
        Json(json!({"chunk": chunk, "start": "t1", "end": "t0"})),
    )
}

async fn state(
    headers: HeaderMap,
    Path((room, kind)): Path<(String, String)>,
) -> impl IntoResponse {
    if !authorized(&headers) {
        return forbidden();
    }
    match (room.as_str(), kind.as_str()) {
        (LOCKED, "m.room.encryption") => (
            StatusCode::OK,
            Json(json!({"algorithm": "m.megolm.v1.aes-sha2"})),
        ),
        (FAMILY, "m.room.name") => (StatusCode::OK, Json(json!({"name": "Family"}))),
        _ => (
            StatusCode::NOT_FOUND,
            Json(json!({"errcode": "M_NOT_FOUND", "error": "Event not found."})),
        ),
    }
}

async fn read_markers(
    State(server): State<Arc<Homeserver>>,
    headers: HeaderMap,
    Path(room): Path<String>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if !authorized(&headers) {
        return forbidden();
    }
    server.read.lock().unwrap().push((room, body));
    (StatusCode::OK, Json(json!({})))
}

async fn send(
    State(server): State<Arc<Homeserver>>,
    headers: HeaderMap,
    Path((room, _kind, _txn)): Path<(String, String, String)>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if !authorized(&headers) {
        return forbidden();
    }
    server.sent.lock().unwrap().push((room, body));
    (StatusCode::OK, Json(json!({"event_id": "$sent"})))
}

async fn homeserver() -> (Arc<Homeserver>, u16) {
    let server = Arc::new(Homeserver::default());
    let app = Router::new()
        .route("/_matrix/client/v3/sync", get(sync))
        .route("/_matrix/client/v3/account/whoami", get(whoami))
        .route("/_matrix/client/v3/rooms/{room}/messages", get(messages))
        .route("/_matrix/client/v3/rooms/{room}/state/{kind}", get(state))
        .route(
            "/_matrix/client/v3/rooms/{room}/read_markers",
            post(read_markers),
        )
        .route(
            "/_matrix/client/v3/rooms/{room}/send/{kind}/{txn}",
            put(send),
        )
        .with_state(server.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (server, port)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_person_reads_their_messages() {
    let secrets = TempDir::new("messages-secrets");
    let token = secrets.path().join("matrix-token");
    std::fs::write(&token, format!("{MATRIX_TOKEN}\n")).unwrap();
    let (server, port) = homeserver().await;
    let extra = format!(
        r#"
[[services]]
id = "viewer-matrix"
adapter = "matrix"
url = "http://127.0.0.1:{port}"
token_file = {token}
[services.options]
person = "viewer"

[[sections]]
id = "messages"
icon = "chat"
order = 16
names = {{ en = "Messages", es = "Mensajes", pt = "Mensagens" }}
"#,
        token = toml_string(&token.display().to_string()),
    );
    let lab = Lab::start_with(
        "messages",
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await;

    // The person reads their inbox.
    let mine = lab.viewer.messages().await.unwrap();
    assert_eq!(mine.person.as_deref(), Some("viewer"));
    let Section::Ready(inbox) = &mine.inboxes[0].inbox else {
        panic!("the inbox reads: {mine:?}\n{}", lab.server_log());
    };
    assert_eq!(inbox.conversations.len(), 2);
    let family = &inbox.conversations[0];
    assert_eq!(family.name, "Family");
    assert_eq!(family.last.as_ref().unwrap().text.as_deref(), Some(SECRET));
    assert!(inbox.conversations[1].encrypted);
    let thread = lab
        .viewer
        .conversation("viewer-matrix", FAMILY)
        .await
        .unwrap();
    assert_eq!(thread.messages.len(), 2);
    assert!(thread.messages[1].own);
    let locked = lab
        .viewer
        .conversation("viewer-matrix", LOCKED)
        .await
        .unwrap();
    assert!(locked.conversation.encrypted && locked.messages.is_empty());
    assert_eq!(
        locked
            .conversation
            .last
            .as_ref()
            .map(|m| (m.kind, m.text.clone())),
        Some((MessageKind::Encrypted, None))
    );

    // The person replies and marks read; an encrypted room is not answered.
    lab.viewer
        .reply_in(
            "viewer-matrix",
            &ReplyRequest {
                conversation: FAMILY.into(),
                text: "Thanks!".into(),
            },
        )
        .await
        .unwrap();
    let refused = lab
        .viewer
        .reply_in(
            "viewer-matrix",
            &ReplyRequest {
                conversation: LOCKED.into(),
                text: "hello".into(),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(status(&refused), Some(409), "{refused}");
    lab.viewer
        .mark_conversation_read(
            "viewer-matrix",
            &ReadRequest {
                conversation: LOCKED.into(),
                message: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        server.sent.lock().unwrap().clone(),
        [(
            FAMILY.to_string(),
            json!({"msgtype": "m.text", "body": "Thanks!"})
        )]
    );
    assert_eq!(
        server.read.lock().unwrap().clone(),
        [(
            LOCKED.to_string(),
            json!({"m.fully_read": "$9", "m.read": "$9"})
        )]
    );

    // An operator sees none of it, anywhere.
    let theirs = lab.operator.messages().await.unwrap();
    assert!(theirs.inboxes.is_empty());
    let hidden = lab
        .operator
        .conversation("viewer-matrix", FAMILY)
        .await
        .unwrap_err();
    assert_eq!(status(&hidden), Some(404));
    let hidden = lab
        .operator
        .reply_in(
            "viewer-matrix",
            &ReplyRequest {
                conversation: FAMILY.into(),
                text: "it's me".into(),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(status(&hidden), Some(404));
    let tool = lab.operator.call_tool("messages", json!({})).await.unwrap();
    assert!(!tool.text.contains(SECRET), "{}", tool.text);
    let tool = lab
        .operator
        .call_tool(
            "messages_thread",
            json!({"inbox": "viewer-matrix", "conversation": FAMILY}),
        )
        .await
        .unwrap();
    assert!(tool.is_error && !tool.text.contains(SECRET));
    let section = lab
        .operator
        .get_json("api/v1/sections/messages/apps")
        .await
        .unwrap();
    assert!(!section.to_string().contains(SECRET), "{section}");
    let context = lab.operator.context(true).await.unwrap();
    assert!(!context.contains(SECRET) && !context.contains("Family"));
    let events = lab.operator.get_json("api/v1/events").await.unwrap();
    assert!(!events.to_string().contains(SECRET));
    for event in lab.audit().await {
        let text = serde_json::to_string(&event).unwrap();
        assert!(
            !text.contains(SECRET) && !text.contains("Thanks") && !text.contains(FAMILY),
            "{text}"
        );
    }

    // The person's own token gets them through MCP, marked untrusted, and
    // in the section.
    let tool = lab.viewer.call_tool("messages", json!({})).await.unwrap();
    let data = tool.structured.unwrap();
    assert!(data.get("untrusted").is_some());
    assert!(data.to_string().contains(SECRET));
    let section = lab
        .viewer
        .get_json("api/v1/sections/messages/apps")
        .await
        .unwrap();
    assert!(section.to_string().contains(SECRET));

    // Nothing a message says reached the server's log.
    assert!(!lab.server_log().contains(SECRET));
}
