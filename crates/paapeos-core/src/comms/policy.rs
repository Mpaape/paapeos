//! The `[comms]` section: which channels exist, how kinds and priorities
//! are routed to them, quiet hours, rate limits, digests and retries. Every
//! decision here is a pure function of the settings and a time.

use super::message::{validate_address, validate_user, MessageKind, Priority, Recipient};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// The whole `[comms]` section. Off by default; without it paapeOS sends
/// nothing and every comms route says so.
///
/// ```toml
/// [comms]
/// enabled = true
///
/// [comms.channels.mail]
/// adapter = "smtp"
/// host = "mail.example.com"
/// from = "paapeos@example.com"
/// username = "paapeos"
/// password_file = "/run/secrets/smtp-password"
///
/// [[comms.routes]]
/// kinds = ["alert"]
/// min_priority = "high"
/// channels = ["mail"]
/// ```
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct CommsSettings {
    /// Whether paapeOS sends anything at all.
    pub enabled: bool,
    /// The channels, by name: `[comms.channels.<name>]`, each with its
    /// `adapter` and that adapter's options.
    pub channels: BTreeMap<String, ChannelEntry>,
    /// The routes, in order: every route that matches a message adds its
    /// channels.
    pub routes: Vec<Route>,
    /// The users' addresses, by user name: `[comms.users.<name>]`.
    pub users: BTreeMap<String, UserAddresses>,
    /// Hours in which messages that can wait are held back.
    pub quiet_hours: Option<QuietHours>,
    /// How many messages one recipient gets on one channel in a window.
    pub rate_limit: RateLimit,
    /// When collected messages are sent together.
    pub digest: DigestSettings,
    /// How a delivery that could not go out now is tried again.
    pub retry: RetrySettings,
    /// How long a deduplication key holds: a second message with the same
    /// key for the same recipient within this many seconds is not sent.
    pub dedup_seconds: u64,
    /// Which events of the bus become messages, and for whom:
    /// `[[comms.events]]`.
    pub events: Vec<EventRule>,
    /// How many days the outbox keeps a message once every delivery of it
    /// has settled (delivered, merged into a digest, or dead); 0 keeps
    /// everything. What is still on its way, or uncertain and waiting for
    /// an operator, is never removed, however old.
    pub outbox_days: u64,
}

/// The most days `outbox_days` may say: ten years.
pub const OUTBOX_DAYS_MAX: u64 = 3650;

/// One rule turning events of the bus into messages: every event of these
/// topics becomes a message of this kind and priority to each recipient.
/// An app's topic (`app:<id>`) only gives messages while the app is
/// enabled, granted `notify`, and declares the event `notify = "opt_in"`:
/// the same rule as the notification centre's.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EventRule {
    /// The topics: `health`, `actions`, `apps`, `tasks`, `attention`
    /// or `app:<id>`.
    pub topics: Vec<crate::events::Topic>,
    /// The kind of the messages.
    #[serde(default = "notice")]
    pub kind: MessageKind,
    /// Their priority.
    #[serde(default)]
    pub priority: Priority,
    /// Who gets them: user names, or e-mail addresses.
    pub to: Vec<String>,
}

fn notice() -> MessageKind {
    MessageKind::Notice
}

impl EventRule {
    /// The recipients, each a user (a name) or an address (with `@`).
    #[must_use]
    pub fn recipients(&self) -> Vec<Recipient> {
        self.to
            .iter()
            .map(|to| {
                if to.contains('@') {
                    Recipient::Address(to.clone())
                } else {
                    Recipient::User(to.clone())
                }
            })
            .collect()
    }
}

impl Default for CommsSettings {
    fn default() -> Self {
        CommsSettings {
            enabled: false,
            channels: BTreeMap::new(),
            routes: Vec::new(),
            users: BTreeMap::new(),
            quiet_hours: None,
            rate_limit: RateLimit::default(),
            digest: DigestSettings::default(),
            retry: RetrySettings::default(),
            dedup_seconds: 86_400,
            events: Vec::new(),
            outbox_days: 30,
        }
    }
}

impl CommsSettings {
    /// Before when, at `now`, a settled message may be removed; `None`
    /// when the outbox keeps everything.
    ///
    /// ```
    /// use paapeos_core::comms::CommsSettings;
    ///
    /// let settings = CommsSettings::default();
    /// assert_eq!(settings.outbox_days, 30);
    /// assert_eq!(settings.prune_before(40 * 86_400), Some(10 * 86_400));
    /// let keep = CommsSettings { outbox_days: 0, ..CommsSettings::default() };
    /// assert_eq!(keep.prune_before(40 * 86_400), None);
    /// ```
    #[must_use]
    pub fn prune_before(&self, now: u64) -> Option<u64> {
        (self.outbox_days > 0).then(|| now.saturating_sub(self.outbox_days.saturating_mul(86_400)))
    }
}

