//! What needs attention and since when, counted here from the start that each
//! source gives: the monitoring screen, and the cards of the overview.

use super::{grouped, source_failures, Texts};
use crate::{Attention, AttentionKind, Monitoring};
use paapeos_core::model::{
    service_state, time, Alert, Check, Health, LostAlert, Module, OnPurpose, ServiceFacts,
};
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::{I18n, Lang, TextKey};
use paapeos_core::presentation::ui::{
    Block, Card, CardCommand, CardStyle, Cell, Column, Command, Screen, Since, Status, Target, Tone,
};
use paapeos_core::service::{Capability, ServiceInfo};
use paapeos_core::Section;

/// The hours a thing may be said to be stopped for, besides until it is back.
const FOR_HOURS: [(u64, &str); 2] = [(1, "attention.stop.hour"), (24, "attention.stop.day")];

/// The pattern `key` with how far `at` is from now and when it is; `None` for
/// a moment nobody can read.
fn since(tx: &Texts, key: &str, at: &str) -> Option<Since> {
    let unix = time::unix(at)?;
    let at = time::rfc3339(unix);
    let pattern = tx.t(key);
    let text = pattern
        .replace("{time}", &tx.lasting(time::now_unix().abs_diff(unix)))
        .replace("{at}", &format::timestamp(&at));
    Some(Since { at, pattern, text })
}

/// The buttons that say on the alert itself that `title` was stopped on
/// purpose: until it is back, or for a time. For who may act alone.
fn stopping(tx: &Texts, id: &str, title: &str) -> (Option<CardCommand>, Vec<CardCommand>) {
    if id.is_empty() || !tx.caller.is_some_and(|caller| caller.role.may_act()) {
        return (None, Vec::new());
    }
    let button = |key: &str, arguments: serde_json::Value| {
        let question = tx.t(&format!("{key}.ask")).replace("{title}", title);
        CardCommand {
            label: tx.t(key),
            command: Command::call("attention_stop", arguments).confirmed(question),
        }
    };
    let until_back = button("attention.stop.back", serde_json::json!({ "id": id }));
    let more = FOR_HOURS
        .map(|(hours, key)| button(key, serde_json::json!({ "id": id, "hours": hours })))
        .into();
    (Some(until_back), more)
}

/// The names that others gave the same failure, in a line.
fn told_by(tx: &Texts, names: &[String]) -> Option<String> {
    (!names.is_empty()).then(|| {
        tx.t("attention.told_by")
            .replace("{names}", &names.join(", "))
    })
}

/// Who or what a cause card affects, in a line.
fn affects(tx: &Texts, names: &[String]) -> Option<String> {
    (!names.is_empty()).then(|| {
        tx.t("attention.affects")
            .replace("{names}", &names.join(", "))
    })
}

/// The symptom lines of one card, under its title.
fn symptoms(item: &Attention) -> Vec<String> {
    item.symptoms.clone()
}

/// What is said of an item whose source no longer answers.
fn not_known(tx: &Texts) -> Status {
    Status {
        health: Health::Unknown,
        label: tx.t("attention.not_known"),
    }
}

/// An item of what needs attention, as a card that leads to its module.
pub(super) fn attention_card(tx: &Texts, item: &Attention) -> Card {
    let lost = item.known_until.as_deref();
    let began = item.since.as_deref();
    let since = match lost {
        Some(at) => since(tx, "attention.not_known_since", at),
        None => began.and_then(|at| since(tx, "attention.since", at)),
    };
    let status = match lost {
        Some(_) => not_known(tx),
        None => tx.status(item.severity),
    };
    let eyebrow = Some(if item.affects.is_empty() {
        tx.t(item.kind.text_key())
    } else {
        tx.t("attention.cause")
    });
    let (command, more) = stopping(tx, &item.id, &item.title);
    if let Some(suggestion) = &item.suggestion {
        let workload = suggestion.workload.clone();
        return Card {
            eyebrow,
            title: item.title.clone(),
            lines: [
                Some(tx.t(suggestion.reason.text_key())),
                Some(tx.t(suggestion.action.text_key())),
            ]
            .into_iter()
            .flatten()
            .chain(symptoms(item))
            .chain(affects(tx, &item.affects))
            .chain(told_by(tx, &item.told_by))
            .collect(),
            status: Some(status),
            target: Some(Target::Workload {
                source: workload.source,
                scope: workload.scope,
                name: workload.name,
                logs: None,
            }),
            since,
            command,
            more,
            ..Card::default()
        };
    }
    let detail = Some(item.detail.clone()).filter(|detail| !detail.is_empty());
    let target = (item.kind == AttentionKind::Certificate).then_some(Target::Settings {
        part: paapeos_core::settings::SettingsPart::Certificates,
        item: None,
    });
    Card {
        eyebrow,
        title: if item.kind == AttentionKind::Provider {
            tx.t(item.module.text_key())
        } else {
            item.title.clone()
        },
        lines: detail
            .into_iter()
            .chain(symptoms(item))
            .chain(affects(tx, &item.affects))
            .chain(told_by(tx, &item.told_by))
            .collect(),
        status: Some(status),
        module: Some(item.module),
        target,
        since,
        command,
        more,
        ..Card::default()
    }
}

