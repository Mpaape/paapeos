//! The communications layer's use cases (ADR 18): one outbound port for
//! every message paapeOS sends.
//!
//! [`Comms`] composes the outbox ([`OutboxStore`]), the audit log, a
//! [`Clock`] and the channels ([`Channel`], one per
//! `[comms.channels.<name>]`). Nothing in paapeOS talks to a mail server or
//! a push service but the channels, and nothing reaches the channels but
//! the worker of this module.
//!
//! - [`Comms::publish`] is the one narrow function the rest of paapeOS
//!   calls to send a message: it checks the message, routes it with the
//!   policy and writes it to the outbox with its deliveries, in one
//!   transaction. The event bus calls it through [`EventRelay`]; a
//!   transactional message (a sign-in link) calls it directly.
//! - **Operators** send a message ([`Comms::send`]), a test message through
//!   one channel ([`Comms::test`]), and send again a delivery that is dead
//!   or uncertain ([`Comms::retry`]). Each is audited: a refusal once, an
//!   action as `requested` before anything changes and then its result.
//! - **Viewers** read the channels' status and the outbox, without the
//!   messages' subjects.
//! - **The worker** ([`Comms::tick`]) collects digests that are due, then
//!   hands each due delivery to its channel: held through quiet hours,
//!   within the rate limit, marked `sending` (and the mark committed)
//!   between the channel's `prepare` and its `commit`, retried with backoff
//!   and jitter, dead after the last attempt. [`Comms::recover`] runs once
//!   at start: a delivery left `sending` by a stopped server may have gone,
//!   so it becomes `uncertain` and is never sent again on its own, except
//!   on a channel that cannot show it twice (the notification centre).

mod centre;
mod relay;
#[cfg(test)]
mod tests;
mod worker;

pub use centre::CentreChannel;
pub(crate) use relay::clean;
pub(crate) use relay::describe;
pub(crate) use relay::fill;
pub use relay::EventRelay;
pub use worker::{TickReport, PRUNE_BATCH};

use paapeos_core::api::comms::{
    ChannelList, ChannelStatus, CommsRefusal, CommsRefusalKind, MessageSummary, OutboxEntry,
    OutboxList, Published, Skipped,
};
use paapeos_core::comms::{
    fixed_address, AddressKind, CommsSettings, Delivery, DeliveryId, DeliveryState, Message,
    MessageKind, NewDelivery, NewMessage, OutboxQuery, Outcome, Priority, Reason, Recipient, Route,
    DEDUP_KEY_MAX,
};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal};
use paapeos_core::ports::{AuditLog, Channel, Clock, OutboxStore, ProviderError};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::presentation::ui::Target;
use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;
use tokio::sync::Notify;

/// The most deliveries an outbox page holds.
pub const OUTBOX_PAGE_MAX: usize = 500;

/// Audit names of the comms actions.
pub mod actions {
    /// An operator sent a message.
    pub const SEND: &str = "comms.send";
    /// An operator sent a test message through one channel.
    pub const TEST: &str = "comms.test";
    /// An operator sent a dead or uncertain delivery again.
    pub const RETRY: &str = "comms.retry";
    /// A delivery became dead or uncertain.
    pub const DELIVERY: &str = "comms.delivery";
}

/// The actor the audit log names for what the worker decides alone.
pub const WORKER: &str = "comms";

/// Why a comms call did not do what it asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommsError {
    /// Refused, with a word a client can act on; nothing was changed.
    Refused(CommsRefusal),
    /// The outbox or the audit log could not be used.
    Unavailable(String),
}

impl CommsError {
    /// The refusal's kind, `None` when the outbox is unavailable.
    #[must_use]
    pub fn kind(&self) -> Option<CommsRefusalKind> {
        match self {
            CommsError::Refused(refusal) => Some(refusal.kind),
            CommsError::Unavailable(_) => None,
        }
    }
}