/// One channel as configured: which adapter delivers it, and the adapter's
/// own options (read by the adapter, never by the core).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChannelEntry {
    /// The adapter: `smtp`, `push`, `webhook` or `inbox`.
    pub adapter: String,
    /// Every other key of the table.
    pub options: toml::Table,
}

impl<'de> Deserialize<'de> for ChannelEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let mut options = toml::Table::deserialize(deserializer)?;
        let adapter = match options.remove("adapter") {
            Some(toml::Value::String(adapter)) => adapter,
            Some(_) => return Err(D::Error::custom("adapter must be text")),
            None => return Err(D::Error::custom("a channel needs an adapter")),
        };
        Ok(ChannelEntry { adapter, options })
    }
}

/// A user's addresses, for the channels that need one.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct UserAddresses {
    /// Where e-mail goes.
    pub email: Option<String>,
    /// The push topic their phone listens to.
    pub push_topic: Option<String>,
}

/// One route: messages of these kinds, at this priority or above, go to
/// these channels.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    /// The kinds it takes; every kind when empty.
    #[serde(default)]
    pub kinds: Vec<MessageKind>,
    /// The lowest priority it takes.
    #[serde(default = "lowest")]
    pub min_priority: Priority,
    /// The channels, by name.
    pub channels: Vec<String>,
    /// Whether what it routes is collected into the next digest instead of
    /// being sent at once. Messages of kind `digest` always are.
    #[serde(default)]
    pub digest: bool,
}

fn lowest() -> Priority {
    Priority::Low
}

impl Route {
    /// Whether the route takes a message of `kind` at `priority`.
    #[must_use]
    pub fn matches(&self, kind: MessageKind, priority: Priority) -> bool {
        (self.kinds.is_empty() || self.kinds.contains(&kind)) && priority >= self.min_priority
    }
}

/// The lowest priority at which a message of `kind` reaches `channel` by
/// `routes`; `None` when no route carries that kind there.
///
/// # Examples
///
/// ```
/// use paapeos_core::comms::{carried_from, MessageKind, Priority, Route};
///
/// let routes = vec![Route {
///     kinds: vec![MessageKind::Alert],
///     min_priority: Priority::High,
///     channels: vec!["mail".into()],
///     digest: false,
/// }];
/// assert_eq!(carried_from(&routes, MessageKind::Alert, "mail"), Some(Priority::High));
/// assert_eq!(carried_from(&routes, MessageKind::Notice, "mail"), None);
/// assert_eq!(carried_from(&routes, MessageKind::Alert, "phone"), None);
/// ```
#[must_use]
pub fn carried_from(routes: &[Route], kind: MessageKind, channel: &str) -> Option<Priority> {
    routes
        .iter()
        .filter(|route| route.kinds.is_empty() || route.kinds.contains(&kind))
        .filter(|route| route.channels.iter().any(|one| one == channel))
        .map(|route| route.min_priority)
        .min()
}