/// What an alert says, under what it is about.
fn lines(tx: &Texts, alert: &Alert) -> Vec<String> {
    let mut lines = Vec::new();
    match &alert.wrote {
        // Its words cannot be told without the time they were written at.
        Some(wrote) if alert.summary.is_empty() => {
            lines.push(tx.t("monitoring.wrote").replace("{text}", wrote));
        }
        _ if !alert.summary.is_empty() => lines.push(alert.summary.clone()),
        _ => {}
    }
    if alert
        .about
        .as_ref()
        .is_some_and(|about| *about != alert.name)
    {
        lines.push(tx.t("monitoring.rule").replace("{name}", &alert.name));
    }
    lines
}

fn title(alert: &Alert) -> String {
    alert.about.clone().unwrap_or_else(|| alert.name.clone())
}

fn alert_card(tx: &Texts, alert: &Alert) -> Card {
    let severity = tx.known("severity", &alert.severity);
    let (command, more) = stopping(tx, &alert.id, &title(alert));
    Card {
        title: title(alert),
        lines: lines(tx, alert),
        since: since(tx, "attention.since", &alert.since),
        status: Some(Status {
            health: if alert.severity == "critical" {
                Health::Down
            } else {
                Health::Degraded
            },
            label: severity,
        }),
        command,
        more,
        ..Card::default()
    }
}

fn lost_card(tx: &Texts, lost: &LostAlert) -> Card {
    Card {
        title: title(&lost.alert),
        lines: lines(tx, &lost.alert),
        since: since(tx, "attention.not_known_since", &lost.known_until),
        status: Some(not_known(tx)),
        ..Card::default()
    }
}

/// What was stopped on purpose, by whom and until when.
fn purpose_card(tx: &Texts, mark: &OnPurpose) -> Card {
    let may = tx.caller.is_some_and(|caller| caller.role.may_act());
    let (pattern, at) = match &mark.until {
        Some(until) => ("attention.stopped.until", until),
        None => ("attention.stopped.since", &mark.at),
    };
    Card {
        title: mark.title.clone(),
        lines: vec![tx.t("attention.stopped.by").replace("{name}", &mark.by)],
        since: since(tx, pattern, at),
        command: may.then(|| CardCommand {
            label: tx.t("attention.resume"),
            command: Command::call("attention_resume", serde_json::json!({ "id": mark.id })),
        }),
        ..Card::default()
    }
}

/// What was stopped on purpose, in a group of its own; nothing without any.
pub(super) fn on_purpose(tx: &Texts, marks: &[OnPurpose]) -> Option<Block> {
    (!marks.is_empty()).then(|| Block::Cards {
        title: tx.t("attention.stopped"),
        style: CardStyle::Panel,
        cards: marks.iter().map(|mark| purpose_card(tx, mark)).collect(),
    })
}

/// How a check is: one that has not run for more than its period is not
/// known.
fn check_cell(tx: &Texts, check: &Check, now: u64) -> Cell {
    let state = service_state(ServiceFacts {
        reading: None,
        check: Some(check),
        workload: None,
        now,
    });
    match (state.health, state.since) {
        (Health::Unknown, Some(age)) => Cell::Status {
            health: Health::Unknown,
            label: tx
                .t("monitoring.not_known_for")
                .replace("{time}", &tx.lasting(age)),
        },
        (health, _) => tx.status_cell(health),
    }
}

fn check_tables(tx: &Texts, title: &str, checks: &[Check]) -> Vec<Block> {
    let now = time::now_unix();
    let table = |(group, members): (&str, Vec<&Check>)| Block::Table {
        title: if group.is_empty() {
            title.to_string()
        } else {
            format!("{title} · {group}")
        },
        note: None,
        columns: vec![
            Column::text(tx.t("infra.name")),
            Column::number(tx.t("monitoring.response")),
            Column::text(tx.t("infra.state")),
        ],
        rows: members
            .into_iter()
            .map(|check| {
                vec![
                    Cell::text(check.name.as_str()),
                    match check.response_ms {
                        Some(ms) => Cell::text(format!("{ms} ms")),
                        None => Cell::Empty,
                    },
                    check_cell(tx, check, now),
                ]
            })
            .collect(),
    };
    grouped(checks).into_iter().map(table).collect()
}

