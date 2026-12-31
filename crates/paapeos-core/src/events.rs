//! Events: what happened, typed, in the order it happened (ADR 15).
//!
//! Apps and built-in modules publish an [`EventKind`]; the bus appends it
//! to the durable log ([`EventLog`](crate::ports::EventLog)), which gives
//! it a sequence number and a time, and then wakes the subscribers: the
//! notification centre and the event streams of clients. A subscriber
//! reads the log from its own cursor, so a slow one never makes the bus
//! hold more in memory, and one that falls behind the log's retention is
//! told how many events it missed.
//!
//! An event is not the audit log: the audit log records every action with
//! its actor and outcome and keeps everything; the event log is a bounded
//! feed of what changed, for people and programs to follow.

use crate::api::AttentionKind;
use crate::apps::{AppId, LocalId, Severity, Version};
use crate::model::{AuditOutcome, Health, Module};
use crate::presentation::ui::Target;
use serde::{Deserialize, Serialize};
use std::fmt;

/// What happened.
///
/// Not `#[non_exhaustive]`: a new kind is a variant, and every `match` of
/// the workspace must learn it. A kind a newer server or state file writes
/// that this build does not know is read as [`EventKind::Unknown`], so one
/// such event never stops a page, a stream or the notification centre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EventKind {
    /// A service or an app went from one health to another.
    HealthChanged {
        /// What changed: a service id, or `app:<id>` for an app.
        subject: String,
        /// Its health before; `unknown` the first time.
        from: Health,
        /// Its health now.
        to: Health,
    },
    /// An audited action ended: carried out, failed or refused.
    ActionRan {
        /// The audit log's name of the action, such as `workload.restart`.
        action: String,
        /// What it acted on.
        target: String,
        /// Who asked.
        actor: String,
        /// How it ended.
        outcome: AuditOutcome,
    },
    /// An operator installed an app.
    AppInstalled {
        /// The app.
        app: AppId,
        /// Its version.
        version: Version,
        /// Who installed it.
        actor: String,
    },
    /// An operator updated an app.
    AppUpdated {
        /// The app.
        app: AppId,
        /// Its version before.
        from: Version,
        /// Its version now.
        to: Version,
        /// Who updated it.
        actor: String,
    },
    /// An operator removed an app.
    AppRemoved {
        /// The app.
        app: AppId,
        /// Who removed it.
        actor: String,
    },
    /// An operator enabled or disabled an app.
    AppStateChanged {
        /// The app.
        app: AppId,
        /// Whether it is enabled now.
        enabled: bool,
        /// Who changed it.
        actor: String,
    },
    /// A task of the pool reached a final state.
    TaskFinished {
        /// The task's id.
        task: u64,
        /// Its final state, as the API names it (`succeeded`, `failed`...).
        state: String,
    },
    /// Something began to need attention, got worse, or is over (ADR 63).
    AttentionChanged {
        /// The condition: the same from when it begins until it is over.
        key: String,
        /// What kind of problem it is.
        what: AttentionKind,
        /// How bad it is; when it is over, how bad it was.
        severity: Health,
        /// What is affected, such as a machine or alert name.
        title: String,
        /// What is wrong with it, in the provider's words.
        detail: String,
        /// The module where it can be looked at.
        module: Module,
        /// The id of the service it is about, when it is about one. Only who
        /// may read that service is told.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        /// Whether it is over.
        over: bool,
        /// When it began, RFC 3339, when its source says.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<String>,
        /// The thing that stopped, the same whichever source says it, when
        /// that is known: nobody is told twice of it. `service:<id>` is the
        /// service whose `health_changed` tells the same.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<String>,
    },
    /// An app reported one of the events its manifest declares.
    AppEvent {
        /// The app.
        app: AppId,
        /// The declared event's id.
        event: LocalId,
        /// What it is about; a later event with the same `event` and `key`
        /// and `resolved` clears it.
        key: String,
        /// One sentence, as the app wrote it.
        text: String,
        /// How serious the declaration says it is.
        severity: Severity,
        /// Whether the condition is over.
        resolved: bool,
        /// Where to read more, `http` or `https`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    },
    /// Somebody asked for a title through paapeOS, or such a request got
    /// somewhere (ADR 63). It names no person.
    RequestChanged {
        /// The request manager's service id. Only who may read that service
        /// is told.
        source: String,
        /// The request manager's identifier of the request.
        request: String,
        /// The title, as the request manager names it.
        title: String,
        /// `movie` or `tv`.
        what: String,
        /// How far it is, as the API names it: `asked`, `partial`, `stuck`,
        /// `available`, `declined` or `failed`.
        state: String,
    },
    /// A device of the network is joined elsewhere than it was, as its own
    /// measurements say (ADR 94). Told once for each move.
    DeviceMoved {
        /// The device's name, or its address.
        device: String,
        /// The devices it is no longer joined at the same point as.
        from: Vec<String>,
        /// The devices it is joined at the same point as now.
        to: Vec<String>,
    },
    /// A message of the communications layer, in one person's notification
    /// centre (ADR 18). It is never appended to the event log nor given to
    /// subscribers: the in-product channel writes it for its one recipient.
    Message {
        /// The message's kind.
        message_kind: crate::comms::MessageKind,
        /// Its priority.
        priority: crate::comms::Priority,
        /// Its subject.
        subject: String,
        /// Its plain text.
        text: String,
        /// Who handed it over: an operator's name, or an app.
        source: String,
        /// The outbox delivery that listed it.
        delivery: u64,
        /// The place inside paapeOS it leads to, when it is about one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<Target>,
    },
    /// A device was let in for a person. This private notification is
    /// written only to that person's centre, never to the event log.
    DeviceAdmitted {
        /// The notice's title, in the server's language.
        subject: String,
        /// The notice's details, including how to end the device.
        text: String,
        /// The operator who admitted the device.
        by: String,
        /// The device that was admitted.
        device: String,
        /// Where the operator approved the device from.
        from: String,
        /// What names the approval, to undo it with (ADR 86); absent from a
        /// notice that offers nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approval: Option<String>,
        /// Whom it was let in for, as people read the name; absent from the
        /// notice to that person. The sentence is written from these parts
        /// when it is read, in the reader's language.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        person: Option<String>,
    },
    /// A device asks to be let in (ADR 86). Written only to the centres of
    /// who may answer, never to the event log. It is answered on `/device`.
    DeviceAsking {
        /// The notice, in the server's language.
        text: String,
        /// The device that asks, by its rough name.
        device: String,
        /// Where it asks from.
        from: String,
        /// Which request it is; absent from a notice stored before it was
        /// told.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<String>,
        /// Whether it waits for nobody any more: it was answered, or it
        /// ended. Said when the notice is read, never stored.
        #[serde(default)]
        over: bool,
    },
    /// The password of a user was chosen, changed or taken back (ADR 89).
    /// Written only to that user's centre, never to the event log.
    PasswordChanged {
        /// The notice's title, in the server's language.
        subject: String,
        /// What was done to it, by whom and from where, in the server's
        /// language. Both are written from the parts when they are read, in
        /// the reader's.
        text: String,
        /// What was done to it.
        what: PasswordChange,
        /// The device it was done on, by its rough name; of one that was
        /// taken back, the device it was chosen on. Empty for the server's
        /// own command.
        device: String,
        /// Where that device was; empty for the server's own command, and
        /// for one that was taken back.
        from: String,
        /// Who did it, when it was not its user: `server` for the server's
        /// own command, or who took it back. Empty for its user.
        by: String,
    },
    /// The second factor of a user was turned on or off, or taken back, or a
    /// recovery code of theirs was used (ADR 90). Written only to that user's
    /// centre, never to the event log.
    SecondFactorChanged {
        /// The notice's title, in the server's language.
        subject: String,
        /// What was done to it, by whom and from where, in the server's
        /// language. Both are written from the parts when they are read, in
        /// the reader's.
        text: String,
        /// What was done to it.
        what: SecondFactorChange,
        /// The device it was done on, by its rough name; of one that was
        /// taken back, the device it was turned on from. Empty for the
        /// server's own command.
        device: String,
        /// Where that device was; empty for the server's own command, and
        /// for one that was taken back.
        from: String,
        /// Who did it, when it was not its user: `server` for the server's
        /// own command, or who took it back. Empty for its user.
        by: String,
    },
    /// A kind this build does not know, read from a newer server or state
    /// file. It is never published, and notifies nobody.
    #[serde(other)]
    Unknown,
}