/// `routes` with messages of `kind` turned on or off for `channel`, and
/// nothing else changed: every other kind and every other channel goes
/// where it went, at the priority and with the digest it had.
///
/// Turning on adds the channel to a route of that kind alone that takes
/// every priority at once, or adds such a route. Turning off takes the
/// channel out of every route that carries the kind there; a route that
/// carries more than that is split in two, so the rest stays as it was.
///
/// # Examples
///
/// ```
/// use paapeos_core::comms::{carried_from, switched, MessageKind, Priority, Route};
///
/// let every = vec![Route {
///     kinds: Vec::new(),
///     min_priority: Priority::Low,
///     channels: vec!["mail".into(), "phone".into()],
///     digest: false,
/// }];
/// let quiet = switched(&every, MessageKind::Digest, "phone", false);
/// assert_eq!(carried_from(&quiet, MessageKind::Digest, "phone"), None);
/// assert_eq!(carried_from(&quiet, MessageKind::Digest, "mail"), Some(Priority::Low));
/// assert_eq!(carried_from(&quiet, MessageKind::Alert, "phone"), Some(Priority::Low));
/// let back = switched(&quiet, MessageKind::Digest, "phone", true);
/// assert_eq!(carried_from(&back, MessageKind::Digest, "phone"), Some(Priority::Low));
/// ```
#[must_use]
pub fn switched(routes: &[Route], kind: MessageKind, channel: &str, on: bool) -> Vec<Route> {
    let carries = |route: &Route| {
        (route.kinds.is_empty() || route.kinds.contains(&kind))
            && route.channels.iter().any(|one| one == channel)
    };
    if on {
        let mut next = routes.to_vec();
        if carried_from(routes, kind, channel) == Some(Priority::Low) {
            return next;
        }
        let plain = |route: &Route| {
            route.kinds == [kind] && route.min_priority == Priority::Low && !route.digest
        };
        match next.iter_mut().find(|route| plain(route)) {
            Some(route) => route.channels.push(channel.to_string()),
            None => next.push(Route {
                kinds: vec![kind],
                min_priority: Priority::Low,
                channels: vec![channel.to_string()],
                digest: false,
            }),
        }
        return next;
    }
    let mut next = Vec::with_capacity(routes.len() + 1);
    for route in routes {
        if !carries(route) {
            next.push(route.clone());
            continue;
        }
        let kinds: Vec<MessageKind> = if route.kinds.is_empty() {
            MessageKind::ALL.to_vec()
        } else {
            route.kinds.clone()
        };
        let others: Vec<MessageKind> = kinds.into_iter().filter(|one| *one != kind).collect();
        if !others.is_empty() {
            next.push(Route {
                kinds: others,
                ..route.clone()
            });
        }
        let rest: Vec<String> = route
            .channels
            .iter()
            .filter(|one| *one != channel)
            .cloned()
            .collect();
        if !rest.is_empty() {
            next.push(Route {
                kinds: vec![kind],
                channels: rest,
                ..route.clone()
            });
        }
    }
    next
}

/// Where one message goes: a channel, and whether it waits for the digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routed {
    /// The channel's name.
    pub channel: String,
    /// Whether the delivery is collected into the next digest.
    pub digest: bool,
}

/// Hours in which deliveries that can wait are held until the end.
///
/// A window that ends before it starts runs over midnight (`22:00` to
/// `07:00`). Transactional messages and those at `bypass_priority` or above
/// are never held.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct QuietHours {
    /// When they start, `HH:MM`.
    pub start: String,
    /// When they end, `HH:MM`.
    pub end: String,
    /// The offset of the clock `start` and `end` are read on, in minutes
    /// east of UTC (-180 for UTC-3).
    #[serde(default)]
    pub utc_offset_minutes: i32,
    /// The lowest priority that is sent anyway.
    #[serde(default = "urgent")]
    pub bypass_priority: Priority,
}

fn urgent() -> Priority {
    Priority::Urgent
}

/// Minutes after midnight of `HH:MM`.
fn minutes(text: &str) -> Option<i64> {
    let (hours, minutes) = text.split_once(':')?;
    if hours.len() != 2 || minutes.len() != 2 {
        return None;
    }
    let hours: i64 = hours.parse().ok()?;
    let minutes: i64 = minutes.parse().ok()?;
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

impl QuietHours {
    /// When the quiet hours that hold `now` end, as unix seconds; `None`
    /// when `now` is outside them, or a message of `kind` at `priority`
    /// is not held.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::comms::{MessageKind, Priority, QuietHours};
    ///
    /// let night = QuietHours {
    ///     start: "22:00".into(),
    ///     end: "07:00".into(),
    ///     utc_offset_minutes: 0,
    ///     bypass_priority: Priority::Urgent,
    /// };
    /// let at_23 = 23 * 3600;
    /// assert_eq!(night.until(at_23, MessageKind::Notice, Priority::High), Some(31 * 3600));
    /// assert_eq!(night.until(at_23, MessageKind::Alert, Priority::Urgent), None);
    /// assert_eq!(night.until(at_23, MessageKind::Transactional, Priority::Low), None);
    /// assert_eq!(night.until(12 * 3600, MessageKind::Notice, Priority::Low), None);
    /// ```
    #[must_use]
    pub fn until(&self, now: u64, kind: MessageKind, priority: Priority) -> Option<u64> {
        if kind == MessageKind::Transactional || priority >= self.bypass_priority {
            return None;
        }
        let start = minutes(&self.start)? * 60;
        let end = minutes(&self.end)? * 60;
        let now_signed = i64::try_from(now).ok()?;
        let local = (now_signed + i64::from(self.utc_offset_minutes) * 60).rem_euclid(86_400);
        let inside = if start <= end {
            start <= local && local < end
        } else {
            local >= start || local < end
        };
        if !inside {
            return None;
        }
        let wait = (end - local).rem_euclid(86_400);
        Some(now + u64::try_from(wait).ok()?)
    }

    fn validate(&self) -> Result<(), String> {
        for (what, text) in [("start", &self.start), ("end", &self.end)] {
            if minutes(text).is_none() {
                return Err(format!(
                    "[comms.quiet_hours] {what} must be HH:MM, not \"{}\"",
                    text.escape_default()
                ));
            }
        }
        if self.start == self.end {
            return Err("[comms.quiet_hours] start and end are the same time".to_string());
        }
        if self.utc_offset_minutes.abs() > 14 * 60 {
            return Err("[comms.quiet_hours] utc_offset_minutes is beyond ±14 hours".to_string());
        }
        Ok(())
    }
}

/// At most `per_recipient` deliveries to one recipient on one channel in
/// any `window_seconds`; the rest wait for room. 0 means no limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct RateLimit {
    /// Deliveries per window; 0 for no limit.
    pub per_recipient: u32,
    /// The window, in seconds.
    pub window_seconds: u64,
}

