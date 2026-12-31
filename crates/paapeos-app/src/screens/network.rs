//! The network services on the Network screen (ADR 28): one main thing
//! first, in a sentence ("Everything is being filtered"), then a row per
//! source, and the details of a source on demand, as a place of its own.

pub mod access;
pub mod firewall;
pub mod map;

use super::Texts;
use paapeos_core::model::{time, Health, Module};
use paapeos_core::network::action::NetworkForm;
use paapeos_core::network::{FilterDetail, FilterView, ListKind, NetworkAction, Protection};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{
    Block, Cell, Choice, Column, Command, Fact, Field, FieldKind, Screen, Target, Tone,
};
use paapeos_core::shell::launcher::NetworkTab;
use paapeos_core::Section;

/// How long the pause button stops filtering.
pub const QUICK_PAUSE_MINUTES: u32 = 15;

fn protection_health(protection: Protection) -> Health {
    match protection {
        Protection::On => Health::Up,
        Protection::Paused => Health::Degraded,
        Protection::Off => Health::Down,
        _ => Health::Unknown,
    }
}

fn protection_cell(tx: &Texts, protection: Protection) -> Cell {
    let key = match protection {
        Protection::On => "network.on",
        Protection::Paused => "network.paused",
        Protection::Off => "network.off",
        _ => "network.unknown",
    };
    Cell::Status {
        health: protection_health(protection),
        label: tx.t(key),
    }
}

fn percent(share: f64) -> String {
    format!("{share:.1} %")
}

/// The headline over every filter: the worst thing first.
fn headline(tx: &Texts, filters: &[FilterView]) -> (String, Health) {
    let named = |key: &str, name: &str| (tx.t(key).replace("{name}", name), ());
    for filter in filters {
        if let Section::Failed(_) = filter.status {
            return (named("network.cannot_read", &filter.name).0, Health::Down);
        }
    }
    for filter in filters {
        if let Section::Ready(status) = &filter.status {
            match status.protection {
                Protection::Off => return (named("network.off_on", &filter.name).0, Health::Down),
                Protection::Paused => {
                    return (named("network.paused_on", &filter.name).0, Health::Degraded)
                }
                Protection::On => {}
                _ => {
                    return (
                        named("network.cannot_read", &filter.name).0,
                        Health::Unknown,
                    )
                }
            }
        }
    }
    (tx.t("network.all_filtered"), Health::Up)
}

/// The blocks the network services add on top of the Network screen;
/// nothing when no filter is configured. `may_act` puts the pause and
/// resume buttons on the rows.
#[must_use]
pub fn filters(tx: &Texts, filters: &[FilterView], may_act: bool) -> Vec<Block> {
    filters_by(tx, filters, &|_| may_act)
}

/// [`filters`], with the button only on the rows of the filters, by id, that
/// `acts` says the reader acts on (ADR 49).
fn filters_by(tx: &Texts, filters: &[FilterView], acts: &dyn Fn(&str) -> bool) -> Vec<Block> {
    if filters.is_empty() {
        return Vec::new();
    }
    let may_act = filters.iter().any(|filter| acts(&filter.id));
    let (headline, health) = headline(tx, filters);
    let ready: Vec<_> = filters.iter().filter_map(|f| f.status.ready()).collect();
    let queries: u64 = ready.iter().map(|status| status.queries).sum();
    let blocked: u64 = ready.iter().map(|status| status.blocked).sum();
    #[allow(clippy::cast_precision_loss)]
    let share = if queries == 0 {
        0.0
    } else {
        blocked.min(queries) as f64 / queries as f64 * 100.0
    };
    let hero = Block::Hero {
        eyebrow: tx.t("network.filters"),
        headline,
        health,
        facts: vec![
            Fact {
                value: queries.to_string(),
                label: tx.t("network.queries"),
            },
            Fact {
                value: percent(share),
                label: tx.t("network.blocked_share"),
            },
        ],
    };
    let mut columns = vec![
        Column::text(tx.t("infra.name")),
        Column::text(tx.t("network.protection")),
        Column::number(tx.t("network.queries")),
        Column::number(tx.t("network.blocked_share")),
    ];
    if may_act {
        columns.push(Column::text(String::new()));
    }
    let rows = filters
        .iter()
        .map(|filter| {
            let mut row = vec![Cell::Open {
                text: filter.name.clone(),
                target: Target::NetworkFilter {
                    source: filter.id.clone(),
                },
            }];
            match &filter.status {
                Section::Ready(status) => {
                    let mut state = protection_cell(tx, status.protection);
                    if let (Some(seconds), Cell::Status { label, .. }) =
                        (status.resumes_in_seconds, &mut state)
                    {
                        let minutes = seconds.div_ceil(60).to_string();
                        label.push_str(&format!(
                            " · {}",
                            tx.t("network.resumes").replace("{minutes}", &minutes)
                        ));
                    }
                    row.push(state);
                    row.push(Cell::text(status.queries.to_string()));
                    row.push(Cell::text(percent(status.blocked_percent())));
                    if may_act && !acts(&filter.id) {
                        row.push(Cell::Empty);
                    } else if may_act {
                        let (label, act) = if status.protection == Protection::On {
                            (
                                tx.t("network.pause")
                                    .replace("{minutes}", &QUICK_PAUSE_MINUTES.to_string()),
                                NetworkAction::PauseFiltering {
                                    source: filter.id.clone(),
                                    minutes: QUICK_PAUSE_MINUTES,
                                },
                            )
                        } else {
                            (
                                tx.t("network.resume"),
                                NetworkAction::ResumeFiltering {
                                    source: filter.id.clone(),
                                },
                            )
                        };
                        row.push(Cell::Command {
                            label,
                            command: Command::Network { act },
                        });
                    }
                }
                Section::NotConfigured => {
                    row.push(Cell::Warning {
                        text: tx.t("state.not_configured"),
                    });
                    row.extend([Cell::Empty, Cell::Empty]);
                    if may_act {
                        row.push(Cell::Empty);
                    }
                }
                Section::Failed(_) => {
                    row.push(Cell::Warning {
                        text: tx.t("place.off").replace("{name}", &filter.name),
                    });
                    row.extend([Cell::Empty, Cell::Empty]);
                    if may_act {
                        row.push(Cell::Empty);
                    }
                }
            }
            row
        })
        .collect();
    vec![
        hero,
        Block::Table {
            title: tx.t("network.filters"),
            note: Some(tx.t("network.filters_note")),
            columns,
            rows,
        },
    ]
}