/// What was done to a user's password.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PasswordChange {
    /// They had none.
    Created,
    /// Another one took the place of the one they had.
    Changed,
    /// It was taken back with the approval of the device it was chosen on.
    Removed,
    /// A word of a newer server.
    #[default]
    #[serde(other)]
    Unknown,
}

/// What was done to a user's second factor.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SecondFactorChange {
    /// It is asked from now on.
    TurnedOn,
    /// It is not asked any more.
    TurnedOff,
    /// A recovery code took the place of the app's, and is spent.
    RecoveryUsed,
    /// It was taken back with the approval of the device it was turned on
    /// from.
    Removed,
    /// A word of a newer server.
    #[default]
    #[serde(other)]
    Unknown,
}

impl EventKind {
    /// The topic a person subscribes to in order to be notified of it;
    /// `None` for a kind this build does not know.
    #[must_use]
    pub fn topic(&self) -> Option<Topic> {
        Some(match self {
            EventKind::HealthChanged { .. } => Topic::Health,
            EventKind::ActionRan { .. } => Topic::Actions,
            EventKind::AppInstalled { .. }
            | EventKind::AppUpdated { .. }
            | EventKind::AppRemoved { .. }
            | EventKind::AppStateChanged { .. } => Topic::Apps,
            EventKind::TaskFinished { .. } => Topic::Tasks,
            EventKind::AttentionChanged { .. } | EventKind::DeviceMoved { .. } => Topic::Attention,
            EventKind::AppEvent { app, .. } => Topic::App(app.clone()),
            EventKind::RequestChanged { .. } => Topic::Media,
            EventKind::Message { .. }
            | EventKind::DeviceAdmitted { .. }
            | EventKind::DeviceAsking { .. }
            | EventKind::PasswordChanged { .. }
            | EventKind::SecondFactorChanged { .. }
            | EventKind::Unknown => return None,
        })
    }

