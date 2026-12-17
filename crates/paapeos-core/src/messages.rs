//! A person's messages: conversations, what is unread, reading and
//! replying (ADR 26).
//!
//! This is an **inbox**, the person's own, and has nothing to do with the
//! outbound communications layer of ADR 18. An inbox belongs to exactly one
//! person, named in its service's `options.person`; the use case shows it
//! only to a caller with that name, operators included, and never puts what
//! a message says in the context for agents, the event bus, the logs or the
//! audit log.
//!
//! A conversation whose messages are end-to-end encrypted is listed as
//! such; paapeOS does not decrypt, so its messages are not shown and a
//! reply to it is refused.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::messages::{is_conversation_id, clean_reply};
//!
//! assert!(is_conversation_id("!abc123:example.org"));
//! assert!(!is_conversation_id("../etc"));
//! assert_eq!(clean_reply("  hello\n"), Ok("hello".to_string()));
//! assert!(clean_reply("").is_err());
//! ```

use crate::ports::ProviderResult;
use crate::Section;
use serde::{Deserialize, Serialize};

/// The longest reply paapeOS sends, in characters.
pub const REPLY_MAX: usize = 4000;
/// The longest conversation id accepted, in bytes.
pub const CONVERSATION_ID_MAX: usize = 255;
/// How many messages of a conversation are read at most.
pub const THREAD_MAX: usize = 50;

/// What a message holds, as far as paapeOS can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MessageKind {
    /// Text, shown.
    Text,
    /// End-to-end encrypted: paapeOS cannot read it.
    Encrypted,
    /// Something paapeOS does not show (an image, a file, a call).
    Other,
    /// A kind this build does not know.
    #[serde(other)]
    Unknown,
}

/// One message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    /// Its id in the conversation.
    pub id: String,
    /// Who sent it, as the server names them.
    pub sender: String,
    /// When, as an RFC 3339 timestamp in UTC.
    pub at: Option<String>,
    /// What it holds.
    pub kind: MessageKind,
    /// Its text, for [`MessageKind::Text`] only.
    pub text: Option<String>,
    /// Whether the inbox's own person sent it.
    pub own: bool,
}

/// One conversation of an inbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conversation {
    /// Its id, as the server knows it.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// Messages not read yet.
    pub unread: u64,
    /// Of those, the ones that mention the person.
    pub mentions: u64,
    /// Whether its messages are end-to-end encrypted, which paapeOS cannot
    /// read.
    pub encrypted: bool,
    /// The newest message, when there is one.
    pub last: Option<Message>,
}

/// An inbox: its conversations, most recent first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inbox {
    /// The conversations.
    pub conversations: Vec<Conversation>,
}

impl Inbox {
    /// Messages not read yet, in every conversation.
    #[must_use]
    pub fn unread(&self) -> u64 {
        self.conversations.iter().map(|c| c.unread).sum()
    }
}

/// One conversation with its newest messages, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thread {
    /// The conversation.
    pub conversation: Conversation,
    /// Its newest messages, oldest first; empty when it is encrypted.
    pub messages: Vec<Message>,
}

/// A person's inbox on a messaging server. Every call is made with the
/// person's own credential; the use case decides who may make it.
#[crate::async_trait]
pub trait InboxProvider: Send + Sync {
    /// The id of the service it was built from: how routes name it.
    fn id(&self) -> String;

    /// The name people read.
    fn name(&self) -> String;

    /// The name of the person it belongs to.
    fn person(&self) -> String;

    /// The conversations, most recent first.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`](crate::ports::ProviderError); its message never
    /// holds what a message says.
    async fn inbox(&self) -> ProviderResult<Inbox>;

    /// One conversation and its newest messages.
    ///
    /// # Errors
    ///
    /// As [`inbox`](Self::inbox); `NotFound` for a conversation the person
    /// is not in.
    async fn thread(&self, conversation: &str) -> ProviderResult<Thread>;

    /// Marks the conversation read up to its message `message`.
    ///
    /// # Errors
    ///
    /// As [`inbox`](Self::inbox).
    async fn mark_read(&self, conversation: &str, message: &str) -> ProviderResult<()>;

