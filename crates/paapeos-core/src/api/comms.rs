//! The communications layer's part of the JSON API, under
//! `/api/v1/comms/...` (ADR 18).
//!
//! - **viewers** read the channels' status and the outbox, without the
//!   messages' subjects (a sign-in link's subject is nobody else's
//!   business);
//! - **operators** also send a message, send a test message through one
//!   channel, and send again a delivery that is dead or uncertain; every
//!   one of these is audited.
//!
//! When `[comms]` is off, the two lists answer `{"enabled": false}` and
//! every other route refuses with the kind `disabled`.

use crate::comms::{
    ChannelStats, Delivery, DeliveryId, Message, MessageId, MessageKind, Priority, Recipient,
};
use serde::{Deserialize, Serialize};

/// `POST /api/v1/comms/test` (operator): one message through one channel,
/// whatever the routes say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestRequest {
    /// The channel, by name.
    pub channel: String,
    /// Who gets it; the operator themself when not given.
    #[serde(default)]
    pub recipient: Option<Recipient>,
}

/// A channel a message was not given to, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    /// The channel, by name.
    pub channel: String,
    /// Why, for people.
    pub reason: String,
}

/// What sending or publishing a message did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Published {
    /// The message: the new one, or the earlier one it duplicates.
    pub message: MessageId,
    /// Its deliveries, one per channel; empty for a duplicate.
    pub deliveries: Vec<DeliveryId>,
    /// Whether an earlier message had the same recipient and key.
    pub duplicate: bool,
    /// The routed channels that cannot reach the recipient.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<Skipped>,
}

/// What an operator sees of a delivery's message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageSummary {
    /// Its kind.
    pub kind: MessageKind,
    /// Its priority.
    pub priority: Priority,
    /// Who it is for.
    pub recipient: Recipient,
    /// Its subject; only operators see it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// Who handed it over.
    pub source: String,
}

impl MessageSummary {
    /// The summary of `message` handed over by `source`, with the subject
    /// when `with_subject`.
    #[must_use]
    pub fn of(message: &Message, source: &str, with_subject: bool) -> MessageSummary {
        MessageSummary {
            kind: message.kind,
            priority: message.priority,
            recipient: message.recipient.clone(),
            subject: with_subject.then(|| message.subject.clone()),
            source: source.to_string(),
        }
    }
}

/// One delivery of the outbox, with its message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxEntry {
    /// The delivery.
    #[serde(flatten)]
    pub delivery: Delivery,
    /// Its message, when it is still kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<MessageSummary>,
}

/// `GET /api/v1/comms/outbox`: deliveries, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxList {
    /// Whether `[comms]` is on.
    pub enabled: bool,
    /// The deliveries.
    pub entries: Vec<OutboxEntry>,
    /// Pass as `before` to read the next page; absent on the last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<DeliveryId>,
}

/// `?state=&before=&limit=` of `GET /api/v1/comms/outbox`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutboxParams {
    /// Only deliveries in this state (`pending`, `dead`...).
    #[serde(default)]
    pub state: Option<String>,
    /// Only deliveries with a lower number.
    #[serde(default)]
    pub before: Option<u64>,
    /// At most this many (at most 500).
    #[serde(default)]
    pub limit: Option<usize>,
}

/// One channel's status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelStatus {
    /// Its name.
    pub name: String,
    /// Its adapter.
    pub adapter: String,
    /// Where it sends; never a secret.
    pub target: String,
    /// What its attempts did.
    #[serde(flatten)]
    pub stats: ChannelStats,
}

/// `GET /api/v1/comms/channels`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelList {
    /// Whether `[comms]` is on.
    pub enabled: bool,
    /// The channels, by name.
    pub channels: Vec<ChannelStatus>,
}

/// What a client acts on when a comms route refuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CommsRefusalKind {
    /// `[comms]` is off.
    Disabled,
    /// The caller may not do this (a viewer sending).
    Forbidden,
    /// The request is malformed or the message invalid.
    Invalid,
    /// No such channel or delivery.
    NotFound,
    /// The delivery is not in a state that allows it.
    State,
    /// No routed channel can reach the recipient.
    Unroutable,
    /// The caller asked for more comms actions than the limit allows in a
    /// short time; nothing was tried.
    TooMany,
    /// A kind this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

/// A refusal, as the API answers it: `{"error", "kind", "message"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommsRefusal {
    /// The same as `message`, for clients that only read `error`.
    pub error: String,
    /// What to act on.
    pub kind: CommsRefusalKind,
    /// A sentence for people.
    pub message: String,
}

impl CommsRefusal {
    /// A refusal of `kind`.
    pub fn new(kind: CommsRefusalKind, message: impl Into<String>) -> CommsRefusal {
        let message = message.into();
        CommsRefusal {
            error: message.clone(),
            kind,
            message,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_from_a_newer_server_still_reads() {
        let refusal: CommsRefusal = serde_json::from_value(serde_json::json!({
            "error": "x", "kind": "quota", "message": "x"
        }))
        .unwrap();
        assert_eq!(refusal.kind, CommsRefusalKind::Unknown);
    }

    #[test]
    fn viewers_never_see_a_subject() {
        let message = Message {
            kind: MessageKind::Transactional,
            priority: Priority::Normal,
            recipient: Recipient::User("ana".into()),
            subject: "Your sign-in link".into(),
            text: "secret".into(),
            html: None,
            dedup_key: None,
            place: None,
        };
        let viewer = serde_json::to_value(MessageSummary::of(&message, "sso", false)).unwrap();
        assert!(viewer.get("subject").is_none());
        assert!(!viewer.to_string().contains("secret"));
        let operator = MessageSummary::of(&message, "sso", true);
        assert_eq!(operator.subject.as_deref(), Some("Your sign-in link"));
    }
}
