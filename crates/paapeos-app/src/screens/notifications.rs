//! What the reader chooses to be told of, as switches, and under it their
//! own notifications: a group for each kind of thing, the group told of last
//! first, each cleared as a whole (ADR 15, 63).

use super::Texts;
use crate::actions::catalog::{DEVICE_ACCESS_UNDO, DEVICE_REQUEST_DENY};
use crate::comms::describe;
use crate::device_login::REQUEST_TTL;
use crate::device_notices::client_of;
use paapeos_core::apps::AppId;
use paapeos_core::events::{Event, EventKind, Notification, Topic};
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{
    Action, Block, Card, CardCommand, CardStyle, Choice, Command, Field, FieldKind, Screen, Since,
    Status, Target, Tone,
};

/// How many notices of one group the place lists: its heading counts them
/// all.
const LISTED: usize = 5;

/// An installed app the reader may be told of.
pub struct AppNews {
    /// Its id.
    pub app: AppId,
    /// Its name, in the reader's language.
    pub name: String,
    /// Whether they are told what it tells everybody.
    pub news: bool,
    /// Whether they are told what it tells them alone; `None` when it may not.
    pub mine: Option<bool>,
}

/// What the place shows of one person's notifications.
pub struct Notices {
    /// The newest ones; `None` when they could not be read.
    pub listed: Option<Vec<Notification>>,
    /// Each topic the reader may choose, and whether they are told of it.
    pub choices: Vec<(Topic, bool)>,
    /// The installed apps they may be told of.
    pub apps: Vec<AppNews>,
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
        EventKind::DeviceMoved { .. } => Target::Network {
            tab: paapeos_core::shell::launcher::NetworkTab::Map,
        },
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
        EventKind::PasswordChanged { subject, .. }
        | EventKind::SecondFactorChanged { subject, .. } => Some(subject.clone()),
        _ => describe(event, tx.i18n, tx.lang).map(|(subject, _)| subject),
    }
}

/// What an app wrote to this reader: its subject is the event's title, and
/// the words are here and nowhere else. So is what was done to their password.
fn told(event: &EventKind) -> Vec<String> {
    match event {
        EventKind::PasswordChanged { text, .. } | EventKind::SecondFactorChanged { text, .. } => {
            vec![text.clone()]
        }
        EventKind::Message { source, text, .. }
            if source.starts_with("app:") && !text.is_empty() =>
        {
            vec![text.clone()]
        }
        _ => Vec::new(),
    }
}

fn from_line(tx: &Texts, from: &str) -> Option<String> {
    client_of(from)
        .filter(|address| !address.is_empty())
        .map(|address| tx.t("notices.from").replace("{from}", address))
}

/// The network address and who let it in, kept apart from the short notice.
fn detail(tx: &Texts, event: &EventKind) -> Vec<String> {
    match event {
        EventKind::DeviceAsking { from, .. } => from_line(tx, from).into_iter().collect(),
        EventKind::DeviceAdmitted {
            by,
            from,
            person: None,
            ..
        } => {
            let line = match client_of(from).filter(|address| !address.is_empty()) {
                Some(address) => tx
                    .t("device.admitted_detail")
                    .replace("{by}", by)
                    .replace("{from}", address),
                None => tx.t("device.admitted_detail_no_from").replace("{by}", by),
            };
            vec![line]
        }
        EventKind::PasswordChanged { from, .. } | EventKind::SecondFactorChanged { from, .. } => {
            from_line(tx, from).into_iter().collect()
        }
        _ => Vec::new(),
    }
}

/// When it happened, written in the reader's own zone by the page.
fn happened(tx: &Texts, at: &str) -> Option<Since> {
    let unix = time::unix(at)?;
    let at = time::rfc3339(unix);
    let pattern = tx.t("notices.at");
    let text = pattern.replace("{at}", &format::timestamp(&at));
    Some(Since { at, pattern, text })
}

fn card(tx: &Texts, now: u64, one: &Notification) -> Option<Card> {
    let expired = time::unix(&one.event.at).is_none_or(|at| now >= at.saturating_add(REQUEST_TTL));
    let status = match &one.event.kind {
        EventKind::DeviceAsking { over: true, .. } => Some(Status {
            health: Health::Unknown,
            label: tx.t(if expired {
                "notices.expired"
            } else {
                "notices.ended"
            }),
        }),
        _ if one.read => None,
        _ => {
            let (health, key) = if needs(&one.event.kind) {
                (Health::Degraded, "notices.needs")
            } else {
                (Health::Up, "notices.new")
            };
            Some(Status {
                health,
                label: tx.t(key),
            })
        }
    };
    let mut lines = told(&one.event.kind);
    lines.extend(detail(tx, &one.event.kind));
    let (url, action, command) = match &one.event.kind {
        EventKind::DeviceAsking {
            over: false,
            request: Some(id),
            ..
        } => (
            Some(format!("/device?code={id}")),
            Some(Action {
                label: tx.t("approve.yes"),
                url: format!("/device?code={id}"),
                target: None,
            }),
            Some(CardCommand {
                label: tx.t("approve.no"),
                command: Command::call(DEVICE_REQUEST_DENY, serde_json::json!({ "id": id }))
                    .then(Target::Notifications),
            }),
        ),
        EventKind::DeviceAdmitted {
            approval: Some(id),
            person: None,
            ..
        } => (
            None,
            None,
            Some(CardCommand {
                label: tx.t("notices.not_me"),
                command: Command::call(DEVICE_ACCESS_UNDO, serde_json::json!({ "id": id }))
                    .then(Target::Devices),
            }),
        ),
        _ => (None, None, None),
    };
    Some(Card {
        title: line(tx, &one.event)?,
        lines,
        status,
        target: place(tx, &one.event.kind),
        since: happened(tx, &one.event.at),
        url,
        action,
        command,
        ..Card::default()
    })
}