    /// Sends `text` to the conversation, as the person. Returns the new
    /// message's id.
    ///
    /// # Errors
    ///
    /// As [`inbox`](Self::inbox).
    async fn reply(&self, conversation: &str, text: &str) -> ProviderResult<String>;
}

/// Whether `id` can name a conversation: printable ASCII without spaces,
/// `/`, `?` or `#`, from 2 to [`CONVERSATION_ID_MAX`] bytes, as Matrix room
/// ids (`!opaque:server`) are.
#[must_use]
pub fn is_conversation_id(id: &str) -> bool {
    (2..=CONVERSATION_ID_MAX).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'/' | b'?' | b'#' | b'\\'))
        && !id.contains("..")
}

/// A reply as it will be sent: trimmed, not empty, at most
/// [`REPLY_MAX`] characters, no control characters but new lines and tabs.
///
/// # Errors
///
/// A sentence that says which rule it broke.
pub fn clean_reply(text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("a reply needs some text".to_string());
    }
    if text.chars().count() > REPLY_MAX {
        return Err(format!("a reply is at most {REPLY_MAX} characters"));
    }
    if text
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err("a reply has no control characters".to_string());
    }
    Ok(text.to_string())
}

/// One inbox of the caller, in `GET /api/v1/messages`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InboxEntry {
    /// The inbox's id: its service's.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// Its conversations, or why they could not be read.
    pub inbox: Section<Inbox>,
}

/// `GET /api/v1/messages`: the caller's own inboxes, and nobody else's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MessagesView {
    /// Who they belong to; `None` when the caller has no name, and then
    /// there are none.
    pub person: Option<String>,
    /// The caller's inboxes, in configuration order.
    pub inboxes: Vec<InboxEntry>,
}

/// `POST /api/v1/messages/{inbox}/reply`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplyRequest {
    /// The conversation.
    pub conversation: String,
    /// What to send.
    pub text: String,
}

/// `POST /api/v1/messages/{inbox}/read`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadRequest {
    /// The conversation.
    pub conversation: String,
    /// The newest message read; the conversation's newest when absent.
    #[serde(default)]
    pub message: Option<String>,
}

/// What a reply came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replied {
    /// The new message's id.
    pub message: String,
}

/// Why the messages' use cases refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MessagesRefusalKind {
    /// The caller has no name, so no inbox.
    Anonymous,
    /// No inbox of the caller has that id (whether it exists for someone
    /// else is not said).
    NotFound,
    /// The request is not valid.
    Invalid,
    /// The conversation is end-to-end encrypted, which paapeOS cannot
    /// write to.
    Encrypted,
    /// Too many replies in a short time.
    TooMany,
    /// The messaging server failed.
    Failed,
    /// A kind this build does not know.
    #[serde(other)]
    Unknown,
}

/// A refusal of the messages' use cases: `{"error", "kind", "message"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessagesRefusal {
    /// Always `true`, so a client tells a refusal from an answer.
    pub error: bool,
    /// Why.
    pub kind: MessagesRefusalKind,
    /// A sentence for people; it never quotes a message.
    pub message: String,
}

impl MessagesRefusal {
    /// A refusal of `kind`.
    #[must_use]
    pub fn new(kind: MessagesRefusalKind, message: impl Into<String>) -> MessagesRefusal {
        MessagesRefusal {
            error: true,
            kind,
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_ids_are_bounded() {
        assert!(is_conversation_id("!room:example.org"));
        assert!(!is_conversation_id("!room/../../x:example.org"));
        assert!(!is_conversation_id("!room x:example.org"));
        assert!(!is_conversation_id(&"!".repeat(300)));
    }

    #[test]
    fn replies_are_cleaned() {
        assert_eq!(clean_reply(" a\nb "), Ok("a\nb".into()));
        assert!(clean_reply("a\u{7}").is_err());
        assert!(clean_reply(&"x".repeat(REPLY_MAX + 1)).is_err());
    }
}
