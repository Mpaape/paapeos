//! The event bus's subscriber that turns events into messages, by the
//! rules of `[[comms.events]]`.

use super::{Comms, CommsError};
use crate::events::{app_may_notify, spoken, Bus, Readers, PAGE_MAX};
use crate::screens::machines::lasting;
use paapeos_core::comms::{
    EventRule, Message, MessageKind, Priority, Recipient, SUBJECT_MAX, TEXT_MAX,
};
use paapeos_core::events::{Event, EventKind};
use paapeos_core::model::{time, Health};
use paapeos_core::ports::{AppStore, ProviderError, ProviderResult, StateStore};
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::{I18n, Lang, TextKey};
use std::collections::HashMap;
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
pub(crate) fn clean(text: &str, max: usize) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect();
    cleaned.trim().to_string()
}

/// `template` with each `{name}` replaced by its value, in one pass: a value
/// that looks like a placeholder stays as it is.
pub(crate) fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let (before, from) = rest.split_at(open);
        out.push_str(before);
        let named = values.iter().find_map(|(name, value)| {
            let after = from[1..].strip_prefix(name)?.strip_prefix('}')?;
            Some((*value, after))
        });
        rest = match named {
            Some((value, after)) => {
                out.push_str(value);
                after
            }
            None => {
                out.push('{');
                &from[1..]
            }
        };
    }
    out.push_str(rest);
    out
}

/// The subject and text of a message about `event`, in `lang`.
#[must_use]
pub fn describe(event: &Event, i18n: &I18n, lang: Lang) -> Option<(String, String)> {
    let t = |key: &str| i18n.t(lang, key).to_string();
    let at = moment(lang, &event.at);
    let say = |of: &str, values: &[(&str, &str)]| {
        let mut values = values.to_vec();
        values.push(("at", &at));
        let write = |part| fill(i18n.t(lang, &format!("event.{of}.{part}")), &values);
        (write("subject"), write("text"))
    };
    let (subject, text) = match &event.kind {
        EventKind::HealthChanged { subject, from, to } => say(
            "health",
            &[
                ("subject", subject),
                ("from", &t(from.text_key())),
                ("to", &t(to.text_key())),
            ],
        ),
        EventKind::ActionRan {
            action,
            target,
            actor,
            outcome,
        } => say(
            "action",
            &[
                ("action", action),
                ("target", target),
                ("actor", actor),
                (
                    "outcome",
                    &t(&format!("event.action.outcome.{}", outcome.slug())),
                ),
            ],
        ),
        EventKind::AppInstalled {
            app,
            version,
            actor,
        } => say(
            "app_installed",
            &[
                ("app", app.as_str()),
                ("version", &version.to_string()),
                ("actor", actor),
            ],
        ),
        EventKind::AppUpdated {
            app,
            from,
            to,
            actor,
        } => say(
            "app_updated",
            &[
                ("app", app.as_str()),
                ("from", &from.to_string()),
                ("to", &to.to_string()),
                ("actor", actor),
            ],
        ),
        EventKind::AppRemoved { app, actor } => {
            say("app_removed", &[("app", app.as_str()), ("actor", actor)])
        }
        EventKind::AppStateChanged {
            app,
            enabled,
            actor,
        } => say(
            if *enabled {
                "app_enabled"
            } else {
                "app_disabled"
            },
            &[("app", app.as_str()), ("actor", actor)],
        ),
        EventKind::TaskFinished { task, state } => say(
            "task",
            &[
                ("task", &task.to_string()),
                ("state", i18n.known(lang, "pool.task", state)),
            ],
        ),
        EventKind::AttentionChanged {
            what,
            title,
            detail,
            module,
            over,
            since,
            ..
        } => {
            let title = clean(title, 150);
            let about = match clean(detail, 2000) {
                detail if detail.is_empty() => title.clone(),
                detail => format!("{title}: {detail}"),
            };
            let (subject, mut text) = say(
                if *over { "attention_over" } else { "attention" },
                &[
                    ("what", &t(what.text_key())),
                    ("title", &title),
                    ("about", &about),
                    ("module", &t(module.text_key())),
                ],
            );
            // Never how long it lasts so far: the message is read later.
            let began = since.as_deref().and_then(time::unix);
            if let Some((since, began)) = since.as_deref().zip(began) {
                let ended = time::unix(&event.at).unwrap_or(began);
                let lasted = lasting(i18n, lang, ended.saturating_sub(began));
                let since = moment(lang, since);
                let key = if *over {
                    "event.attention.lasted"
                } else {
                    "event.attention.began"
                };
                let values = [("since", since.as_str()), ("time", lasted.as_str())];
                text.push('\n');
                text.push_str(&fill(i18n.t(lang, key), &values));
            }
            (subject, text)
        }
        EventKind::AppEvent {
            app,
            event: id,
            text,
            resolved,
            url,
            ..
        } => {
            let of = if *resolved { "app_resolved" } else { "app" };
            let with = |max| {
                let text = clean(text, max);
                say(
                    of,
                    &[
                        ("app", app.as_str()),
                        ("event", id.as_str()),
                        ("text", &text),
                    ],
                )
            };
            let (subject, _) = with(150);
            let (_, mut text) = with(2000);
            if let Some(url) = url {
                text.push('\n');
                text.push_str(&clean(url, 500));
            }
            (subject, text)
        }
        EventKind::RequestChanged { title, state, .. } => {
            let state = match state.as_str() {
                "asked" | "partial" | "stuck" | "available" | "declined" | "failed" => state,
                // A step this build does not tell.
                _ => return None,
            };
            say(
                &format!("request.{state}"),
                &[("title", &clean(title, 150))],
            )
        }
        EventKind::DeviceMoved { device, from, to } => {
            let list = |all: &[String]| {
                let all: Vec<String> = all.iter().map(|one| clean(one, 64)).collect();
                all.join(", ")
            };
            let (from, to) = (list(from), list(to));
            let of = match (from.is_empty(), to.is_empty()) {
                (false, false) => "moved",
                (false, true) => "moved_from",
                _ => "moved_to",
            };
            say(
                of,
                &[("device", &clean(device, 64)), ("from", &from), ("to", &to)],
            )
        }
        EventKind::Message { .. }
        | EventKind::DeviceAdmitted { .. }
        | EventKind::DeviceAsking { .. }
        | EventKind::PasswordChanged { .. }
        | EventKind::SecondFactorChanged { .. }
        | EventKind::Unknown => return None,
    };
    Some((
        clean(&subject, SUBJECT_MAX),
        text.chars().take(TEXT_MAX / 4).collect(),
    ))
}