impl Default for RateLimit {
    fn default() -> Self {
        RateLimit {
            per_recipient: 30,
            window_seconds: 3600,
        }
    }
}

impl RateLimit {
    /// When the next delivery may go, given when the deliveries already
    /// sent in the window went (oldest first); `None` when it may go now.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::comms::RateLimit;
    ///
    /// let limit = RateLimit { per_recipient: 2, window_seconds: 60 };
    /// assert_eq!(limit.wait_until(100, &[50]), None);
    /// assert_eq!(limit.wait_until(100, &[50, 90]), Some(110));
    /// ```
    #[must_use]
    pub fn wait_until(&self, now: u64, sent: &[u64]) -> Option<u64> {
        let limit = usize::try_from(self.per_recipient).unwrap_or(usize::MAX);
        if limit == 0 {
            return None;
        }
        let since = now.saturating_sub(self.window_seconds);
        let recent: Vec<u64> = sent.iter().copied().filter(|at| *at > since).collect();
        if recent.len() < limit {
            return None;
        }
        // The oldest send that must leave the window before there is room.
        let leaving = recent[recent.len() - limit];
        Some((leaving + self.window_seconds).max(now + 1))
    }
}

/// When collected messages go out: every `every_seconds`, at
/// `offset_seconds` past the boundary (UTC). The default is once a day at
/// 08:00 UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct DigestSettings {
    /// The period, at least 60 seconds.
    pub every_seconds: u64,
    /// Seconds past each period's start, less than the period.
    pub offset_seconds: u64,
}

impl Default for DigestSettings {
    fn default() -> Self {
        DigestSettings {
            every_seconds: 86_400,
            offset_seconds: 8 * 3600,
        }
    }
}

impl DigestSettings {
    /// The first digest time at or after `now`.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::comms::DigestSettings;
    ///
    /// let hourly = DigestSettings { every_seconds: 3600, offset_seconds: 600 };
    /// assert_eq!(hourly.next(0), 600);
    /// assert_eq!(hourly.next(600), 600);
    /// assert_eq!(hourly.next(601), 4200);
    /// ```
    #[must_use]
    pub fn next(&self, now: u64) -> u64 {
        let every = self.every_seconds.max(60);
        let offset = self.offset_seconds % every;
        let since = (now + every - offset) % every;
        if since == 0 {
            now
        } else {
            now + (every - since)
        }
    }
}

/// How deliveries that were deferred are tried again: exponential backoff
/// from `base_seconds` up to `max_seconds`, with jitter, at most `attempts`
/// times in all; then the delivery is dead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct RetrySettings {
    /// Attempts in all, the first one included; at least 1.
    pub attempts: u32,
    /// The wait after the first attempt.
    pub base_seconds: u64,
    /// The longest wait.
    pub max_seconds: u64,
}

impl Default for RetrySettings {
    fn default() -> Self {
        RetrySettings {
            attempts: 8,
            base_seconds: 30,
            max_seconds: 3600,
        }
    }
}