/// Which data of the monitoring a program gives, by its capabilities and
/// never by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gives {
    /// Firing alerts.
    Alerts,
    /// Health checks.
    Checks,
    /// Measures and their graphs.
    Metrics,
}

fn gives(service: &ServiceInfo) -> Option<Gives> {
    if service.capabilities.contains(&Capability::Alerts) {
        Some(Gives::Alerts)
    } else if service.capabilities.contains(&Capability::Checks) {
        Some(Gives::Checks)
    } else if service.capabilities.contains(&Capability::Bandwidth)
        || service.modules.contains(&Module::Monitoring)
    {
        Some(Gives::Metrics)
    } else {
        None
    }
}

/// The programs of `gives` with a page of their own, as a discrete table
/// under the data they give.
fn program_links(
    tx: &Texts,
    title: String,
    key: &str,
    kind: Gives,
    services: &[ServiceInfo],
) -> Option<Block> {
    let rows: Vec<Vec<Cell>> = services
        .iter()
        .filter(|service| gives(service) == Some(kind))
        .filter_map(|service| {
            let url = service.url.as_deref()?.trim();
            if url.is_empty() {
                return None;
            }
            Some(vec![Cell::Link {
                text: tx.t(key).replace("{name}", &service.name),
                url: url.to_string(),
            }])
        })
        .collect();
    (!rows.is_empty()).then(|| Block::Table {
        title,
        note: None,
        columns: vec![Column::text(String::new())],
        rows,
    })
}

/// The monitoring screen: firing alerts, those nobody knows of any more, what
/// was stopped on purpose, and health checks.
pub fn monitoring(tx: &Texts, data: &Monitoring) -> Screen {
    monitoring_with(tx, data, &[])
}

/// The same, with the programs of the registry that give what each block
/// shows, as links beside it.
pub fn monitoring_with(tx: &Texts, data: &Monitoring, services: &[ServiceInfo]) -> Screen {
    let alerts = tx.section(
        tx.t("monitoring.alerts"),
        &data.alerts,
        tx.hint_for(Capability::Alerts),
        |title, alerts| {
            if alerts.is_empty() {
                // With a source away, that none fires is not known.
                return if data.not_known.is_empty() {
                    tx.note(title, Tone::Good, "monitoring.no_alerts")
                } else {
                    tx.note(title, Tone::Empty, "monitoring.no_alerts_known")
                };
            }
            Block::Cards {
                title,
                style: CardStyle::Alert,
                cards: alerts.iter().map(|alert| alert_card(tx, alert)).collect(),
            }
        },
    );
    let mut blocks = vec![alerts];
    if let Some(link) = program_links(
        tx,
        String::new(),
        "monitoring.open_alerts",
        Gives::Alerts,
        services,
    ) {
        blocks.push(link);
    }
    if !data.not_known.is_empty() {
        let lost = data.not_known.iter();
        blocks.push(Block::Cards {
            title: tx.t("monitoring.not_known"),
            style: CardStyle::Alert,
            cards: lost.map(|lost| lost_card(tx, lost)).collect(),
        });
    }
    blocks.extend(on_purpose(tx, &data.on_purpose));
    let title = tx.t("monitoring.checks");
    match &data.checks {
        Section::NotConfigured => {
            blocks.push(tx.not_configured(title, tx.hint_for(Capability::Checks)));
        }
        Section::Failed(error) => blocks.push(tx.failed(title, error)),
        Section::Ready(checks) if checks.is_empty() => blocks.push(tx.empty(title)),
        Section::Ready(checks) => blocks.extend(check_tables(tx, &title, checks)),
    }
    if let Some(link) = program_links(
        tx,
        String::new(),
        "monitoring.open_checks",
        Gives::Checks,
        services,
    ) {
        blocks.push(link);
    }
    if let Some(link) = program_links(
        tx,
        tx.t("monitoring.metrics"),
        "monitoring.open_metrics",
        Gives::Metrics,
        services,
    ) {
        blocks.push(link);
    }
    blocks.extend(source_failures(tx, &data.sources));
    let again = Target::Network {
        tab: paapeos_core::shell::launcher::NetworkTab::Alerts,
    };
    let blocks = tx.settle_failures(blocks, "monitoring.off_what", again);
    tx.screen(Module::Monitoring, blocks)
}