    /// The event's name in the API and in event streams, such as
    /// `health_changed`.
    #[must_use]
    pub fn slug(&self) -> &'static str {
        match self {
            EventKind::HealthChanged { .. } => "health_changed",
            EventKind::ActionRan { .. } => "action_ran",
            EventKind::AppInstalled { .. } => "app_installed",
            EventKind::AppUpdated { .. } => "app_updated",
            EventKind::AppRemoved { .. } => "app_removed",
            EventKind::AppStateChanged { .. } => "app_state_changed",
            EventKind::TaskFinished { .. } => "task_finished",
            EventKind::AttentionChanged { .. } => "attention_changed",
            EventKind::AppEvent { .. } => "app_event",
            EventKind::RequestChanged { .. } => "request_changed",
            EventKind::DeviceMoved { .. } => "device_moved",
            EventKind::Message { .. } => "message",
            EventKind::DeviceAdmitted { .. } => "device_admitted",
            EventKind::DeviceAsking { .. } => "device_asking",
            EventKind::PasswordChanged { .. } => "password_changed",
            EventKind::SecondFactorChanged { .. } => "second_factor_changed",
            EventKind::Unknown => "unknown",
        }
    }

    /// The group a person reads and clears its notices in: one of
    /// [`NOTICE_GROUPS`], by the event's name.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::events::{notice_group, NOTICE_GROUPS};
    ///
    /// assert_eq!(notice_group("device_admitted"), "access");
    /// assert_eq!(notice_group("app_updated"), "apps");
    /// assert_eq!(notice_group("something_newer"), "other");
    /// assert!(NOTICE_GROUPS.contains(&"access"));
    /// ```
    #[must_use]
    pub fn group(&self) -> &'static str {
        notice_group(self.slug())
    }
}