pub(super) fn map<T>(data: &Section<T>, ready: impl FnOnce(&T) -> Block) -> Section<Block> {
    match data {
        Section::Ready(value) => Section::Ready(ready(value)),
        Section::NotConfigured => Section::NotConfigured,
        Section::Failed(error) => Section::Failed(error.clone()),
    }
}

/// Every network service on the Network screen: one hero over the filters
/// and the ways in, then a table of each. Nothing when none is configured.
#[must_use]
pub fn services(
    tx: &Texts,
    filter_views: &[FilterView],
    access_views: &[paapeos_core::network::AccessView],
    may_act: bool,
) -> Vec<Block> {
    services_by(tx, filter_views, access_views, &|_| may_act)
}

/// [`services`], with the buttons of the filters `acts` says, by id.
pub(crate) fn services_by(
    tx: &Texts,
    filter_views: &[FilterView],
    access_views: &[paapeos_core::network::AccessView],
    acts: &dyn Fn(&str) -> bool,
) -> Vec<Block> {
    let mut blocks = filters_by(tx, filter_views, acts);
    if access_views.is_empty() {
        return blocks;
    }
    match blocks.first_mut() {
        Some(Block::Hero { facts, .. }) => facts.push(access::fact(tx, access_views)),
        _ => blocks.push(access::hero(tx, access_views)),
    }
    blocks.push(access::table(tx, access_views));
    blocks
}

fn list_label(tx: &Texts, list: ListKind) -> String {
    tx.t(match list {
        ListKind::Allow => "network.allow",
        _ => "network.block",
    })
}

