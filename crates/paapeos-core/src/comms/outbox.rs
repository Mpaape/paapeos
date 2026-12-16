//! The durable outbox: a stored message, one delivery per channel, the
//! states a delivery goes through, and what a channel reports.
//!
//! ```text
//!            enqueue                       due
//! (message) ────────▶ pending ◀──────── batched (waits for the digest)
//!                       │  ▲ deferred,        │ the digest is sent
//!          prepared and │  │ attempts left    ▼
//!          marked       ▼  │               merged
//!                    sending ──────▶ delivered
//!                       │  └──────▶ dead (failed, or deferred on the last attempt)
//!                       │ restart while sending
//!                       ▼
//!                   uncertain ── retry by an operator ──▶ pending
//! ```
//!
//! A delivery is marked `sending` (and the mark committed) only once the
//! channel has done everything short of the one step that hands the
//! message over. A restart that finds one `sending` cannot know whether
//! that step happened, so it is never sent again on its own: it becomes
//! `uncertain`, and an operator decides. A channel whose hand-over is part
//! of the store's own transaction (the in-product list) is
//! [exactly once](crate::ports::Channel::exactly_once) and is simply sent
//! again.

use super::message::{Message, MessageKind, Priority, Recipient};
use serde::{Deserialize, Serialize};

/// The number of a stored message, from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MessageId(pub u64);

/// The number of a delivery (one message on one channel), from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeliveryId(pub u64);

impl std::fmt::Display for MessageId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::fmt::Display for DeliveryId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A message as the outbox keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredMessage {
    /// Its number.
    pub id: MessageId,
    /// What was asked to be sent.
    pub message: Message,
    /// Who handed it over: an operator's name, or the app that published
    /// it.
    pub source: String,
    /// When, as unix seconds.
    pub created_at: u64,
}

/// Where a delivery stands. See the [module](self) for the transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DeliveryState {
    /// Waiting for its time (`due_at`).
    Pending,
    /// Collected for the digest that goes at `due_at`.
    Batched,
    /// Handed to the channel; the outcome is not recorded yet.
    Sending,
    /// The channel took it.
    Delivered,
    /// The server stopped while it was being handed over: it may or may not
    /// have gone. Only an operator sends it again.
    Uncertain,
    /// It failed for good, or on its last attempt. Kept for the operator.
    Dead,
    /// It went out inside a digest, which is another delivery.
    Merged,
    /// A state this build does not know, read from a newer server.
    #[serde(other)]
    Unknown,
}

impl DeliveryState {
    /// Every state this build writes.
    pub const ALL: [DeliveryState; 7] = [
        DeliveryState::Pending,
        DeliveryState::Batched,
        DeliveryState::Sending,
        DeliveryState::Delivered,
        DeliveryState::Uncertain,
        DeliveryState::Dead,
        DeliveryState::Merged,
    ];

    /// The state as one word.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            DeliveryState::Pending => "pending",
            DeliveryState::Batched => "batched",
            DeliveryState::Sending => "sending",
            DeliveryState::Delivered => "delivered",
            DeliveryState::Uncertain => "uncertain",
            DeliveryState::Dead => "dead",
            DeliveryState::Merged => "merged",
            DeliveryState::Unknown => "unknown",
        }
    }

    /// Whether the worker still has something to do with it.
    #[must_use]
    pub fn is_waiting(self) -> bool {
        matches!(self, DeliveryState::Pending | DeliveryState::Batched)
    }

    /// Whether an operator may send it again.
    #[must_use]
    pub fn may_retry(self) -> bool {
        matches!(self, DeliveryState::Dead | DeliveryState::Uncertain)
    }
}

impl std::str::FromStr for DeliveryState {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        DeliveryState::ALL
            .into_iter()
            .find(|state| state.slug() == text)
            .ok_or_else(|| format!("\"{}\" is not a delivery state", text.escape_default()))
    }
}