/// The groups notices are read and cleared in, in the order they are told.
pub const NOTICE_GROUPS: [&str; 13] = [
    "asking", "access", "account", "upkeep", "services", "network", "tasks", "media", "messages",
    "app_news", "apps", "actions", "other",
];

/// The name of every event, as [`EventKind::slug`] gives it, with the
/// group of its notices.
pub const NOTICE_GROUP_OF: [(&str, &str); 16] = [
    ("health_changed", "services"),
    ("action_ran", "actions"),
    ("app_installed", "apps"),
    ("app_updated", "apps"),
    ("app_removed", "apps"),
    ("app_state_changed", "apps"),
    ("task_finished", "tasks"),
    ("attention_changed", "upkeep"),
    ("app_event", "app_news"),
    ("request_changed", "media"),
    ("device_moved", "network"),
    ("message", "messages"),
    ("device_admitted", "access"),
    ("device_asking", "asking"),
    ("password_changed", "account"),
    ("second_factor_changed", "account"),
];

/// The group of the notices of the event called `slug`; `other` for a name
/// this build does not know.
#[must_use]
pub fn notice_group(slug: &str) -> &'static str {
    NOTICE_GROUP_OF
        .iter()
        .find(|(name, _)| *name == slug)
        .map_or("other", |(_, group)| group)
}

/// One event of the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Event {
    /// Its place in the log, from 1, never reused.
    pub seq: u64,
    /// When it was appended, RFC 3339 in UTC.
    pub at: String,
    /// What happened.
    #[serde(flatten)]
    pub kind: EventKind,
}

/// What a person may subscribe to. Nobody is subscribed to anything by
/// default: nobody receives a notification they did not ask for.
///
/// Written `health`, `actions`, `apps`, `tasks`, `attention`, `media` or
/// `app:<id>`.
///
/// # Examples
///
/// ```
/// use paapeos_core::events::Topic;
///
/// let topic: Topic = "app:personal-finance".parse()?;
/// assert_eq!(topic.to_string(), "app:personal-finance");
/// assert!("everything".parse::<Topic>().is_err());
/// # Ok::<(), paapeos_core::events::TopicError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Topic {
    /// A service or an app changed health.
    Health,
    /// An audited action ended.
    Actions,
    /// Apps were installed, updated, removed, enabled or disabled.
    Apps,
    /// A task of the pool finished.
    Tasks,
    /// Something began to need attention, or is over; or a device of the
    /// network is joined elsewhere than it was.
    Attention,
    /// A title was asked for, arrived or got stuck.
    Media,
    /// The events of one app, when it was granted `notify`.
    App(AppId),
    /// What one app says to this person alone (ADR 87). No event has it: it
    /// is the person's own yes, without which nothing of it reaches them.
    Mine(AppId),
    /// A topic this build does not know, read from a newer server (at most
    /// 64 characters of it). A person cannot subscribe to it here.
    Unknown(String),
}

/// The topics that are not about one app.
pub const TOPICS: [Topic; 6] = [
    Topic::Health,
    Topic::Actions,
    Topic::Apps,
    Topic::Tasks,
    Topic::Attention,
    Topic::Media,
];

/// A text that is not a topic.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("\"{0}\" is not a topic: health, actions, apps, tasks, attention, media, app:<app id> or mine:<app id>")]
pub struct TopicError(pub String);

impl std::str::FromStr for Topic {
    type Err = TopicError;

