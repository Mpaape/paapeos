//! The reader's own notifications, the newest first, and under them what
//! they choose to be told of (ADR 15, 63).

use super::{duration, Texts};
use crate::comms::describe;
use paapeos_core::events::{Event, EventKind, Notification, Topic};
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::ui::{
    Block, Card, CardStyle, Choice, Command, Field, FieldKind, Screen, Status, Target, Tone,
};

/// What is newer than this is listed first, in seconds: the reader's own day
/// is not known here.
const RECENT: u64 = 86_400;

/// What the place shows of one person's notifications.
pub struct Notices {
    /// The newest ones; `None` when they could not be read.
    pub listed: Option<Vec<Notification>>,
    /// Each topic the reader may choose, and whether they are told of it.
    pub choices: Vec<(Topic, bool)>,
    /// Whether the reader is a device approved with a code, which has
    /// notifications of its own.
    pub its_own: bool,
    /// Now, in seconds since 1970.
    pub now: u64,
}

fn sentence(tone: Tone, text: String) -> Block {
    Block::Notice {
        title: String::new(),
        tone,
        text,
        detail: None,
        code: None,
    }
}

/// Whether what happened waits for somebody.
fn needs(event: &EventKind) -> bool {
    match event {
        EventKind::HealthChanged { to, .. } => matches!(to, Health::Down | Health::Degraded),
        EventKind::AttentionChanged { over, .. } => !over,
        EventKind::TaskFinished { state, .. } => state != "succeeded" && state != "cancelled",
        EventKind::RequestChanged { state, .. } => {
            matches!(state.as_str(), "stuck" | "declined" | "failed")
        }
        EventKind::DeviceAsking { over, .. } => !over,
        _ => false,
    }
}

/// Where a notice leads, when it is to a place the reader may open.
fn place(tx: &Texts, event: &EventKind) -> Option<Target> {
    let target = match event {
        EventKind::Message { place, .. } => place.clone()?,
        EventKind::TaskFinished { task, .. } => Target::Task {
            task: paapeos_core::pool::TaskId(*task),
        },
        EventKind::AttentionChanged { module, .. } => Target::Module { module: *module },
        EventKind::HealthChanged { subject, .. } if !subject.starts_with("app:") => {
            Target::Module {
                module: Module::Services,
            }
        }
        EventKind::RequestChanged { .. } => Target::MediaRequests,
        _ => return None,
    };
    let opens = target != Target::Unknown
        && tx
            .asker
            .principal()
            .is_some_and(|who| who.role.reaches(target.audience()));
    opens.then_some(target)
}

/// What happened, in one line; `None` for what this build cannot say.
fn line(tx: &Texts, event: &Event) -> Option<String> {
    match &event.kind {
        EventKind::Message { subject, text, .. } => Some(if subject.is_empty() {
            text.clone()
        } else {
            subject.clone()
        }),
        EventKind::DeviceAdmitted { text, .. } | EventKind::DeviceAsking { text, .. } => {
            Some(text.clone())
        }
        _ => describe(event, tx.i18n, tx.lang).map(|(subject, _)| subject),
    }
}

fn card(tx: &Texts, now: u64, one: &Notification) -> Option<Card> {
    let status = (!one.read).then(|| {
        let (health, key) = if needs(&one.event.kind) {
            (Health::Degraded, "notices.needs")
        } else {
            (Health::Up, "notices.new")
        };
        Status {
            health,
            label: tx.t(key),
        }
    });
    let ago = time::unix(&one.event.at).map(|at| {
        tx.t("pool.ago")
            .replace("{time}", &duration(now.saturating_sub(at)))
    });
    Some(Card {
        title: line(tx, &one.event)?,
        subtitle: ago,
        status,
        target: place(tx, &one.event.kind),
        // Answered on a page of its own, which is no screen of blocks.
        url: matches!(one.event.kind, EventKind::DeviceAsking { over: false, .. })
            .then(|| "/device".to_string()),
        ..Card::default()
    })
}

/// The choices: yes or no for each topic, sent together.
fn choices(tx: &Texts, notices: &Notices) -> Block {
    let films = notices
        .choices
        .iter()
        .any(|(topic, _)| *topic == Topic::Media);
    let fields = notices.choices.iter().map(|(topic, on)| Field {
        value: if *on { "yes" } else { "no" }.to_owned(),
        hint: Some(tx.t(&format!("notices.topic.{topic}.brings"))),
        required: true,
        ..Field::new(
            topic.to_string(),
            tx.t(&format!("notices.topic.{topic}")),
            FieldKind::Choice {
                options: vec![
                    Choice::new("yes", tx.t("notices.yes")),
                    Choice::new("no", tx.t("notices.no")),
                ],
            },
        )
    });
    Block::Form {
        title: tx.t("notices.choose"),
        // On a device with notices of its own the sentence above says where.
        note: (films && !notices.its_own).then(|| tx.t("notices.your_requests")),
        command: Command::call("notifications_choose", serde_json::json!({}))
            .then(Target::Notifications),
        fields: fields.collect(),
        submit: tx.t("notices.save"),
        error: None,
    }
}

/// The place of a person's notifications.
#[must_use]
pub fn screen(tx: &Texts, notices: &Notices) -> Screen {
    let mut blocks = Vec::new();
    if notices.its_own {
        blocks.push(sentence(Tone::Empty, tx.t("notices.its_own")));
    }
    match &notices.listed {
        None => blocks.push(sentence(Tone::Failed, tx.t("notices.unread"))),
        Some(listed) if listed.is_empty() => {
            blocks.push(sentence(Tone::Empty, tx.t("notices.none")));
        }
        Some(listed) => {
            let (recent, before): (Vec<_>, Vec<_>) = listed.iter().partition(|one| {
                time::unix(&one.event.at).is_some_and(|at| notices.now.saturating_sub(at) < RECENT)
            });
            for (key, group) in [("notices.recent", recent), ("notices.before", before)] {
                let cards: Vec<Card> = group
                    .into_iter()
                    .filter_map(|one| card(tx, notices.now, one))
                    .collect();
                if !cards.is_empty() {
                    blocks.push(Block::Cards {
                        title: tx.t(key),
                        style: CardStyle::News,
                        cards,
                    });
                }
            }
            if tx.asker.is_person() && listed.iter().any(|one| !one.read) {
                blocks.push(Block::Form {
                    title: String::new(),
                    note: None,
                    command: Command::call("notifications_read", serde_json::json!({}))
                        .then(Target::Notifications),
                    fields: Vec::new(),
                    submit: tx.t("notices.mark_read"),
                    error: None,
                });
            }
        }
    }
    if !notices.choices.is_empty() {
        blocks.push(choices(tx, notices));
    }
    Screen {
        module: Module::Overview,
        title: tx.t("shell.notifications"),
        blocks,
    }
}