impl RetrySettings {
    /// How long to wait after attempt number `attempt` (from 1) failed for
    /// now: `base * 2^(attempt-1)`, at most `max`, then cut to a point
    /// between half of it and all of it, chosen by `seed` (see
    /// [`jitter_seed`]) so that many deliveries deferred together do not
    /// come back together.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::comms::RetrySettings;
    ///
    /// let retry = RetrySettings { attempts: 5, base_seconds: 10, max_seconds: 60 };
    /// for seed in 0..50 {
    ///     assert!((5..=10).contains(&retry.backoff(1, seed)));
    ///     assert!((20..=40).contains(&retry.backoff(3, seed)));
    ///     assert!((30..=60).contains(&retry.backoff(30, seed)));
    /// }
    /// ```
    #[must_use]
    pub fn backoff(&self, attempt: u32, seed: u64) -> u64 {
        let shift = attempt.saturating_sub(1).min(32);
        let full = self
            .base_seconds
            .max(1)
            .saturating_mul(1u64 << shift)
            .min(self.max_seconds.max(1));
        let half = full / 2;
        full - seed % (full - half + 1)
    }
}

/// A seed for the jitter of a delivery's attempt: the same delivery and
/// attempt always wait the same time, different ones spread out.
#[must_use]
pub fn jitter_seed(delivery: u64, attempt: u32) -> u64 {
    let mut hash = Sha256::new();
    hash.update(delivery.to_be_bytes());
    hash.update(attempt.to_be_bytes());
    let digest = hash.finalize();
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    u64::from_be_bytes(bytes)
}

/// Whether a channel's name is valid: the rule of a user name.
fn valid_name(name: &str) -> bool {
    validate_user(name).is_ok()
}

impl CommsSettings {
    /// Where a message of `kind` at `priority` goes, in the order the
    /// routes name the channels, each channel once. A channel reached by a
    /// route that sends at once is sent at once, even if another route
    /// would collect it.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::comms::{CommsSettings, MessageKind, Priority, Route};
    ///
    /// let settings = CommsSettings {
    ///     routes: vec![
    ///         Route { kinds: vec![MessageKind::Alert], min_priority: Priority::High, channels: vec!["phone".into()], digest: false },
    ///         Route { kinds: vec![], min_priority: Priority::Low, channels: vec!["mail".into()], digest: true },
    ///     ],
    ///     ..CommsSettings::default()
    /// };
    /// let urgent: Vec<_> = settings.route(MessageKind::Alert, Priority::Urgent).into_iter().map(|r| (r.channel, r.digest)).collect();
    /// assert_eq!(urgent, vec![("phone".to_string(), false), ("mail".to_string(), true)]);
    /// assert_eq!(settings.route(MessageKind::Alert, Priority::Normal).len(), 1);
    /// ```
    #[must_use]
    pub fn route(&self, kind: MessageKind, priority: Priority) -> Vec<Routed> {
        let mut routed: Vec<Routed> = Vec::new();
        for route in self
            .routes
            .iter()
            .filter(|route| route.matches(kind, priority))
        {
            let digest = route.digest || kind == MessageKind::Digest;
            for channel in &route.channels {
                match routed.iter_mut().find(|r| &r.channel == channel) {
                    Some(existing) => existing.digest &= digest,
                    None => routed.push(Routed {
                        channel: channel.clone(),
                        digest,
                    }),
                }
            }
        }
        routed
    }

    /// The addresses of a user, when the configuration lists them.
    #[must_use]
    pub fn user(&self, name: &str) -> Option<&UserAddresses> {
        self.users.get(name)
    }

    /// The e-mail address a recipient is reached at, if any.
    #[must_use]
    pub fn email_of(&self, recipient: &Recipient) -> Option<String> {
        match recipient {
            Recipient::Address(address) => Some(address.clone()),
            Recipient::User(name) => self.user(name).and_then(|user| user.email.clone()),
        }
    }