/// Yes or no, as it is now.
fn yes_or_no(tx: &Texts, name: &str, label: String, on: bool) -> Field {
    Field {
        value: if on { "yes" } else { "no" }.to_owned(),
        required: true,
        ..Field::new(
            name,
            label,
            FieldKind::Choice {
                options: vec![
                    Choice::new("yes", tx.t("notices.yes")),
                    Choice::new("no", tx.t("notices.no")),
                ],
            },
        )
    }
}

/// What the reader is told of one installed app, under its name.
fn app_choices(tx: &Texts, one: &AppNews) -> Vec<Field> {
    let news = Topic::App(one.app.clone()).to_string();
    let mut fields = vec![yes_or_no(tx, &news, tx.t("notices.app.news"), one.news)];
    if let Some(on) = one.mine {
        let mine = Topic::Mine(one.app.clone()).to_string();
        fields.push(Field {
            hint: Some(tx.t("notices.app.mine_hint")),
            ..yes_or_no(tx, &mine, tx.t("notices.app.mine"), on)
        });
    }
    for field in &mut fields {
        field.group = Some(one.name.clone());
    }
    fields
}

/// The choices: yes or no for each topic, sent together. A front end that
/// knows [`Block::Switches`] draws them as switches and sends each change.
/// Once sent, the reader is at `then`.
#[must_use]
pub fn choices(tx: &Texts, notices: &Notices, then: Target) -> [Block; 2] {
    let films = notices
        .choices
        .iter()
        .any(|(topic, _)| *topic == Topic::Media);
    let fields = notices.choices.iter().map(|(topic, on)| Field {
        hint: Some(tx.t(&format!("notices.topic.{topic}.brings"))),
        ..yes_or_no(
            tx,
            &topic.to_string(),
            tx.t(&format!("notices.topic.{topic}")),
            *on,
        )
    });
    let form = Block::Form {
        title: tx.t("notices.choose"),
        // On a device with notices of its own the sentence above says where.
        note: (films && !notices.its_own).then(|| tx.t("notices.your_requests")),
        command: Command::call("notifications_choose", serde_json::json!({})).then(then),
        fields: fields
            .chain(notices.apps.iter().flat_map(|one| app_choices(tx, one)))
            .collect(),
        submit: tx.t("notices.save"),
        error: None,
    };
    [Block::Switches, form]
}

/// The notices in groups ([`EventKind::group`]), the group told of last
/// first, each with its newest notices under how many it has.
fn groups(listed: &[Notification]) -> Vec<(&'static str, Vec<&Notification>)> {
    let mut all: Vec<(&'static str, Vec<&Notification>)> = Vec::new();
    for one in listed {
        let group = one.event.kind.group();
        match all.iter_mut().find(|(name, _)| *name == group) {
            Some((_, of)) => of.push(one),
            None => all.push((group, vec![one])),
        }
    }
    all
}

/// The button that clears one group.
fn clear(tx: &Texts, group: &str, name: &str) -> Block {
    Block::Form {
        title: String::new(),
        note: None,
        command: Command::call("notifications_clear", serde_json::json!({ "group": group }))
            .then(Target::Notifications),
        fields: Vec::new(),
        submit: tx.t("notices.clear").replace("{group}", name),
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
            let may_clear = tx.asker.is_person();
            for (group, of) in groups(listed) {
                let cards: Vec<Card> = of
                    .iter()
                    .filter_map(|one| card(tx, notices.now, one))
                    .take(LISTED)
                    .collect();
                if cards.is_empty() {
                    continue;
                }
                let name = tx.t(&format!("notices.group.{group}"));
                blocks.push(Block::Cards {
                    title: match of.len() {
                        1 => name.clone(),
                        count => format!("{name} · {count}"),
                    },
                    style: CardStyle::News,
                    cards,
                });
                if may_clear {
                    blocks.push(clear(tx, group, &name));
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
    // What was told comes first; what to be told of is after it.
    if !notices.choices.is_empty() || !notices.apps.is_empty() {
        blocks.extend(choices(tx, notices, Target::Notifications));
    }
    Screen {
        module: Module::Overview,
        title: tx.t("shell.notifications"),
        blocks,
    }
}