    fn from_str(text: &str) -> Result<Topic, TopicError> {
        match text {
            "health" => Ok(Topic::Health),
            "actions" => Ok(Topic::Actions),
            "apps" => Ok(Topic::Apps),
            "tasks" => Ok(Topic::Tasks),
            "attention" => Ok(Topic::Attention),
            "media" => Ok(Topic::Media),
            _ => {
                let of = |start: &str| AppId::new(text.strip_prefix(start)?).ok();
                of("app:")
                    .map(Topic::App)
                    .or_else(|| of("mine:").map(Topic::Mine))
                    .ok_or_else(|| TopicError(text.chars().take(64).collect()))
            }
        }
    }
}

impl fmt::Display for Topic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Topic::Health => f.write_str("health"),
            Topic::Actions => f.write_str("actions"),
            Topic::Apps => f.write_str("apps"),
            Topic::Tasks => f.write_str("tasks"),
            Topic::Attention => f.write_str("attention"),
            Topic::Media => f.write_str("media"),
            Topic::App(id) => write!(f, "app:{id}"),
            Topic::Mine(id) => write!(f, "mine:{id}"),
            Topic::Unknown(text) => f.write_str(text),
        }
    }
}

impl Serialize for Topic {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Topic {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Topic, D::Error> {
        let text = String::deserialize(deserializer)?;
        Ok(text
            .parse()
            .unwrap_or_else(|TopicError(cut)| Topic::Unknown(cut)))
    }
}

/// The most topics one person subscribes to.
pub const SUBSCRIPTIONS_MAX: usize = 64;

/// One notification of one person: an event they subscribed to, and
/// whether they read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Notification {
    /// Its id: the event's sequence number, unique per person.
    pub id: u64,
    /// Whether the person read it.
    pub read: bool,
    /// What happened.
    pub event: Event,
}