impl std::fmt::Display for CommsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CommsError::Refused(refusal) => f.write_str(&refusal.message),
            CommsError::Unavailable(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for CommsError {}

fn refused(kind: CommsRefusalKind, message: impl Into<String>) -> CommsError {
    CommsError::Refused(CommsRefusal::new(kind, message))
}

fn unavailable(error: ProviderError) -> CommsError {
    CommsError::Unavailable(format!("the outbox cannot be used: {error}"))
}

/// `key` as the communications layer takes one: a character it refuses, such
/// as the space between an item and an advisory, becomes `_`, and of a key
/// that is too long the end is kept: it is what tells two apart.
pub(crate) fn dedup_key(key: &str) -> String {
    let extra = key.chars().count().saturating_sub(DEDUP_KEY_MAX);
    key.chars()
        .skip(extra)
        .map(|c| match c {
            '.' | '-' | ':' | '/' | '@' => c,
            c if c.is_ascii_alphanumeric() => c,
            _ => '_',
        })
        .collect()
}

/// The address of a place inside paapeOS, for whoever reads a message outside
/// it; `None` for a place that has none.
pub type Addresses = Arc<dyn Fn(&Target) -> Option<String> + Send + Sync>;

/// The communications layer.
pub struct Comms {
    store: Arc<dyn OutboxStore>,
    audit: Arc<dyn AuditLog>,
    clock: Arc<dyn Clock>,
    /// Replaced whole when the routes change ([`Comms::set_routes`]).
    settings: RwLock<Arc<CommsSettings>>,
    channels: BTreeMap<String, Arc<dyn Channel>>,
    /// The texts of the messages paapeOS writes itself, and their language.
    texts: I18n,
    language: RwLock<Lang>,
    /// Where a place is reached from outside, when the server knows its own
    /// address.
    addresses: RwLock<Option<Addresses>>,
    wake: Notify,
    /// Every operator action is audited, refusals included, so each
    /// caller's attempts are limited as restarts are: a flood cannot fill
    /// the audit log or the outbox.
    throttle: crate::Throttle,
    limit: crate::ActionLimit,
}

impl Comms {
    /// The layer over `store`, with the channels built from
    /// `settings.channels` (each by its name).
    ///
    /// # Errors
    ///
    /// A sentence when a configured channel has no built adapter, a built
    /// one is not configured, or the translations cannot be read.
    pub fn new(
        store: Arc<dyn OutboxStore>,
        audit: Arc<dyn AuditLog>,
        clock: Arc<dyn Clock>,
        settings: CommsSettings,
        channels: BTreeMap<String, Arc<dyn Channel>>,
    ) -> Result<Comms, String> {
        for name in settings.channels.keys() {
            if !channels.contains_key(name) {
                return Err(format!("[comms.channels.{name}] has no adapter built"));
            }
        }
        for name in channels.keys() {
            if !settings.channels.contains_key(name) {
                return Err(format!("the channel {name} is not in [comms.channels]"));
            }
        }
        Ok(Comms {
            store,
            audit,
            clock,
            settings: RwLock::new(Arc::new(settings)),
            channels,
            texts: I18n::load().map_err(|error| error.to_string())?,
            language: RwLock::new(Lang::En),
            addresses: RwLock::new(None),
            wake: Notify::new(),
            throttle: crate::Throttle::default(),
            limit: crate::ActionLimit::default(),
        })
    }

    /// The `[comms]` settings in force.
    #[must_use]
    pub fn settings(&self) -> Arc<CommsSettings> {
        self.settings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Routes messages published from now on by `routes` (ADR 30); those
    /// already queued keep their channel. The caller has checked them against
    /// the channels of the configuration.
    pub fn set_routes(&self, routes: Vec<Route>) {
        let mut settings = self
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        Arc::make_mut(&mut settings).routes = routes;
    }

    /// Writes the messages about events in `language` from now on: the
    /// server's (`[server] default_lang`), since a message has no reader yet.
    /// English until it is called.
    pub fn set_language(&self, language: Lang) {
        *self
            .language
            .write()
            .unwrap_or_else(PoisonError::into_inner) = language;
    }

    /// How a message says where its place is, from now on: the server's
    /// address (`[server] public_url`) with the page of the place. `None`
    /// while the server does not know its own address.
    pub fn set_addresses(&self, addresses: Option<Addresses>) {
        *self
            .addresses
            .write()
            .unwrap_or_else(PoisonError::into_inner) = addresses;
    }

    /// `message` as a channel that only carries text sends it: the address of
    /// its place, when it has one, on a line of its own under the text.
    fn with_address(&self, mut message: Message) -> Message {
        let addresses = self
            .addresses
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let address = message
            .place
            .as_ref()
            .and_then(|place| addresses.and_then(|address| address(place)));
        if let Some(address) = address {
            message.text = format!("{}\n\n{address}", message.text.trim_end())
                .trim_start()
                .to_string();
        }
        message
    }

    /// Whether the routes list a message of `kind` and `priority` in the
    /// notification centre of the person it is for, by itself.
    pub(crate) fn lists(&self, kind: MessageKind, priority: Priority) -> bool {
        self.settings()
            .route(kind, priority)
            .iter()
            .filter(|routed| !routed.digest)
            .filter_map(|routed| self.channels.get(&routed.channel))
            .any(|channel| channel.address_kind() == AddressKind::User)
    }

    /// The texts, and the language messages are written in.
    pub(crate) fn words(&self) -> (&I18n, Lang) {
        let language = *self.language.read().unwrap_or_else(PoisonError::into_inner);
        (&self.texts, language)
    }

    /// Waits until something may be due, or `period` passed.
    pub async fn idle(&self, period: Duration) {
        let _ = tokio::time::timeout(period, self.wake.notified()).await;
    }

    /// Where `recipient` is reached on `channel`, or why it is not.
    fn address(&self, channel: &dyn Channel, recipient: &Recipient) -> Result<String, String> {
        match channel.address_kind() {
            AddressKind::Email => self
                .settings()
                .email_of(recipient)
                .ok_or_else(|| format!("{recipient} has no e-mail address in [comms.users]")),
            AddressKind::Topic => match recipient {
                Recipient::User(name) => self
                    .settings()
                    .user(name)
                    .and_then(|user| user.push_topic.clone())
                    .or_else(|| channel.default_address()),
                Recipient::Address(_) => channel.default_address(),
            }
            .ok_or_else(|| format!("{recipient} has no push topic, and the channel has none")),
            AddressKind::User => match recipient {
                Recipient::User(name) => Ok(name.clone()),
                Recipient::Address(_) => {
                    Err("the notification centre only reaches users of paapeOS".to_string())
                }
            },
            AddressKind::Fixed => Ok(fixed_address(recipient)),
        }
    }

    /// One planned delivery on `channel`, held through quiet hours or
    /// collected for the digest.
    fn plan(
        &self,
        channel: &str,
        address: String,
        message: &Message,
        digest: bool,
        now: u64,
    ) -> NewDelivery {
        if digest {
            return NewDelivery {
                channel: channel.to_string(),
                address,
                state: DeliveryState::Batched,
                due_at: self.settings().digest.next(now),
                last: None,
            };
        }
        let quiet = self
            .settings()
            .quiet_hours
            .as_ref()
            .and_then(|quiet| quiet.until(now, message.kind, message.priority));
        NewDelivery {
            channel: channel.to_string(),
            address,
            state: DeliveryState::Pending,
            due_at: quiet.unwrap_or(now),
            last: quiet.map(|_| Outcome::deferred(Reason::Held, "held through quiet hours")),
        }
    }

    /// Writes `message` with one delivery per planned channel; refuses it
    /// when no channel can take it.
    async fn enqueue(
        &self,
        source: &str,
        message: Message,
        planned: Vec<NewDelivery>,
        skipped: Vec<Skipped>,
    ) -> Result<Published, CommsError> {
        if planned.is_empty() {
            let why = if skipped.is_empty() {
                format!(
                    "no route of [comms] takes a {} message at {} priority",
                    message.kind.slug(),
                    message.priority.slug()
                )
            } else {
                skipped
                    .iter()
                    .map(|s| format!("{}: {}", s.channel, s.reason))
                    .collect::<Vec<_>>()
                    .join("; ")
            };
            return Err(refused(CommsRefusalKind::Unroutable, why));
        }
        let now = self.clock.now_unix();
        let enqueued = self
            .store
            .enqueue(NewMessage {
                message,
                source: source.to_string(),
                created_at: now,
                deliveries: planned,
                dedup_since: now.saturating_sub(self.settings().dedup_seconds),
            })
            .await
            .map_err(unavailable)?;
        if !enqueued.duplicate {
            self.wake.notify_one();
        }
        Ok(Published {
            message: enqueued.message,
            deliveries: enqueued.deliveries,
            duplicate: enqueued.duplicate,
            skipped,
        })
    }

    /// Hands a message to the communications layer: the one function the
    /// rest of paapeOS calls to send anything. `source` names who sends it
    /// (an app, a module). The message is checked, routed by its kind and
    /// priority, and written with its deliveries in one transaction; a
    /// message with the same recipient and deduplication key as one kept
    /// within `dedup_seconds` is not written again.
    ///
    /// # Errors
    ///
    /// [`CommsRefusalKind::Invalid`] for an invalid message,
    /// [`CommsRefusalKind::Unroutable`] when no routed channel can reach
    /// the recipient, [`CommsError::Unavailable`] when the outbox cannot
    /// be written (nothing was then sent).
    pub async fn publish(&self, source: &str, message: Message) -> Result<Published, CommsError> {
        self.publish_to(source, message, None, |_| true).await
    }

    /// As [`publish`](Self::publish), for a message that ends another one,
    /// sent with the kind and the priority of `begun`: it goes through the
    /// routes that one went through as well as its own, so that whoever was
    /// told that something stopped is told that it passed.
    pub(crate) async fn publish_after(
        &self,
        source: &str,
        message: Message,
        begun: Option<(MessageKind, Priority)>,
    ) -> Result<Published, CommsError> {
        self.publish_to(source, message, begun, |_| true).await
    }

    /// As [`publish`](Self::publish), through the routes that leave the
    /// server only: for what its person's notification centre already lists,
    /// in words these routes do not carry.
    pub(crate) async fn publish_outside(
        &self,
        source: &str,
        message: Message,
    ) -> Result<Published, CommsError> {
        self.publish_to(source, message, None, |kind| kind != AddressKind::User)
            .await
    }

    async fn publish_to(
        &self,
        source: &str,
        message: Message,
        begun: Option<(MessageKind, Priority)>,
        takes: impl Fn(AddressKind) -> bool,
    ) -> Result<Published, CommsError> {
        message
            .validate()
            .map_err(|error| refused(CommsRefusalKind::Invalid, error.to_string()))?;
        let now = self.clock.now_unix();
        let mut planned = Vec::new();
        let mut skipped = Vec::new();
        let settings = self.settings();
        let mut routes =
            begun.map_or_else(Vec::new, |(kind, priority)| settings.route(kind, priority));
        for own in settings.route(message.kind, message.priority) {
            if !routes.iter().any(|route| route.channel == own.channel) {
                routes.push(own);
            }
        }
        for routed in routes {
            let Some(channel) = self
                .channels
                .get(&routed.channel)
                .filter(|channel| takes(channel.address_kind()))
            else {
                continue;
            };
            match self.address(channel.as_ref(), &message.recipient) {
                Ok(address) => {
                    planned.push(self.plan(&routed.channel, address, &message, routed.digest, now));
                }
                Err(reason) => skipped.push(Skipped {
                    channel: routed.channel,
                    reason,
                }),
            }
        }
        self.enqueue(source, message, planned, skipped).await
    }

    async fn record(
        &self,
        actor: &str,
        action: &str,
        target: &str,
        outcome: AuditOutcome,
    ) -> Result<(), CommsError> {
        self.audit
            .record(AuditEvent {
                id: String::new(),
                via: None,
                reason: None,
                at: time::rfc3339(self.clock.now_unix()),
                actor: actor.to_string(),
                action: action.to_string(),
                // A recipient is written here before it is checked: a control
                // character in it is escaped, so it cannot forge a line.
                target: target
                    .chars()
                    .flat_map(|c| {
                        let escaped: Vec<char> = if c.is_control() {
                            c.escape_default().collect()
                        } else {
                            vec![c]
                        };
                        escaped
                    })
                    .take(300)
                    .collect(),
                outcome,
                operation: None,
            })
            .await
            .map_err(|error| {
                CommsError::Unavailable(format!("the audit log cannot be written: {error}"))
            })
    }

    /// Refuses (and audits) a caller who may not act, or who asked for
    /// more actions than the limit allows (only the first attempt over it
    /// in a window is audited).
    async fn operator(
        &self,
        principal: &Principal,
        action: &str,
        target: &str,
    ) -> Result<(), CommsError> {
        let too_many = |retry_after: Duration| {
            refused(
                CommsRefusalKind::TooMany,
                format!(
                    "too many comms actions in a short time: try again in {} s",
                    retry_after.as_secs().max(1)
                ),
            )
        };
        match self
            .throttle
            .admit(&principal.name, self.limit, std::time::Instant::now())
        {
            crate::Admission::Allowed => {}
            crate::Admission::FirstOver(retry_after) => {
                let error = too_many(retry_after);
                self.record(
                    &principal.name,
                    action,
                    target,
                    AuditOutcome::Refused(error.to_string()),
                )
                .await?;
                return Err(error);
            }
            crate::Admission::Over(retry_after) => return Err(too_many(retry_after)),
        }
        if principal.role.may_act() {
            return Ok(());
        }
        let reason = "only an operator may send";
        self.record(
            &principal.name,
            action,
            target,
            AuditOutcome::Refused(reason.to_string()),
        )
        .await?;
        Err(refused(CommsRefusalKind::Forbidden, reason))
    }

    /// Runs an audited action: `requested` first, then its result.
    async fn audited<T>(
        &self,
        principal: &Principal,
        action: &str,
        target: &str,
        work: impl std::future::Future<Output = Result<T, CommsError>>,
    ) -> Result<T, CommsError> {
        self.operator(principal, action, target).await?;
        self.record(&principal.name, action, target, AuditOutcome::Requested)
            .await?;
        let result = work.await;
        let outcome = match &result {
            Ok(_) => AuditOutcome::Succeeded,
            Err(CommsError::Refused(refusal)) => AuditOutcome::Refused(refusal.message.clone()),
            Err(CommsError::Unavailable(message)) => AuditOutcome::Failed(message.clone()),
        };
        self.record(&principal.name, action, target, outcome)
            .await?;
        result
    }

    /// An operator sends a message, routed as any other. Audited.
    ///
    /// # Errors
    ///
    /// [`CommsRefusalKind::Forbidden`] for a viewer; otherwise as
    /// [`Comms::publish`].
    pub async fn send(
        &self,
        principal: &Principal,
        message: Message,
    ) -> Result<Published, CommsError> {
        let target = format!("{} message to {}", message.kind.slug(), message.recipient);
        let source = principal.name.clone();
        self.audited(
            principal,
            actions::SEND,
            &target,
            self.publish(&source, message),
        )
        .await
    }

    /// An operator sends a test message through `channel`, whatever the
    /// routes say, to `recipient` or to themself. Audited.
    ///
    /// # Errors
    ///
    /// [`CommsRefusalKind::Forbidden`] for a viewer,
    /// [`CommsRefusalKind::NotFound`] for a channel that is not configured,
    /// [`CommsRefusalKind::Unroutable`] when it cannot reach the recipient.
    pub async fn test(
        &self,
        principal: &Principal,
        channel: &str,
        recipient: Option<Recipient>,
    ) -> Result<Published, CommsError> {
        let recipient = recipient.unwrap_or_else(|| Recipient::User(principal.name.clone()));
        let target = format!("channel {} to {recipient}", channel.escape_default());
        let work = async {
            let Some(adapter) = self.channels.get(channel) else {
                return Err(refused(
                    CommsRefusalKind::NotFound,
                    format!(
                        "[comms.channels] has no channel \"{}\"",
                        channel.escape_default()
                    ),
                ));
            };
            let now = self.clock.now_unix();
            let message = Message {
                kind: MessageKind::Notice,
                priority: Priority::Normal,
                recipient: recipient.clone(),
                subject: "paapeOS test message".to_string(),
                text: format!(
                    "This is a test of the channel {channel}, sent by {} at {}. Nothing needs to be done.",
                    principal.name,
                    time::rfc3339(now)
                ),
                html: None,
                dedup_key: None,
                place: None,
            };
            message
                .validate()
                .map_err(|error| refused(CommsRefusalKind::Invalid, error.to_string()))?;
            let (planned, skipped) = match self.address(adapter.as_ref(), &recipient) {
                Ok(address) => (
                    vec![NewDelivery {
                        channel: channel.to_string(),
                        address,
                        state: DeliveryState::Pending,
                        due_at: now,
                        last: None,
                    }],
                    Vec::new(),
                ),
                Err(reason) => (
                    Vec::new(),
                    vec![Skipped {
                        channel: channel.to_string(),
                        reason,
                    }],
                ),
            };
            self.enqueue(&principal.name, message, planned, skipped)
                .await
        };
        self.audited(principal, actions::TEST, &target, work).await
    }

    /// An operator sends again a delivery that is dead or uncertain: it
    /// becomes pending, due now, with its attempts counted from zero. An
    /// uncertain delivery may then reach its recipient twice; its
    /// `Message-ID`, delivery header or notification id lets the other end
    /// drop the copy. Audited.
    ///
    /// # Errors
    ///
    /// [`CommsRefusalKind::Forbidden`] for a viewer,
    /// [`CommsRefusalKind::NotFound`] for an unknown delivery,
    /// [`CommsRefusalKind::State`] for one that is neither dead nor
    /// uncertain.
    pub async fn retry(
        &self,
        principal: &Principal,
        id: DeliveryId,
    ) -> Result<Delivery, CommsError> {
        let target = format!("delivery {id}");
        let work = async {
            let delivery = self
                .store
                .delivery(id)
                .await
                .map_err(unavailable)?
                .ok_or_else(|| {
                    refused(
                        CommsRefusalKind::NotFound,
                        format!("delivery {id} does not exist"),
                    )
                })?;
            if !delivery.state.may_retry() {
                return Err(refused(
                    CommsRefusalKind::State,
                    format!(
                        "delivery {id} is {}; only a dead or uncertain one is sent again",
                        delivery.state.slug()
                    ),
                ));
            }
            let now = self.clock.now_unix();
            let again = Delivery {
                state: DeliveryState::Pending,
                attempts: 0,
                due_at: now,
                updated_at: now,
                ..delivery.clone()
            };
            if !self
                .store
                .update(again, delivery.version)
                .await
                .map_err(unavailable)?
            {
                return Err(refused(
                    CommsRefusalKind::State,
                    format!("delivery {id} changed meanwhile; ask again"),
                ));
            }
            self.wake.notify_one();
            self.store
                .delivery(id)
                .await
                .map_err(unavailable)?
                .ok_or_else(|| {
                    refused(
                        CommsRefusalKind::NotFound,
                        format!("delivery {id} does not exist"),
                    )
                })
        };
        self.audited(principal, actions::RETRY, &target, work).await
    }

    /// The outbox, newest first; subjects only for an operator.
    ///
    /// # Errors
    ///
    /// [`CommsRefusalKind::Invalid`] for an unknown state,
    /// [`CommsError::Unavailable`] when the outbox cannot be read.
    pub async fn outbox(
        &self,
        reader: Option<&Principal>,
        state: Option<&str>,
        before: Option<DeliveryId>,
        limit: usize,
    ) -> Result<OutboxList, CommsError> {
        let state = state
            .map(str::parse::<DeliveryState>)
            .transpose()
            .map_err(|error| refused(CommsRefusalKind::Invalid, error))?;
        let limit = limit.clamp(1, OUTBOX_PAGE_MAX);
        let with_subject = reader.is_some_and(|reader| reader.role.may_act());
        let deliveries = self
            .store
            .deliveries(OutboxQuery {
                state,
                before,
                limit: limit + 1,
            })
            .await
            .map_err(unavailable)?;
        let more = deliveries.len() > limit;
        let mut entries = Vec::with_capacity(limit);
        for delivery in deliveries.into_iter().take(limit) {
            let summary = self
                .store
                .message(delivery.message)
                .await
                .map_err(unavailable)?
                .map(|stored| MessageSummary::of(&stored.message, &stored.source, with_subject));
            entries.push(OutboxEntry { delivery, summary });
        }
        let next = if more {
            entries.last().map(|entry| entry.delivery.id)
        } else {
            None
        };
        Ok(OutboxList {
            enabled: true,
            entries,
            next,
        })
    }

    /// Every channel with what its attempts did.
    ///
    /// # Errors
    ///
    /// [`CommsError::Unavailable`] when the outbox cannot be read.
    pub async fn channels(&self) -> Result<ChannelList, CommsError> {
        let mut channels = Vec::with_capacity(self.channels.len());
        for (name, channel) in &self.channels {
            channels.push(ChannelStatus {
                name: name.clone(),
                adapter: channel.adapter().to_string(),
                target: channel.target(),
                stats: self.store.channel_stats(name).await.map_err(unavailable)?,
            });
        }
        Ok(ChannelList {
            enabled: true,
            channels,
        })
    }
}

impl crate::Service {
    /// The outbox as a screen for the reader of `tx` (ADR 32), filtered by
    /// `state` when given: subjects and the buttons that send again only
    /// for an operator. A server without `[comms]` says how to turn it on.
    ///
    /// # Errors
    ///
    /// [`CommsRefusalKind::Invalid`] for an unknown state,
    /// [`CommsError::Unavailable`] when the outbox cannot be read.
    pub async fn outbox_screen(
        &self,
        tx: &crate::screens::Texts<'_>,
        state: Option<&str>,
    ) -> Result<paapeos_core::presentation::ui::Screen, CommsError> {
        let filter = state
            .map(str::parse::<DeliveryState>)
            .transpose()
            .map_err(|error| refused(CommsRefusalKind::Invalid, error))?;
        let operator = tx.caller.is_some_and(|caller| caller.role.may_act());
        let list = match self.comms() {
            Some(comms) => comms.outbox(tx.caller, state, None, 100).await?,
            None => OutboxList {
                enabled: false,
                entries: Vec::new(),
                next: None,
            },
        };
        Ok(crate::screens::comms::outbox(tx, &list, filter, operator))
    }
}