/// The place of one filter: its state, then what it blocks most, its local
/// records, its lists and its leases, with forms for operators.
#[must_use]
pub fn filter(tx: &Texts, detail: &FilterDetail, may_act: bool) -> Screen {
    let view = FilterView {
        id: detail.id.clone(),
        name: detail.name.clone(),
        status: detail.status.clone(),
    };
    let mut blocks = filters(tx, std::slice::from_ref(&view), may_act);
    if let Some(Block::Hero { eyebrow, .. }) = blocks.first_mut() {
        eyebrow.clone_from(&detail.name);
    }
    let source = detail.id.clone();
    let table = |title: &str, columns: Vec<Column>, rows: Vec<Vec<Cell>>| {
        if rows.is_empty() {
            tx.empty(tx.t(title))
        } else {
            Block::Table {
                title: tx.t(title),
                note: None,
                columns,
                rows,
            }
        }
    };
    let section = |title: &str, data: &Section<Block>| match data {
        Section::Ready(block) => Some(block.clone()),
        Section::NotConfigured => None,
        Section::Failed(error) => Some(tx.failed(tx.t(title), error)),
    };
    let top = map(&detail.top_blocked, |items| {
        table(
            "network.top_blocked",
            vec![
                Column::text(tx.t("infra.name")),
                Column::number(tx.t("network.queries")),
            ],
            items
                .iter()
                .map(|item| {
                    vec![
                        Cell::text(item.name.as_str()),
                        Cell::text(item.count.to_string()),
                    ]
                })
                .collect(),
        )
    });
    let records = map(&detail.records, |items| {
        let mut columns = vec![
            Column::text(tx.t("infra.name")),
            Column::text(tx.t("network.answer")),
        ];
        if may_act {
            columns.push(Column::text(String::new()));
        }
        table(
            "network.records",
            columns,
            items
                .iter()
                .map(|item| {
                    let mut row = vec![
                        Cell::text(item.name.as_str()),
                        Cell::code(item.answer.as_str()),
                    ];
                    if may_act {
                        row.push(Cell::Command {
                            label: tx.t("network.remove"),
                            command: Command::Network {
                                act: NetworkAction::RemoveRecord {
                                    source: source.clone(),
                                    name: item.name.clone(),
                                    answer: item.answer.clone(),
                                },
                            },
                        });
                    }
                    row
                })
                .collect(),
        )
    });
    let rules = map(&detail.rules, |items| {
        let mut columns = vec![
            Column::text(tx.t("infra.name")),
            Column::text(tx.t("network.list")),
        ];
        if may_act {
            columns.push(Column::text(String::new()));
        }
        table(
            "network.rules",
            columns,
            items
                .iter()
                .map(|item| {
                    let mut row = vec![
                        Cell::text(item.name.as_str()),
                        Cell::text(list_label(tx, item.list)),
                    ];
                    if may_act {
                        row.push(Cell::Command {
                            label: tx.t("network.unlist"),
                            command: Command::Network {
                                act: NetworkAction::UnlistName {
                                    source: source.clone(),
                                    name: item.name.clone(),
                                },
                            },
                        });
                    }
                    row
                })
                .collect(),
        )
    });
    let leases = map(&detail.leases, |items| {
        table(
            "network.leases",
            vec![
                Column::text(tx.t("network.address")),
                Column::text(tx.t("network.device")),
                Column::text(tx.t("network.expires")),
            ],
            items
                .iter()
                .map(|item| {
                    vec![
                        Cell::code(item.address.as_str()),
                        item.host.as_deref().map_or(Cell::Empty, Cell::text),
                        item.expires.map_or_else(
                            || Cell::text(tx.t("network.fixed")),
                            |at| Cell::text(format::timestamp(&time::rfc3339(at))),
                        ),
                    ]
                })
                .collect(),
        )
    });
    blocks.extend(
        [
            section("network.top_blocked", &top),
            section("network.records", &records),
            section("network.rules", &rules),
            section("network.leases", &leases),
        ]
        .into_iter()
        .flatten(),
    );
    if may_act {
        blocks.extend(forms(tx, &detail.id));
    }
    let again = Target::NetworkFilter {
        source: detail.id.clone(),
    };
    let blocks = tx.settle_failures(blocks, "network.off_what", again);
    Screen {
        module: Module::Network,
        title: detail.name.clone(),
        blocks,
    }
}

fn field(tx: &Texts, name: &str, label: &str, kind: FieldKind, hint: Option<&str>) -> Field {
    Field {
        name: name.to_string(),
        label: tx.t(label),
        kind,
        required: true,
        value: String::new(),
        hint: hint.map(|key| tx.t(key)),
        error: None,
        group: None,
        when: None,
    }
}

/// The two forms of a filter, for operators.
fn forms(tx: &Texts, source: &str) -> Vec<Block> {
    vec![
        Block::Form {
            title: tx.t("network.add_record"),
            note: Some(tx.t("network.add_record_note")),
            command: Command::NetworkForm {
                source: source.to_string(),
                form: NetworkForm::AddRecord,
            },
            fields: vec![
                field(
                    tx,
                    "name",
                    "infra.name",
                    FieldKind::Text,
                    Some("network.name_hint"),
                ),
                field(tx, "answer", "network.answer", FieldKind::Text, None),
            ],
            submit: tx.t("network.add"),
            error: None,
        },
        Block::Form {
            title: tx.t("network.list_name"),
            note: Some(tx.t("network.list_name_note")),
            command: Command::NetworkForm {
                source: source.to_string(),
                form: NetworkForm::ListName,
            },
            fields: vec![
                field(
                    tx,
                    "name",
                    "infra.name",
                    FieldKind::Text,
                    Some("network.name_hint"),
                ),
                field(
                    tx,
                    "list",
                    "network.list",
                    FieldKind::Choice {
                        options: vec![
                            Choice {
                                value: "allow".into(),
                                label: tx.t("network.allow"),
                            },
                            Choice {
                                value: "block".into(),
                                label: tx.t("network.block"),
                            },
                        ],
                    },
                    None,
                ),
            ],
            submit: tx.t("network.save"),
            error: None,
        },
    ]
}

/// What a place of the network says when no filter has its id.
#[must_use]
pub fn not_found(tx: &Texts) -> Screen {
    Screen {
        module: Module::Network,
        title: tx.t("nav.network"),
        blocks: vec![Block::Notice {
            title: String::new(),
            tone: Tone::Failed,
            text: tx.t("network.filter_not_found"),
            detail: None,
            code: None,
        }],
    }
}

#[cfg(test)]
mod tests;