/// A page of the event log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct EventPage {
    /// The events after the cursor asked for, oldest first.
    pub events: Vec<Event>,
    /// The cursor to ask with next: the last event's `seq`, or the cursor
    /// given when there was nothing new.
    pub next: u64,
    /// How many events after the cursor were dropped by the retention
    /// before they could be read. Zero when nothing was missed.
    pub missed: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_notice_group_is_listed_and_has_a_name_in_every_language() {
        use crate::presentation::i18n::{I18n, Lang};
        let texts = I18n::load().unwrap();
        for (_, group) in NOTICE_GROUP_OF {
            assert!(NOTICE_GROUPS.contains(&group), "{group}");
        }
        for group in NOTICE_GROUPS {
            for lang in Lang::ALL {
                let key = format!("notices.group.{group}");
                assert!(texts.has(lang, &key), "{key} in {lang:?}");
            }
        }
        assert_eq!(EventKind::Unknown.group(), "other");
    }

    #[test]
    fn events_serialize_flat_with_their_kind() {
        let event = Event {
            seq: 7,
            at: "2026-12-15T10:00:00Z".to_string(),
            kind: EventKind::HealthChanged {
                subject: "metrics".to_string(),
                from: Health::Up,
                to: Health::Down,
            },
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["kind"], "health_changed");
        assert_eq!(json["seq"], 7);
        assert_eq!(json["to"], "down");
        let back: Event = serde_json::from_value(json).unwrap();
        assert_eq!(back, event);
        assert_eq!(event.kind.topic(), Some(Topic::Health));
        assert_eq!(event.kind.slug(), "health_changed");
    }

    #[test]
    fn what_a_newer_server_writes_still_reads() {
        let page: EventPage = serde_json::from_str(
            r#"{"events": [
                {"seq": 1, "at": "2026-12-15T10:00:00Z", "kind": "task_finished", "task": 3, "state": "failed"},
                {"seq": 2, "at": "2026-12-15T10:00:01Z", "kind": "backup_done", "size": 12}
            ], "next": 2, "missed": 0, "cursor_hint": "x"}"#,
        )
        .unwrap();
        assert_eq!(page.events[1].kind, EventKind::Unknown);
        assert_eq!(page.events[1].kind.topic(), None);
        let topics: Vec<Topic> = serde_json::from_str(r#"["health", "backups"]"#).unwrap();
        assert_eq!(topics[1], Topic::Unknown("backups".into()));
        assert!(
            "backups".parse::<Topic>().is_err(),
            "but nobody subscribes to it"
        );
    }

    #[test]
    fn topics_round_trip_and_refuse_the_rest() {
        for text in [
            "health",
            "actions",
            "apps",
            "tasks",
            "attention",
            "media",
            "app:wiki",
        ] {
            let topic: Topic = text.parse().unwrap();
            assert_eq!(topic.to_string(), text);
        }
        for bad in ["", "app:", "app:../x", "APPS", "app:Wiki", "all"] {
            assert!(bad.parse::<Topic>().is_err(), "{bad}");
        }
        let long = "x".repeat(10_000);
        assert!(long.parse::<Topic>().unwrap_err().0.len() <= 64);
    }

    #[test]
    fn what_needs_attention_is_an_event_of_its_own_topic() {
        let kind = EventKind::AttentionChanged {
            key: "storage-nas-sdb".to_string(),
            what: AttentionKind::Storage,
            severity: Health::Down,
            title: "nas · sdb".to_string(),
            detail: "Disk 8TB".to_string(),
            module: Module::Storage,
            source: Some("metrics".to_string()),
            over: false,
            since: None,
            about: None,
        };
        assert_eq!(kind.topic(), Some(Topic::Attention));
        assert_eq!(kind.slug(), "attention_changed");
        let mut json = serde_json::to_value(&kind).unwrap();
        assert_eq!(json["kind"], "attention_changed");
        assert_eq!(json["what"], "storage");
        // A kind of problem from a newer server is still an event to read.
        json["what"] = "earthquake".into();
        json.as_object_mut().unwrap().remove("source");
        let read: EventKind = serde_json::from_value(json).unwrap();
        assert!(matches!(
            read,
            EventKind::AttentionChanged {
                what: AttentionKind::Other,
                source: None,
                ..
            }
        ));
    }

    #[test]
    fn a_request_is_an_event_of_films_and_series_and_a_message_has_a_place() {
        let kind = EventKind::RequestChanged {
            source: "asks".into(),
            request: "42".into(),
            title: "A Film".into(),
            what: "movie".into(),
            state: "available".into(),
        };
        assert_eq!(kind.topic(), Some(Topic::Media));
        assert_eq!(kind.slug(), "request_changed");
        let json = serde_json::to_value(&kind).unwrap();
        assert_eq!(json["kind"], "request_changed");
        assert_eq!(serde_json::from_value::<EventKind>(json).unwrap(), kind);

        // One written before messages had a place still reads.
        let mut json = serde_json::json!({ "kind": "message", "message_kind": "notice",
            "priority": "normal", "subject": "s", "text": "t", "source": "x", "delivery": 1 });
        let place = |json: &serde_json::Value| match serde_json::from_value(json.clone()).unwrap() {
            EventKind::Message { place, .. } => place,
            other => panic!("{other:?}"),
        };
        assert_eq!(place(&json), None);
        json["place"] = serde_json::json!({ "kind": "media_requests" });
        assert_eq!(place(&json), Some(Target::MediaRequests));
        json["place"] = serde_json::json!({ "kind": "of_a_newer_server", "id": 3 });
        assert_eq!(place(&json), Some(Target::Unknown));
    }

    #[test]
    fn app_events_go_to_the_app_s_topic() {
        let kind = EventKind::AppEvent {
            app: AppId::new("wiki").unwrap(),
            event: LocalId::new("page_changed").unwrap(),
            key: "home".to_string(),
            text: "The home page changed.".to_string(),
            severity: Severity::Info,
            resolved: false,
            url: None,
        };
        assert_eq!(kind.topic(), Some(Topic::App(AppId::new("wiki").unwrap())));
    }
}