/// How long ago something old was read, in words.
#[must_use]
pub fn read_ago(i18n: &I18n, lang: Lang, age: u64) -> String {
    let lasting = super::machines::lasting(i18n, lang, age);
    i18n.t(lang, "reading.old").replace("{time}", &lasting)
}

/// Says on `screen` that what it shows was read `age` seconds ago: beside its
/// headline, which is a verdict of that reading, or over it when it has none.
pub(crate) fn say_age(tx: &Texts, screen: &mut Screen, age: u64) {
    let said = read_ago(tx.i18n, tx.lang, age);
    let hero = screen.blocks.iter_mut().find_map(|block| match block {
        Block::Hero { eyebrow, .. } => Some(eyebrow),
        _ => None,
    });
    match hero {
        Some(eyebrow) if eyebrow.is_empty() => *eyebrow = said,
        Some(eyebrow) => *eyebrow = format!("{eyebrow} · {said}"),
        None => screen.blocks.insert(
            0,
            Block::Notice {
                title: String::new(),
                tone: Tone::Empty,
                text: said,
                detail: None,
                code: None,
            },
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::model::{Principal, Role};

    fn with_caller<T>(run: impl FnOnce(&Texts) -> T) -> T {
        let i18n = I18n::load().unwrap();
        let ops = Principal {
            name: "ops".into(),
            role: Role::Operator,
        };
        run(&Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: Some(&ops),
            asker: &paapeos_core::people::NOBODY,
        })
    }

    #[test]
    fn an_alert_card_shows_its_severity_once_and_keeps_its_other_choices_apart() {
        let alert = Alert {
            name: "Disk".into(),
            severity: "critical".into(),
            summary: "full".into(),
            since: time::rfc3339(time::now_unix()),
            id: "alert-1".into(),
            ..Alert::default()
        };
        with_caller(|tx| {
            let card = alert_card(tx, &alert);
            assert_eq!(card.eyebrow, None);
            assert_eq!(
                card.status.as_ref().map(|status| status.label.as_str()),
                Some("Critical")
            );
            let first = card.command.as_ref().expect("the first choice");
            assert_eq!(first.label, "Stopped on purpose");
            let more: Vec<_> = card.more.iter().map(|one| one.label.as_str()).collect();
            assert_eq!(more, ["Stopped for 1 hour", "Stopped for 1 day"]);

            let lost = LostAlert {
                alert: alert.clone(),
                source: "alerts".into(),
                known_until: time::rfc3339(time::now_unix()),
            };
            assert_eq!(lost_card(tx, &lost).eyebrow, None);
        });
    }

    #[test]
    fn the_programs_are_links_of_what_each_gives_not_names() {
        let service =
            |name: &str, capabilities: Vec<Capability>, modules: Vec<Module>, url: &str| {
                ServiceInfo {
                    id: name.to_lowercase(),
                    name: name.into(),
                    adapter: "test".into(),
                    capabilities,
                    modules,
                    url: Some(url.into()),
                    url_is_page: true,
                    runs_on: None,
                    place: None,
                    health_url: None,
                }
            };
        let services = vec![
            service(
                "Alerts",
                vec![Capability::Alerts],
                vec![Module::Monitoring],
                "https://alerts.example.org",
            ),
            service(
                "Checks",
                vec![Capability::Checks],
                vec![Module::Monitoring],
                "https://checks.example.org",
            ),
            service(
                "Metrics",
                vec![Capability::Machines, Capability::Bandwidth],
                vec![Module::Infra, Module::Networking],
                "https://metrics.example.org",
            ),
            service(
                "Graphs",
                vec![],
                vec![Module::Monitoring],
                "https://graphs.example.org",
            ),
        ];
        let data = Monitoring {
            alerts: Section::Ready(Vec::new()),
            checks: Section::NotConfigured,
            sources: Vec::new(),
            not_known: Vec::new(),
            on_purpose: Vec::new(),
            read: None,
        };
        with_caller(|tx| {
            let screen = monitoring_with(tx, &data, &services);
            let mut links = Vec::new();
            for block in &screen.blocks {
                if let Block::Table { rows, .. } = block {
                    for row in rows {
                        for cell in row {
                            if let Cell::Link { text, url } = cell {
                                links.push((text.clone(), url.clone()));
                            }
                        }
                    }
                }
            }
            for (text, url) in [
                ("View in Alerts", "https://alerts.example.org"),
                ("History in Checks", "https://checks.example.org"),
                ("Graphs in Metrics", "https://metrics.example.org"),
                ("Graphs in Graphs", "https://graphs.example.org"),
            ] {
                assert!(
                    links.contains(&(text.to_string(), url.to_string())),
                    "{text} {url}: {links:?}"
                );
            }
        });
    }
}