    /// Checks everything the core can check: channel and user names,
    /// addresses, routes naming channels that exist, quiet hours, limits.
    /// The adapters check their own options when they are built.
    ///
    /// # Errors
    ///
    /// A sentence naming the first key that is wrong.
    pub fn validate(&self) -> Result<(), String> {
        if self.outbox_days > OUTBOX_DAYS_MAX {
            return Err(format!(
                "[comms] outbox_days is at most {OUTBOX_DAYS_MAX} (0 keeps everything)"
            ));
        }
        for (name, channel) in &self.channels {
            if !valid_name(name) {
                return Err(format!(
                    "[comms.channels.{name}]: a channel's name takes letters, digits and - _ ."
                ));
            }
            if channel.adapter.is_empty() {
                return Err(format!("[comms.channels.{name}]: adapter is empty"));
            }
        }
        for (index, route) in self.routes.iter().enumerate() {
            if route.channels.is_empty() {
                return Err(format!(
                    "[[comms.routes]] number {}: no channels",
                    index + 1
                ));
            }
            if route.kinds.contains(&MessageKind::Unknown) {
                return Err(format!(
                    "[[comms.routes]] number {}: kinds are alert, notice, transactional and digest",
                    index + 1
                ));
            }
            for channel in &route.channels {
                if !self.channels.contains_key(channel) {
                    return Err(format!(
                        "[[comms.routes]] number {} names the channel \"{}\", which [comms.channels] does not have",
                        index + 1,
                        channel.escape_default()
                    ));
                }
            }
        }
        for (name, user) in &self.users {
            validate_user(name).map_err(|error| format!("[comms.users.{name}]: {error}"))?;
            if let Some(email) = &user.email {
                validate_address(email)
                    .map_err(|error| format!("[comms.users.{name}] email: {error}"))?;
            }
            if let Some(topic) = &user.push_topic {
                validate_topic(topic)
                    .map_err(|error| format!("[comms.users.{name}] push_topic: {error}"))?;
            }
        }
        if let Some(quiet) = &self.quiet_hours {
            quiet.validate()?;
        }
        for (index, rule) in self.events.iter().enumerate() {
            let at = format!("[[comms.events]] number {}", index + 1);
            if rule.topics.is_empty() || rule.to.is_empty() {
                return Err(format!("{at}: topics and to may not be empty"));
            }
            if rule.topics.iter().any(|topic| {
                // What an app says to one person is for no rule.
                use crate::events::Topic;
                matches!(topic, Topic::Unknown(_) | Topic::Mine(_))
            }) {
                return Err(format!(
                    "{at}: topics are health, actions, apps, tasks, attention or app:<id>"
                ));
            }
            if rule.kind == MessageKind::Unknown {
                return Err(format!(
                    "{at}: kind is alert, notice, transactional or digest"
                ));
            }
            for recipient in rule.recipients() {
                recipient
                    .validate()
                    .map_err(|error| format!("{at} to: {error}"))?;
            }
        }
        if self.rate_limit.per_recipient > 0 && self.rate_limit.window_seconds == 0 {
            return Err("[comms.rate_limit] window_seconds must be above 0".to_string());
        }
        if self.digest.every_seconds < 60 {
            return Err("[comms.digest] every_seconds must be at least 60".to_string());
        }
        if self.digest.offset_seconds >= self.digest.every_seconds {
            return Err(
                "[comms.digest] offset_seconds must be less than every_seconds".to_string(),
            );
        }
        if self.retry.attempts == 0 || self.retry.attempts > 100 {
            return Err("[comms.retry] attempts must be between 1 and 100".to_string());
        }
        if self.retry.base_seconds == 0 || self.retry.max_seconds < self.retry.base_seconds {
            return Err(
                "[comms.retry] base_seconds must be above 0 and max_seconds at least base_seconds"
                    .to_string(),
            );
        }
        Ok(())
    }
}

