//! The event bus's subscriber that turns events into messages, by the
//! rules of `[[comms.events]]`.

use super::{Comms, CommsError};
use crate::events::{app_may_notify, Bus, Readers, PAGE_MAX};
use paapeos_core::comms::{Message, Recipient, SUBJECT_MAX, TEXT_MAX};
use paapeos_core::events::{Event, EventKind};
use paapeos_core::ports::{AppStore, ProviderError, ProviderResult, StateStore};
use std::sync::Arc;
use std::time::Duration;

/// Where the relay keeps its cursor in the state store.
pub const CURSOR_KEY: &str = "comms/events/cursor";

/// Reads the event log from its own cursor and publishes one message per
/// matching rule and recipient. An app's event only becomes a message
/// while the app is enabled, granted `notify`, and declares the event
/// `notify = "opt_in"`: the notification centre's rule.
///
/// With the [readers](Self::with_readers), a recipient is told only what the
/// rules of `[access]` let them know (ADR 49). An address is nobody paapeOS
/// knows: it is told nothing of what has a rule.
///
/// Each message's deduplication key names the event and the rule, so an
/// event read again after a restart (the cursor is saved after the page)
/// does not send twice. The first run starts at the log's end: turning
/// `[comms]` on does not send the past.
pub struct EventRelay {
    comms: Arc<Comms>,
    bus: Arc<Bus>,
    state: Arc<dyn StateStore>,
    apps: Option<Arc<dyn AppStore>>,
    readers: Arc<Readers>,
}

/// One line of an event, cleaned of control characters and cut to `max`
/// characters: what an app wrote is data, not markup.
fn clean(text: &str, max: usize) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect();
    cleaned.trim().to_string()
}

/// The subject and text of a message about `event`.
#[must_use]
pub fn describe(event: &Event) -> Option<(String, String)> {
    let (subject, text) = match &event.kind {
        EventKind::HealthChanged { subject, from, to } => (
            format!("{subject} is {}", to.slug()),
            format!(
                "{subject} went from {} to {} at {}.",
                from.slug(),
                to.slug(),
                event.at
            ),
        ),
        EventKind::ActionRan {
            action,
            target,
            actor,
            outcome,
        } => (
            format!("{action} {}", outcome.slug()),
            format!(
                "{actor} asked for {action} on {target}: {} at {}.",
                outcome.slug(),
                event.at
            ),
        ),
        EventKind::AppInstalled {
            app,
            version,
            actor,
        } => (
            format!("App {app} installed"),
            format!("{actor} installed {app} {version} at {}.", event.at),
        ),
        EventKind::AppUpdated {
            app,
            from,
            to,
            actor,
        } => (
            format!("App {app} updated"),
            format!("{actor} updated {app} from {from} to {to} at {}.", event.at),
        ),
        EventKind::AppRemoved { app, actor } => (
            format!("App {app} removed"),
            format!("{actor} removed {app} at {}.", event.at),
        ),
        EventKind::AppStateChanged {
            app,
            enabled,
            actor,
        } => (
            format!(
                "App {app} {}",
                if *enabled { "enabled" } else { "disabled" }
            ),
            format!(
                "{actor} {} {app} at {}.",
                if *enabled { "enabled" } else { "disabled" },
                event.at
            ),
        ),
        EventKind::TaskFinished { task, state } => (
            format!("Task {task} {state}"),
            format!("Task {task} of the pool ended {state} at {}.", event.at),
        ),
        EventKind::AppEvent {
            app,
            event: id,
            text,
            resolved,
            url,
            ..
        } => (
            format!(
                "{app}: {}{}",
                clean(text, 150),
                if *resolved { " (resolved)" } else { "" }
            ),
            format!(
                "{app} reported {id}{}: {}{}",
                if *resolved { ", now resolved" } else { "" },
                clean(text, 2000),
                url.as_ref()
                    .map(|url| format!("\n{}", clean(url, 500)))
                    .unwrap_or_default()
            ),
        ),
        EventKind::Message { .. } | EventKind::DeviceAdmitted { .. } | EventKind::Unknown => {
            return None
        }
    };
    Some((
        clean(&subject, SUBJECT_MAX),
        text.chars().take(TEXT_MAX / 4).collect(),
    ))
}

