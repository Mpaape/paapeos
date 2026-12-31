//! Communications: one outbound port for every message paapeOS sends.
//!
//! Apps and modules never talk to a mail server or a push service. They
//! hand a [`Message`] (a kind, a priority, a recipient, a subject and a
//! body) to the comms use case, which:
//!
//! 1. routes it with the policy ([`CommsSettings::route`]): its kind and
//!    priority choose the channels;
//! 2. writes it and one [`Delivery`] per channel to the durable outbox in
//!    one transaction ([`OutboxStore::enqueue`](crate::ports::OutboxStore::enqueue)),
//!    unless a message with the same recipient and deduplication key is
//!    already there;
//! 3. delivers each one through its channel's adapter
//!    ([`Channel`](crate::ports::Channel)), holding it through quiet hours,
//!    within the rate limit, collected into digests where the route says
//!    so, and retried with backoff and jitter until it is delivered or
//!    dead.
//!
//! This module holds the types and every decision as pure functions; the
//! ports are in [`ports`](crate::ports), the use case in `paapeos-app`,
//! the adapters in `paapeos-providers`. ADR 18 records the design and its
//! threat model.
//!
//! A delivery's states:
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
//! of the store's own transaction (the notification centre) is
//! [exactly once](crate::ports::Channel::exactly_once) and is simply sent
//! again.

mod message;
mod outbox;
mod policy;

pub use message::{
    validate_address, validate_dedup_key, validate_subject, validate_user, Message, MessageError,
    MessageKind, Priority, Recipient, ADDRESS_MAX, DEDUP_KEY_MAX, HTML_MAX, SUBJECT_MAX, TEXT_MAX,
    USER_MAX,
};
pub use outbox::{
    digest_text, fixed_address, AddressKind, CentreNotice, ChannelStats, Delivery, DeliveryId,
    DeliveryState, DigestMerge, Enqueued, Envelope, MessageId, NewDelivery, NewMessage,
    OutboxQuery, Outcome, Reason, StoredMessage, DETAIL_MAX,
};
pub use policy::{
    carried_from, jitter_seed, switched, validate_topic, ChannelEntry, CommsSettings,
    DigestSettings, EventRule, QuietHours, RateLimit, RetrySettings, Route, Routed, UserAddresses,
};
