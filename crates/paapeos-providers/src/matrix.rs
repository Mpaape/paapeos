//! A person's inbox on a Matrix homeserver, through the Client-Server API
//! (specification v1.19, `spec.matrix.org/v1.19/client-server-api`), with
//! the person's access token sent as `Authorization: Bearer`.
//!
//! | What | Call |
//! |---|---|
//! | The conversations | `GET /_matrix/client/v3/sync?timeout=..&use_state_after=true&filter=...`, the state as it is now and an inline filter that keeps one timeline event per room and the state events `m.room.name`, `m.room.canonical_alias` and `m.room.encryption`; `unread_notifications` gives what is unread |
//! | One conversation | `GET /_matrix/client/v3/rooms/{roomId}/messages?dir=b&limit=..`, `GET .../state/m.room.encryption` and `.../state/m.room.name` (404: none), `GET /_matrix/client/v3/account/whoami`; for a room without a name, `.../state/m.room.canonical_alias` and `.../joined_members` |
//! | Mark read | `POST /_matrix/client/v3/rooms/{roomId}/read_markers` with `m.fully_read` and `m.read` |
//! | Reply | `PUT /_matrix/client/v3/rooms/{roomId}/send/m.room.message/{txnId}` with `msgtype` `m.text` |
//!
//! paapeOS does not implement end-to-end encryption: an `m.room.encrypted`
//! event is listed as encrypted, never shown, and the use case refuses to
//! reply in an encrypted room. No error of this adapter quotes a message.

use crate::http::{base, json_capped, secret, status_error};
use async_trait::async_trait;
use paapeos_core::messages::{
    Conversation, Inbox, InboxProvider, Message, MessageKind, Thread, THREAD_MAX,
};
use paapeos_core::model::time;
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::{Client, Method, RequestBuilder};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const PROVIDER: &str = "matrix";
/// The largest answer read.
const MAX_BODY: usize = 8 * 1024 * 1024;
/// The most conversations listed.
pub const MAX_CONVERSATIONS: usize = 200;
/// The most characters of a message's text kept.
pub const TEXT_MAX: usize = 4000;

/// How many people name a room that has no name: as many as the summary of
/// a sync gives.
const HEROES: usize = 5;

/// The filter of the inbox's sync: one timeline event per room, the state
/// that names a room and says whether it is encrypted, nothing else.
pub const SYNC_FILTER: &str = r#"{"presence":{"not_types":["*"]},"account_data":{"not_types":["*"]},"room":{"timeline":{"limit":1,"types":["m.room.message","m.room.encrypted"]},"state":{"types":["m.room.name","m.room.canonical_alias","m.room.encryption"],"lazy_load_members":true},"ephemeral":{"not_types":["*"]},"account_data":{"not_types":["*"]}}}"#;

/// One person's inbox on a homeserver.
pub struct Matrix {
    client: Client,
    url: String,
    id: String,
    name: String,
    person: String,
    token_file: PathBuf,
    sent: AtomicU64,
    asked: AtomicU64,
}

impl Matrix {
    /// The inbox of `person` on the homeserver at `url`, asked with the
    /// access token in `token_file`; `id` is its service's.
    #[must_use]
    pub fn new(
        client: Client,
        url: &str,
        id: &str,
        name: Option<&str>,
        person: &str,
        token_file: PathBuf,
    ) -> Matrix {
        Matrix {
            client,
            url: base(url),
            id: id.to_string(),
            name: name.unwrap_or("Messages").to_string(),
            person: person.to_string(),
            token_file,
            sent: AtomicU64::new(0),
            // Not from zero, so that a restart does not repeat the last ones.
            asked: AtomicU64::new(time::now_unix()),
        }
    }

    async fn request(&self, method: Method, path: &str) -> ProviderResult<RequestBuilder> {
        let token = secret(&self.token_file, "access token").await?;
        Ok(self
            .client
            .request(method, format!("{}/_matrix/client/v3{path}", self.url))
            .bearer_auth(token))
    }

    async fn get(&self, path: &str) -> ProviderResult<Value> {
        json_capped(self.request(Method::GET, path).await?, PROVIDER, MAX_BODY).await
    }