impl EventRelay {
    /// A relay of `bus` into `comms`, keeping its cursor in `state`; `apps`
    /// says which apps may notify (none without it).
    #[must_use]
    pub fn new(
        comms: Arc<Comms>,
        bus: Arc<Bus>,
        state: Arc<dyn StateStore>,
        apps: Option<Arc<dyn AppStore>>,
    ) -> EventRelay {
        EventRelay {
            comms,
            bus,
            state,
            apps,
            readers: Arc::default(),
        }
    }

    /// Whom an event may be told to, shared with the notification centre.
    #[must_use]
    pub fn with_readers(mut self, readers: Arc<Readers>) -> EventRelay {
        self.readers = readers;
        self
    }

    async fn cursor(&self) -> ProviderResult<u64> {
        match self.state.get(CURSOR_KEY).await? {
            Some(bytes) => {
                let bytes: [u8; 8] = bytes.try_into().map_err(|_| {
                    ProviderError::Invalid("comms: the event cursor is damaged".into())
                })?;
                Ok(u64::from_be_bytes(bytes))
            }
            None => {
                let last = self.bus.last();
                self.save(last).await?;
                Ok(last)
            }
        }
    }

    async fn save(&self, cursor: u64) -> ProviderResult<()> {
        self.state
            .put(CURSOR_KEY, cursor.to_be_bytes().to_vec())
            .await
    }

    /// Publishes the messages of one event.
    async fn relay(&self, event: &Event) -> ProviderResult<usize> {
        let Some(topic) = event.kind.topic() else {
            return Ok(0);
        };
        let settings = self.comms.settings();
        let rules: Vec<(usize, &paapeos_core::comms::EventRule)> = settings
            .events
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.topics.contains(&topic))
            .collect();
        if rules.is_empty() {
            return Ok(0);
        }
        if let EventKind::AppEvent { app, event: id, .. } = &event.kind {
            let allowed = match &self.apps {
                Some(apps) => app_may_notify(apps.as_ref(), app, id.as_str()).await?,
                None => false,
            };
            if !allowed {
                return Ok(0);
            }
        }
        let Some((subject, text)) = describe(event) else {
            return Ok(0);
        };
        let source = match &event.kind {
            EventKind::AppEvent { app, .. } => format!("app:{app}"),
            _ => "events".to_string(),
        };
        let mut published = 0;
        for (index, rule) in rules {
            for recipient in rule.recipients() {
                let reader = self.readers.recipient(match &recipient {
                    Recipient::User(name) => Some(name),
                    Recipient::Address(_) => None,
                });
                if !self.readers.tells(&reader, &event.kind).await? {
                    continue;
                }
                let message = Message {
                    kind: rule.kind,
                    priority: rule.priority,
                    recipient,
                    subject: subject.clone(),
                    text: text.clone(),
                    html: None,
                    dedup_key: Some(format!("event:{}:{index}", event.seq)),
                };
                match self.comms.publish(&source, message).await {
                    Ok(_) => published += 1,
                    Err(CommsError::Refused(_)) => {}
                    Err(CommsError::Unavailable(message)) => {
                        return Err(ProviderError::Unreachable(message))
                    }
                }
            }
        }
        Ok(published)
    }

    /// Relays every event after the cursor, page by page; returns how many
    /// messages were published.
    ///
    /// # Errors
    ///
    /// When the log, the state store or the outbox cannot be used; the
    /// next call goes on from the last saved cursor.
    pub async fn catch_up(&self) -> ProviderResult<usize> {
        let mut published = 0;
        loop {
            let after = self.cursor().await?;
            let page = self.bus.read(after, PAGE_MAX).await?;
            if page.events.is_empty() {
                if page.next != after {
                    self.save(page.next).await?;
                }
                return Ok(published);
            }
            for event in &page.events {
                published += self.relay(event).await?;
            }
            self.save(page.next).await?;
        }
    }

    /// Relays events as they come, until the bus is gone. Errors are
    /// retried after `retry`.
    pub async fn run(self: Arc<EventRelay>, retry: Duration) {
        let mut latest = self.bus.watch();
        loop {
            latest.borrow_and_update();
            if self.catch_up().await.is_err() {
                tokio::time::sleep(retry).await;
                continue;
            }
            if latest.changed().await.is_err() {
                return;
            }
        }
    }
}