/// The moment `at`, RFC 3339, on the clock of the server, with how far that
/// is from UTC: a message is written before anybody reads it, and no reader's
/// time zone is known. A text that is no moment stays as it is.
pub(crate) fn moment(lang: Lang, at: &str) -> String {
    let Ok(moment) = at.parse::<jiff::Timestamp>() else {
        return at.to_string();
    };
    let here = moment.to_zoned_datetime(jiff::tz::TimeZone::system());
    let day = here.strftime("%Y-%m-%d").to_string();
    let day = format::day(lang, &day).unwrap_or(day);
    let hour = here.strftime("%H:%M (UTC%:z)").to_string();
    format!("{day}, {}", hour.replace("+00:00", ""))
}

/// How loud `rule` tells `event` (ADR 63): what is down as loud as the rule
/// says, what is only degraded one step below, and what came back quietly,
/// whatever the rule says. Every other event is told as the rule says.
fn loudness(event: &EventKind, rule: &EventRule) -> (MessageKind, Priority) {
    let now = match event {
        EventKind::HealthChanged { to, .. } => *to,
        EventKind::AttentionChanged { over: true, .. } => Health::Up,
        EventKind::AttentionChanged { severity, .. } => *severity,
        _ => return (rule.kind, rule.priority),
    };
    match now {
        Health::Down => (rule.kind, rule.priority),
        Health::Degraded => (rule.kind, rule.priority.quieter()),
        Health::Up | Health::Unknown => (MessageKind::Notice, Priority::Low),
    }
}

/// How loud `rule` told what `event` ends, when it ends something: the word
/// that it passed goes where that was sent, however quiet it is.
fn begun(event: &EventKind, rule: &EventRule) -> Option<(MessageKind, Priority)> {
    let was = match event {
        EventKind::HealthChanged {
            from,
            to: Health::Up,
            ..
        } => *from,
        EventKind::AttentionChanged {
            over: true,
            severity,
            ..
        } => *severity,
        _ => return None,
    };
    match was {
        Health::Down => Some((rule.kind, rule.priority)),
        Health::Degraded => Some((rule.kind, rule.priority.quieter())),
        Health::Up | Health::Unknown => None,
    }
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
            readers: Arc::new(Readers::new(None, apps.clone())),
            apps,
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
        let rules: Vec<(usize, &EventRule)> = settings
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
        let (texts, language) = self.comms.words();
        let Some((subject, text)) = describe(event, texts, language) else {
            return Ok(0);
        };
        let source = match &event.kind {
            EventKind::AppEvent { app, .. } => format!("app:{app}"),
            _ => "events".to_string(),
        };
        let mut published = 0;
        let mut news: HashMap<String, bool> = HashMap::new();
        let at = time::unix(&event.at).unwrap_or(0);
        for (index, rule) in rules {
            let (kind, priority) = loudness(&event.kind, rule);
            for recipient in rule.recipients() {
                let reader = self.readers.recipient(match &recipient {
                    Recipient::User(name) => Some(name),
                    Recipient::Address(_) => None,
                });
                let told = matches!(&recipient, Recipient::User(name) if self
                    .readers
                    .knows_already(&self.readers.centre_of(name), &event.kind));
                if told || !self.readers.tells(&reader, &event.kind).await? {
                    continue;
                }
                // Once for each recipient, however many rules name them.
                let who = format!("relay/{recipient}");
                let is_news = match news.get(&who) {
                    Some(is_news) => *is_news,
                    None => {
                        let state = self.state.as_ref();
                        let is_news = spoken::is_news(state, &who, &event.kind, at).await?;
                        news.insert(who, is_news);
                        is_news
                    }
                };
                if !is_news {
                    continue;
                }
                let message = Message {
                    kind,
                    priority,
                    recipient,
                    subject: subject.clone(),
                    text: text.clone(),
                    html: None,
                    dedup_key: Some(format!("event:{}:{index}", event.seq)),
                    place: None,
                };
                let begun = begun(&event.kind, rule);
                match self.comms.publish_after(&source, message, begun).await {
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