/// Why a channel did not deliver, as a word a program can act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Reason {
    /// The other end could not be reached (name, connection).
    Unreachable,
    /// The other end took too long.
    Timeout,
    /// TLS could not be set up, or was required and not offered.
    Tls,
    /// The other end refused the credentials.
    Auth,
    /// The other end refused the message.
    Rejected,
    /// The other end refused the recipient.
    RecipientRejected,
    /// The other end asked to slow down.
    Throttled,
    /// paapeOS refused to send it: a target its rules forbid (a private
    /// address for a webhook), a recipient the channel cannot reach.
    Policy,
    /// The other end did not speak the protocol.
    Protocol,
    /// The message cannot be expressed on this channel.
    Invalid,
    /// The server stopped while it was being handed over.
    Interrupted,
    /// Held back by quiet hours or the rate limit; nothing was tried.
    Held,
    /// A reason this build does not know, read from a newer server.
    #[serde(other)]
    Unknown,
}

impl Reason {
    /// The reason as one word.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Reason::Unreachable => "unreachable",
            Reason::Timeout => "timeout",
            Reason::Tls => "tls",
            Reason::Auth => "auth",
            Reason::Rejected => "rejected",
            Reason::RecipientRejected => "recipient_rejected",
            Reason::Throttled => "throttled",
            Reason::Policy => "policy",
            Reason::Protocol => "protocol",
            Reason::Invalid => "invalid",
            Reason::Interrupted => "interrupted",
            Reason::Held => "held",
            Reason::Unknown => "unknown",
        }
    }
}

/// What a channel reports about one attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    /// It went: the other end took it.
    Delivered {
        /// What the other end said, such as a queue id.
        detail: String,
    },
    /// It did not go, and may later.
    Deferred {
        /// Why.
        reason: Reason,
        /// What the other end said. Never a secret.
        detail: String,
        /// Seconds the other end asked to wait, if it said.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_after: Option<u64>,
    },
    /// It did not go, and never will as it is.
    Failed {
        /// Why.
        reason: Reason,
        /// What the other end said. Never a secret.
        detail: String,
    },
}

impl Outcome {
    /// Delivered, with what the other end said.
    pub fn delivered(detail: impl Into<String>) -> Outcome {
        Outcome::Delivered {
            detail: clip(detail.into()),
        }
    }

    /// Deferred for `reason`.
    pub fn deferred(reason: Reason, detail: impl Into<String>) -> Outcome {
        Outcome::Deferred {
            reason,
            detail: clip(detail.into()),
            retry_after: None,
        }
    }

    /// Failed for good for `reason`.
    pub fn failed(reason: Reason, detail: impl Into<String>) -> Outcome {
        Outcome::Failed {
            reason,
            detail: clip(detail.into()),
        }
    }

    /// The outcome as one word: `delivered`, `deferred` or `failed`.
    #[must_use]
    pub fn slug(&self) -> &'static str {
        match self {
            Outcome::Delivered { .. } => "delivered",
            Outcome::Deferred { .. } => "deferred",
            Outcome::Failed { .. } => "failed",
        }
    }

    /// The reason, unless it was delivered.
    #[must_use]
    pub fn reason(&self) -> Option<Reason> {
        match self {
            Outcome::Delivered { .. } => None,
            Outcome::Deferred { reason, .. } | Outcome::Failed { reason, .. } => Some(*reason),
        }
    }

    /// What the other end said.
    #[must_use]
    pub fn detail(&self) -> &str {
        match self {
            Outcome::Delivered { detail }
            | Outcome::Deferred { detail, .. }
            | Outcome::Failed { detail, .. } => detail,
        }
    }
}

/// The longest detail an outcome keeps, in bytes.
pub const DETAIL_MAX: usize = 300;

/// A detail cut to [`DETAIL_MAX`] bytes, with control characters (which a
/// hostile server could send to forge a log line) replaced by spaces.
fn clip(text: String) -> String {
    let mut clean: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if clean.len() > DETAIL_MAX {
        let mut end = DETAIL_MAX;
        while !clean.is_char_boundary(end) {
            end -= 1;
        }
        clean.truncate(end);
        clean.push('…');
    }
    clean
}