/// Checks a push topic: 1 to 64 letters, digits, `-` and `_`.
///
/// # Errors
///
/// A sentence saying what a topic takes.
pub fn validate_topic(topic: &str) -> Result<(), String> {
    let valid = !topic.is_empty()
        && topic.len() <= 64
        && topic
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    if valid {
        Ok(())
    } else {
        Err(format!(
            "\"{}\" is not a topic: 1 to 64 letters, digits, - and _",
            topic.escape_default()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str) -> CommsSettings {
        toml::from_str(raw).unwrap()
    }

    fn route(kinds: &[MessageKind], from: Priority, channels: &[&str], digest: bool) -> Route {
        Route {
            kinds: kinds.to_vec(),
            min_priority: from,
            channels: channels.iter().map(|one| (*one).to_string()).collect(),
            digest,
        }
    }

    /// Where every kind goes on every channel, to compare two lists of routes.
    fn table(routes: &[Route]) -> Vec<(MessageKind, &'static str, Option<Priority>)> {
        let mut all = Vec::new();
        for kind in MessageKind::ALL {
            for channel in ["mail", "phone", "hook"] {
                all.push((kind, channel, carried_from(routes, kind, channel)));
            }
        }
        all
    }

    #[test]
    fn a_switch_changes_one_kind_on_one_channel_and_nothing_else() {
        let routes = vec![
            route(&[], Priority::Low, &["mail", "phone"], false),
            route(&[MessageKind::Alert], Priority::High, &["hook"], true),
        ];
        let before = table(&routes);
        let off = switched(&routes, MessageKind::Notice, "phone", false);
        for (was, is) in before.iter().zip(table(&off)) {
            if (was.0, was.1) == (MessageKind::Notice, "phone") {
                assert_eq!(is.2, None);
            } else {
                assert_eq!(*was, is);
            }
        }
        // What was collected into the digest still is.
        assert!(off.iter().any(|one| one.digest && one.channels == ["hook"]));
        let on = switched(&off, MessageKind::Notice, "phone", true);
        assert_eq!(table(&on), before);
        // Asked twice, it is done once.
        assert_eq!(switched(&on, MessageKind::Notice, "phone", true), on);
        assert_eq!(switched(&off, MessageKind::Notice, "phone", false), off);
    }

    #[test]
    fn the_last_channel_of_a_kind_leaves_no_empty_route() {
        let routes = vec![route(
            &[MessageKind::Digest],
            Priority::Low,
            &["mail"],
            false,
        )];
        assert!(switched(&routes, MessageKind::Digest, "mail", false).is_empty());
        let on = switched(&[], MessageKind::Alert, "mail", true);
        assert_eq!(
            on,
            [route(
                &[MessageKind::Alert],
                Priority::Low,
                &["mail"],
                false
            )]
        );
        // A second channel of the same kind joins the route that is there.
        let two = switched(&on, MessageKind::Alert, "phone", true);
        assert_eq!(two.len(), 1);
        assert_eq!(two[0].channels, ["mail", "phone"]);
    }

    #[test]
    fn turning_on_what_only_high_priority_reached_takes_every_priority() {
        let routes = vec![route(
            &[MessageKind::Alert],
            Priority::High,
            &["mail"],
            false,
        )];
        let on = switched(&routes, MessageKind::Alert, "mail", true);
        assert_eq!(
            carried_from(&on, MessageKind::Alert, "mail"),
            Some(Priority::Low)
        );
    }

    #[test]
    fn an_unknown_event_topic_is_refused() {
        assert!(
            toml::from_str::<CommsSettings>(
                "[[events]]\ntopics = [\"everything\"]\nto = [\"ana\"]"
            )
            .is_err()
                || parse("[[events]]\ntopics = [\"everything\"]\nto = [\"ana\"]")
                    .validate()
                    .is_err()
        );
    }

    #[test]
    fn off_by_default_and_valid_empty() {
        let settings = parse("");
        assert!(!settings.enabled);
        assert_eq!(settings, CommsSettings::default());
        assert_eq!(settings.validate(), Ok(()));
    }

    #[test]
    fn a_full_section_reads_and_validates() {
        let settings = parse(
            r#"
            enabled = true
            dedup_seconds = 600
            [channels.mail]
            adapter = "smtp"
            host = "mail.example.com"
            [channels.phone]
            adapter = "push"
            [[routes]]
            kinds = ["alert"]
            min_priority = "high"
            channels = ["phone", "mail"]
            [[routes]]
            channels = ["mail"]
            digest = true
            [users.ana]
            email = "ana@example.com"
            push_topic = "ana-phone"
            [quiet_hours]
            start = "22:00"
            end = "07:00"
            utc_offset_minutes = -180
            [rate_limit]
            per_recipient = 5
            window_seconds = 60
            [digest]
            every_seconds = 3600
            offset_seconds = 0
            [retry]
            attempts = 3
            base_seconds = 5
            max_seconds = 60
            [[events]]
            topics = ["health", "app:finance"]
            kind = "alert"
            priority = "high"
            to = ["ana", "ops@example.com"]
            "#,
        );
        assert_eq!(
            settings.events[0].recipients(),
            vec![
                Recipient::User("ana".into()),
                Recipient::Address("ops@example.com".into())
            ]
        );
        assert_eq!(settings.validate(), Ok(()));
        assert_eq!(settings.channels["mail"].adapter, "smtp");
        assert!(settings.channels["mail"].options.contains_key("host"));
        assert!(!settings.channels["mail"].options.contains_key("adapter"));
        assert_eq!(
            settings.email_of(&Recipient::User("ana".into())).as_deref(),
            Some("ana@example.com")
        );
        assert_eq!(settings.email_of(&Recipient::User("bob".into())), None);
    }

    #[test]
    fn mistakes_are_refused() {
        assert!(toml::from_str::<CommsSettings>("enable = true").is_err());
        assert!(toml::from_str::<CommsSettings>("[channels.x]\nhost = \"h\"").is_err());
        for raw in [
            "[channels.mail]\nadapter = \"smtp\"\n[[routes]]\nchannels = [\"phone\"]",
            "[[routes]]\nchannels = []",
            "[users.ana]\nemail = \"not an address\"",
            "[users.ana]\npush_topic = \"a/b\"",
            "[quiet_hours]\nstart = \"25:00\"\nend = \"07:00\"",
            "[quiet_hours]\nstart = \"07:00\"\nend = \"07:00\"",
            "[digest]\nevery_seconds = 10",
            "[retry]\nattempts = 0",
            "[retry]\nbase_seconds = 10\nmax_seconds = 5",
            "[rate_limit]\nper_recipient = 1\nwindow_seconds = 0",
            "[channels.\"bad name\"]\nadapter = \"smtp\"",
            "[[events]]\ntopics = []\nto = [\"ana\"]",
            "[[events]]\ntopics = [\"health\"]\nto = [\"not valid@\"]",
        ] {
            assert!(parse(raw).validate().is_err(), "{raw}");
        }
    }

    #[test]
    fn quiet_hours_follow_the_local_clock() {
        let quiet = QuietHours {
            start: "22:00".into(),
            end: "07:00".into(),
            utc_offset_minutes: -180,
            bypass_priority: Priority::High,
        };
        // 02:00 UTC is 23:00 at UTC-3: held until 07:00 local, 10:00 UTC.
        let at = 2 * 3600;
        assert_eq!(
            quiet.until(at, MessageKind::Notice, Priority::Normal),
            Some(10 * 3600)
        );
        assert_eq!(quiet.until(at, MessageKind::Notice, Priority::High), None);
        // 11:00 UTC is 08:00 local: not quiet.
        assert_eq!(
            quiet.until(11 * 3600, MessageKind::Notice, Priority::Low),
            None
        );
        let day = QuietHours {
            start: "12:00".into(),
            end: "13:00".into(),
            utc_offset_minutes: 0,
            bypass_priority: Priority::Urgent,
        };
        assert_eq!(
            day.until(12 * 3600 + 1800, MessageKind::Digest, Priority::Low),
            Some(13 * 3600)
        );
        assert_eq!(
            day.until(13 * 3600, MessageKind::Digest, Priority::Low),
            None
        );
    }

    #[test]
    fn rate_limits_count_only_the_window() {
        let limit = RateLimit {
            per_recipient: 3,
            window_seconds: 100,
        };
        assert_eq!(limit.wait_until(1000, &[850, 950, 960]), None);
        assert_eq!(limit.wait_until(1000, &[940, 950, 960]), Some(1040));
        let none = RateLimit {
            per_recipient: 0,
            window_seconds: 100,
        };
        assert_eq!(none.wait_until(1000, &[1000; 50]), None);
    }

    #[test]
    fn backoff_grows_and_jitters() {
        let retry = RetrySettings::default();
        let waits: Vec<u64> = (1..=10)
            .map(|n| retry.backoff(n, jitter_seed(7, n)))
            .collect();
        assert!(waits[0] >= 15 && waits[0] <= 30, "{waits:?}");
        assert!(waits.iter().all(|wait| *wait <= 3600));
        let spread: std::collections::BTreeSet<u64> = (0..20)
            .map(|id| retry.backoff(4, jitter_seed(id, 4)))
            .collect();
        assert!(spread.len() > 5, "jitter spreads deliveries: {spread:?}");
        assert_eq!(jitter_seed(1, 1), jitter_seed(1, 1));
    }

    #[test]
    fn routing_unions_and_prefers_sending_at_once() {
        let settings = parse(
            r#"
            [channels.mail]
            adapter = "smtp"
            [channels.inbox]
            adapter = "inbox"
            [[routes]]
            kinds = ["notice"]
            channels = ["mail"]
            digest = true
            [[routes]]
            min_priority = "high"
            channels = ["inbox", "mail"]
            "#,
        );
        let routed = settings.route(MessageKind::Notice, Priority::High);
        assert_eq!(
            routed,
            vec![
                Routed {
                    channel: "mail".into(),
                    digest: false
                },
                Routed {
                    channel: "inbox".into(),
                    digest: false
                }
            ]
        );
        assert!(settings.route(MessageKind::Notice, Priority::Low)[0].digest);
        assert!(settings.route(MessageKind::Alert, Priority::Low).is_empty());
        let digest = settings.route(MessageKind::Digest, Priority::Urgent);
        assert!(digest.iter().all(|r| r.digest));
    }
}