    /// A state event's content, or `None` when the room has none (404).
    async fn state(&self, room: &str, kind: &str) -> ProviderResult<Option<Value>> {
        match self
            .get(&format!("/rooms/{}/state/{kind}", encode(room)))
            .await
        {
            Ok(value) => Ok(Some(value)),
            Err(ProviderError::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// What to call a room that has no name, as [`room_name`] does: its
    /// alias, then the other people in it, then its id.
    async fn unnamed(&self, room: &str, me: Option<&str>) -> String {
        let alias = self.state(room, "m.room.canonical_alias").await;
        if let Some(alias) = alias.ok().flatten().and_then(|content| {
            let alias = content.get("alias")?.as_str()?;
            (!alias.trim().is_empty()).then(|| alias.to_string())
        }) {
            return alias;
        }
        let path = format!("/rooms/{}/joined_members", encode(room));
        let members = self.get(&path).await.unwrap_or_default();
        others(&members, me).unwrap_or_else(|| room.to_string())
    }
}

/// The first people of `GET .../joined_members` who are not `me`.
fn others(members: &Value, me: Option<&str>) -> Option<String> {
    let me = me?;
    let mut names: Vec<&str> = members
        .get("joined")?
        .as_object()?
        .keys()
        .map(String::as_str)
        .filter(|name| *name != me)
        .collect();
    names.sort_unstable();
    names.truncate(HEROES);
    (!names.is_empty()).then(|| names.join(", "))
}

/// `text` with every byte that is not unreserved (RFC 3986) escaped, for one
/// segment of a path.
#[must_use]
pub fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn cut(text: &str) -> String {
    text.chars().take(TEXT_MAX).collect()
}

/// Reads one room event into a message.
#[must_use]
pub fn parse_message(event: &Value, me: Option<&str>) -> Option<Message> {
    let kind = event.get("type")?.as_str()?;
    let id = event.get("event_id")?.as_str()?.to_string();
    let sender = event
        .get("sender")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let at = event
        .get("origin_server_ts")
        .and_then(Value::as_u64)
        .map(|ms| time::rfc3339(ms / 1000));
    let (kind, text) = match kind {
        "m.room.encrypted" => (MessageKind::Encrypted, None),
        "m.room.message" => {
            let content = event.get("content")?;
            match (
                content.get("msgtype").and_then(Value::as_str),
                content.get("body").and_then(Value::as_str),
            ) {
                (Some("m.text" | "m.notice" | "m.emote"), Some(body)) => {
                    (MessageKind::Text, Some(cut(body)))
                }
                // A redacted message has no content left.
                (None, None) => return None,
                _ => (MessageKind::Other, None),
            }
        }
        _ => return None,
    };
    Some(Message {
        own: me.is_some_and(|me| me == sender),
        id,
        sender,
        at,
        kind,
        text,
    })
}

/// The name of a room from its state and summary: `m.room.name`, then
/// `m.room.canonical_alias`, then its heroes, then its id.
fn room_name(id: &str, state: &[Value], summary: Option<&Value>) -> String {
    let content = |kind: &str, key: &str| {
        state
            .iter()
            .filter(|event| event.get("type").and_then(Value::as_str) == Some(kind))
            .find_map(|event| event.pointer(&format!("/content/{key}"))?.as_str())
            .filter(|name| !name.trim().is_empty())
            .map(str::to_string)
    };
    content("m.room.name", "name")
        .or_else(|| content("m.room.canonical_alias", "alias"))
        .or_else(|| {
            let heroes: Vec<&str> = summary?
                .get("m.heroes")?
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .collect();
            (!heroes.is_empty()).then(|| heroes.join(", "))
        })
        .unwrap_or_else(|| id.to_string())
}

/// Reads the answer of the inbox's sync.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when it has no `rooms` (or `next_batch`).
pub fn parse_sync(body: &Value, me: Option<&str>) -> ProviderResult<Inbox> {
    if body.get("next_batch").is_none() {
        return Err(ProviderError::Invalid(format!(
            "{PROVIDER}: unexpected response, no next_batch"
        )));
    }
    let empty = serde_json::Map::new();
    let joined = body
        .pointer("/rooms/join")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let mut conversations: Vec<(u64, Conversation)> = joined
        .iter()
        .map(|(id, room)| {
            let events = |pointer: &str| {
                room.pointer(pointer)
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
            };
            let timeline = events("/timeline/events");
            // State may come in `state` or, as it changes, in the timeline.
            let state: Vec<Value> = events("/state/events")
                .into_iter()
                .chain(timeline.iter().cloned())
                .chain(events("/state_after/events"))
                .collect();
            let encrypted = state.iter().any(|event| {
                event.get("type").and_then(Value::as_str) == Some("m.room.encryption")
            });
            let last = timeline
                .iter()
                .rev()
                .find_map(|event| parse_message(event, me));
            let ts = timeline
                .iter()
                .filter_map(|event| event.get("origin_server_ts")?.as_u64())
                .max()
                .unwrap_or(0);
            let count = |key: &str| {
                room.pointer(&format!("/unread_notifications/{key}"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
            };
            (
                ts,
                Conversation {
                    name: room_name(id, &state, room.get("summary")),
                    id: id.clone(),
                    unread: count("notification_count"),
                    mentions: count("highlight_count"),
                    encrypted,
                    last,
                },
            )
        })
        .collect();
    conversations.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    conversations.truncate(MAX_CONVERSATIONS);
    Ok(Inbox {
        conversations: conversations.into_iter().map(|(_, c)| c).collect(),
    })
}

#[async_trait]
impl InboxProvider for Matrix {
    fn id(&self) -> String {
        self.id.clone()
    }

    fn name(&self) -> String {
        self.name.clone()
    }

    fn person(&self) -> String {
        self.person.clone()
    }

    async fn inbox(&self) -> ProviderResult<Inbox> {
        // Without `use_state_after` (specification v1.16) the state is a mix
        // of the one before and after the last message: a room renamed since
        // may come with its old name.
        // Synapse keeps the answer of a sync for two minutes and gives it
        // again to the same request, so each one differs: by its timeout, in
        // milliseconds, which a sync from the beginning does not wait for.
        let timeout = self.asked.fetch_add(1, Ordering::Relaxed) % 1000;
        let path = format!(
            "/sync?timeout={timeout}&use_state_after=true&filter={}",
            encode(SYNC_FILTER)
        );
        let (sync, me) = futures::join!(self.get(&path), self.get("/account/whoami"),);
        let me = me.ok();
        parse_sync(
            &sync?,
            me.as_ref()
                .and_then(|me| me.get("user_id"))
                .and_then(Value::as_str),
        )
    }

    async fn thread(&self, conversation: &str) -> ProviderResult<Thread> {
        let room = encode(conversation);
        let filter = encode(r#"{"types":["m.room.message","m.room.encrypted"]}"#);
        let path = format!("/rooms/{room}/messages?dir=b&limit={THREAD_MAX}&filter={filter}");
        let (page, encryption, name, me) = futures::join!(
            self.get(&path),
            self.state(conversation, "m.room.encryption"),
            self.state(conversation, "m.room.name"),
            self.get("/account/whoami"),
        );
        let page = page?;
        let encrypted = encryption?.is_some();
        let me = me.ok();
        let me = me
            .as_ref()
            .and_then(|me| me.get("user_id"))
            .and_then(Value::as_str);
        let chunk = page.get("chunk").and_then(Value::as_array).ok_or_else(|| {
            ProviderError::Invalid(format!("{PROVIDER}: unexpected response, no chunk"))
        })?;
        // `dir=b` gives the newest first.
        let mut messages: Vec<Message> = chunk
            .iter()
            .filter_map(|event| parse_message(event, me))
            .collect();
        messages.reverse();
        // In an encrypted room only the newest message's id is kept, to mark
        // it read; nothing it says.
        let last = messages.last().cloned().map(|last| {
            if encrypted {
                Message {
                    kind: MessageKind::Encrypted,
                    text: None,
                    ..last
                }
            } else {
                last
            }
        });
        if encrypted {
            messages.clear();
        }
        let name = name
            .ok()
            .flatten()
            .and_then(|content| content.get("name")?.as_str().map(str::to_string))
            .filter(|name| !name.trim().is_empty());
        let name = match name {
            Some(name) => name,
            None => self.unnamed(conversation, me).await,
        };
        Ok(Thread {
            conversation: Conversation {
                id: conversation.to_string(),
                name,
                unread: 0,
                mentions: 0,
                encrypted,
                last,
            },
            messages,
        })
    }

    async fn mark_read(&self, conversation: &str, message: &str) -> ProviderResult<()> {
        let response = self
            .request(
                Method::POST,
                &format!("/rooms/{}/read_markers", encode(conversation)),
            )
            .await?
            .json(&json!({ "m.fully_read": message, "m.read": message }))
            .send()
            .await
            .map_err(|_| ProviderError::Unreachable(format!("{PROVIDER}: request failed")))?;
        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(status_error(PROVIDER, status))
        }
    }

    async fn reply(&self, conversation: &str, text: &str) -> ProviderResult<String> {
        // A transaction id unique to this process: a retry of the same
        // request is not sent twice by the server.
        let txn = format!(
            "paapeos.{}.{}",
            time::now_unix(),
            self.sent.fetch_add(1, Ordering::SeqCst)
        );
        let request = self
            .request(
                Method::PUT,
                &format!(
                    "/rooms/{}/send/m.room.message/{}",
                    encode(conversation),
                    encode(&txn)
                ),
            )
            .await?
            .json(&json!({ "msgtype": "m.text", "body": text }));
        let answer = json_capped(request, PROVIDER, 64 * 1024).await?;
        answer
            .get("event_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| {
                ProviderError::Invalid(format!("{PROVIDER}: unexpected response, no event_id"))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sync() -> Value {
        json!({
            "next_batch": "s1",
            "rooms": {"join": {
                "!family:example.org": {
                    "state": {"events": [
                        {"type": "m.room.name", "state_key": "", "content": {"name": "Family"}}
                    ]},
                    "timeline": {"events": [
                        {"type": "m.room.message", "event_id": "$2", "sender": "@ana:example.org",
                         "origin_server_ts": 1_800_000_100_000_u64,
                         "content": {"msgtype": "m.text", "body": "Dinner at 8?"}}
                    ]},
                    "unread_notifications": {"notification_count": 3, "highlight_count": 1}
                },
                "!secret:example.org": {
                    "state": {"events": [
                        {"type": "m.room.encryption", "state_key": "", "content": {"algorithm": "m.megolm.v1.aes-sha2"}}
                    ]},
                    "timeline": {"events": [
                        {"type": "m.room.encrypted", "event_id": "$9", "sender": "@bo:example.org",
                         "origin_server_ts": 1_800_000_000_000_u64, "content": {"ciphertext": "x"}}
                    ]},
                    "summary": {"m.heroes": ["@bo:example.org"]},
                    "unread_notifications": {"notification_count": 1}
                }
            }}
        })
    }

    #[test]
    fn reads_conversations_newest_first() {
        let inbox = parse_sync(&sync(), Some("@me:example.org")).unwrap();
        assert_eq!(inbox.conversations.len(), 2);
        let family = &inbox.conversations[0];
        assert_eq!(family.name, "Family");
        assert_eq!((family.unread, family.mentions), (3, 1));
        assert!(!family.encrypted);
        let last = family.last.as_ref().unwrap();
        assert_eq!(last.text.as_deref(), Some("Dinner at 8?"));
        assert!(!last.own);
        let secret = &inbox.conversations[1];
        assert!(secret.encrypted);
        assert_eq!(secret.name, "@bo:example.org");
        let last = secret.last.as_ref().unwrap();
        assert_eq!(
            (last.kind, last.text.as_ref()),
            (MessageKind::Encrypted, None)
        );
        assert_eq!(inbox.unread(), 4);
        assert!(parse_sync(&json!({"errcode": "M_UNKNOWN"}), None).is_err());
    }

    /// What Synapse 1.167.1 answered (`.github/live/house/matrix.sh`).
    fn real(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn reads_what_a_real_server_answers() {
        let sync = real(include_str!("../tests/fixtures/matrix/sync.json"));
        let inbox = parse_sync(&sync, Some("@ana:example.org")).unwrap();
        let seen: Vec<(&str, u64, u64, bool)> = inbox
            .conversations
            .iter()
            .map(|c| (c.name.as_str(), c.unread, c.mentions, c.encrypted))
            .collect();
        assert_eq!(
            seen,
            [
                ("Family", 2, 1, false),
                ("@bo:example.org", 1, 0, true),
                // Renamed and encrypted after its last message.
                ("New name", 1, 0, true),
            ]
        );
    }

    #[test]
    fn a_room_without_a_name_is_called_after_the_others_in_it() {
        let members = real(include_str!("../tests/fixtures/matrix/joined-members.json"));
        let name = others(&members, Some("@ana:example.org"));
        assert_eq!(name.as_deref(), Some("@bo:example.org"));
        assert_eq!(others(&members, None), None);
        assert_eq!(
            others(&json!({"joined": {"@me:x": {}}}), Some("@me:x")),
            None
        );
    }

    #[tokio::test]
    async fn no_two_syncs_are_the_same_request() {
        use axum::extract::RawQuery;
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        let app = axum::Router::new().route(
            "/_matrix/client/v3/sync",
            axum::routing::get(move |RawQuery(query): RawQuery| async move {
                log.lock().unwrap().push(query.unwrap());
                axum::Json(sync())
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let token = std::env::temp_dir().join(format!("paapeos-matrix-{}", std::process::id()));
        std::fs::write(&token, "token").unwrap();
        let matrix = Matrix::new(Client::new(), &url, "chat", None, "ana", token.clone());
        for _ in 0..2 {
            matrix.inbox().await.unwrap();
        }
        std::fs::remove_file(token).ok();
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_ne!(seen[0], seen[1]);
        assert!(seen.iter().all(|q| q.contains("use_state_after=true")));
    }

    #[test]
    fn room_ids_are_escaped_in_paths() {
        assert_eq!(encode("!a:example.org"), "%21a%3Aexample.org");
        assert_eq!(encode("../x"), "..%2Fx");
    }

    #[test]
    fn other_messages_carry_no_text() {
        let image = json!({"type": "m.room.message", "event_id": "$3", "sender": "@me:x",
            "content": {"msgtype": "m.image", "body": "photo.jpg"}});
        let message = parse_message(&image, Some("@me:x")).unwrap();
        assert_eq!(message.kind, MessageKind::Other);
        assert!(message.text.is_none() && message.own);
        let redacted =
            json!({"type": "m.room.message", "event_id": "$4", "sender": "@me:x", "content": {}});
        assert!(parse_message(&redacted, None).is_none());
    }
}