/// One message on one channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delivery {
    /// Its number. Channels send it along (as a `Message-ID`, a header) so
    /// the other end can recognise a delivery sent twice.
    pub id: DeliveryId,
    /// The message it delivers.
    pub message: MessageId,
    /// The channel, by name.
    pub channel: String,
    /// Where on the channel: an e-mail address, a push topic, a user name,
    /// or the recipient as text for a channel with one fixed target.
    pub address: String,
    /// Where it stands.
    pub state: DeliveryState,
    /// Attempts made (handed to the channel), since it was created or an
    /// operator last sent it again.
    pub attempts: u32,
    /// When the worker should take it, as unix seconds.
    pub due_at: u64,
    /// When it was created.
    pub created_at: u64,
    /// When it last changed.
    pub updated_at: u64,
    /// What the channel said last, or why it is held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<Outcome>,
    /// The digest delivery it went out in, when merged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_into: Option<DeliveryId>,
    /// Changes with every write; a write that names an older one is refused.
    pub version: u64,
}

/// What a channel is given to deliver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Envelope {
    /// The delivery: stable across attempts, so the other end can drop a
    /// copy it already has.
    pub delivery: DeliveryId,
    /// The message's number.
    pub message_id: MessageId,
    /// The attempt this is, from 1.
    pub attempt: u32,
    /// What to send.
    pub message: Message,
    /// Where on the channel (see [`Delivery::address`]).
    pub address: String,
    /// Who handed the message over.
    pub source: String,
    /// When it was handed over, as unix seconds.
    pub created_at: u64,
}

/// What kind of address a channel needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddressKind {
    /// An e-mail address: the recipient's, or the user's `email`.
    Email,
    /// A push topic: the user's `push_topic`, or the channel's own.
    Topic,
    /// A user of paapeOS; an address alone cannot be reached.
    User,
    /// Nothing: the channel has one fixed target, and the recipient is
    /// passed along as text.
    Fixed,
}

/// What the in-product channel gives a person in the notification centre
/// (ADR 15) for one delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CentreNotice {
    /// Whose centre.
    pub user: String,
    /// The delivery that lists it; one notification per delivery.
    pub delivery: DeliveryId,
    /// The message's kind.
    pub kind: MessageKind,
    /// The message's priority.
    pub priority: Priority,
    /// The subject.
    pub subject: String,
    /// The plain text.
    pub text: String,
    /// Who handed the message over.
    pub source: String,
    /// When it is listed, as unix seconds.
    pub at: u64,
    /// How many notifications the person keeps; older ones are dropped.
    pub keep: usize,
}

/// A new delivery of a new message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDelivery {
    /// The channel, by name.
    pub channel: String,
    /// Where on it.
    pub address: String,
    /// [`DeliveryState::Pending`] or [`DeliveryState::Batched`].
    pub state: DeliveryState,
    /// When it is due.
    pub due_at: u64,
    /// Why it waits, when it is held back.
    pub last: Option<Outcome>,
}

/// A message to put in the outbox, with its deliveries: all are written in
/// one transaction, or none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMessage {
    /// The message.
    pub message: Message,
    /// Who hands it over.
    pub source: String,
    /// Now, as unix seconds.
    pub created_at: u64,
    /// Its deliveries.
    pub deliveries: Vec<NewDelivery>,
    /// A message with the same recipient and deduplication key created at
    /// or after this time makes this one a duplicate: nothing is written.
    pub dedup_since: u64,
}

/// What [`enqueue`](crate::ports::OutboxStore::enqueue) did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enqueued {
    /// The message: the new one, or the one this duplicates.
    pub message: MessageId,
    /// The new deliveries; empty for a duplicate.
    pub deliveries: Vec<DeliveryId>,
    /// Whether an earlier message had the same recipient and key.
    pub duplicate: bool,
}

/// Which deliveries to list, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OutboxQuery {
    /// Only those in this state.
    pub state: Option<DeliveryState>,
    /// Only those with a lower number (the next page).
    pub before: Option<DeliveryId>,
    /// At most this many.
    pub limit: usize,
}

/// What one channel did, for its status.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChannelStats {
    /// Attempts that delivered.
    pub delivered: u64,
    /// Attempts that were deferred.
    pub deferred: u64,
    /// Attempts that failed for good.
    pub failed: u64,
    /// The last attempt's outcome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<Outcome>,
    /// When it was, as unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_at: Option<u64>,
}

/// One digest replacing the batched deliveries it collects, in one
/// transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestMerge {
    /// The digest, with its one delivery.
    pub digest: NewMessage,
    /// The batched deliveries it collects, each at the version read.
    pub merged: Vec<(DeliveryId, u64)>,
}

/// Builds the text of a digest from the messages it collects, oldest
/// first: the subject says how many, the body lists each subject and text.
///
/// # Examples
///
/// ```
/// use paapeos_core::comms::{digest_text, Message, MessageKind, Priority, Recipient};
///
/// let one = Message {
///     kind: MessageKind::Digest,
///     priority: Priority::Low,
///     recipient: Recipient::User("ana".into()),
///     subject: "Backup done".into(),
///     text: "3 GB".into(),
///     html: None,
///     dedup_key: None,
/// };
/// let (subject, text) = digest_text(&[one.clone(), one]);
/// assert_eq!(subject, "Digest: 2 messages");
/// assert!(text.contains("Backup done") && text.contains("3 GB"));
/// ```
#[must_use]
pub fn digest_text(messages: &[Message]) -> (String, String) {
    let subject = match messages.len() {
        1 => "Digest: 1 message".to_string(),
        count => format!("Digest: {count} messages"),
    };
    let mut text = String::new();
    for message in messages {
        let entry = format!(
            "* [{}] {}\n\n{}\n\n",
            message.kind.slug(),
            message.subject,
            message.text.trim_end()
        );
        if text.len() + entry.len() > super::message::TEXT_MAX - 64 {
            text.push_str("…and more, cut to fit.\n");
            break;
        }
        text.push_str(&entry);
    }
    (subject, text)
}

/// The text a recipient is shown by on a channel with a fixed target.
#[must_use]
pub fn fixed_address(recipient: &Recipient) -> String {
    match recipient {
        Recipient::User(name) => format!("user:{name}"),
        Recipient::Address(address) => address.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_are_clipped_and_cleaned() {
        let outcome = Outcome::failed(Reason::Rejected, "550 no\r\nfake log line");
        assert_eq!(outcome.detail(), "550 no  fake log line");
        let long = Outcome::delivered("é".repeat(400));
        assert!(long.detail().len() <= DETAIL_MAX + '…'.len_utf8());
        assert_eq!(long.slug(), "delivered");
        assert_eq!(long.reason(), None);
    }

    #[test]
    fn outcomes_and_states_read_from_newer_servers() {
        let outcome: Outcome = serde_json::from_value(serde_json::json!({
            "outcome": "failed", "reason": "quantum", "detail": "x"
        }))
        .unwrap();
        assert_eq!(outcome.reason(), Some(Reason::Unknown));
        let state: DeliveryState = serde_json::from_value(serde_json::json!("archived")).unwrap();
        assert_eq!(state, DeliveryState::Unknown);
        assert!("archived".parse::<DeliveryState>().is_err());
        assert_eq!("dead".parse::<DeliveryState>(), Ok(DeliveryState::Dead));
        assert!(DeliveryState::Uncertain.may_retry() && !DeliveryState::Delivered.may_retry());
    }

    #[test]
    fn a_huge_digest_is_cut_to_fit() {
        let big = Message {
            kind: MessageKind::Digest,
            priority: Priority::Low,
            recipient: Recipient::User("ana".into()),
            subject: "s".into(),
            text: "x".repeat(20_000),
            html: None,
            dedup_key: None,
        };
        let (_, text) = digest_text(&vec![big; 10]);
        assert!(text.len() <= super::super::message::TEXT_MAX);
        assert!(text.ends_with("cut to fit.\n"));
    }
}
