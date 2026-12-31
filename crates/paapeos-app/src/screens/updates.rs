//! The screens of updates (ADR 34), like a phone's updates page: one
//! sentence first, then the list, then one item in detail with its
//! advisories, its history and what can be done.

use super::Texts;
use crate::updates::SERVER_KEY;
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{
    Block, Cell, Choice, Column, Command, Fact, Field, FieldKind, Screen, Target, Tone,
};
use paapeos_core::updates::index::{EntryKind, Fit, Offer, Offers, PROJECT};
use paapeos_core::updates::policy::When;
use paapeos_core::updates::products::products;
use paapeos_core::updates::run::{Run, RunState};
use paapeos_core::updates::view::{
    EntryView, IndexView, ItemStatus, Overview, Refusal, Scan, SourceOutcome,
};
use paapeos_core::updates::{Coverage, Installed, ItemKind, Severity, Trust, SCOPE_LIBRARIES};
use serde_json::{json, Value};

mod place;

pub(crate) use place::updates_blocks_by;

/// What to write to turn updates on, read-only.
pub const TURN_ON: &str = "[updates]\nenabled = true\n\n[updates.sources]\nregistries = true\nimage_contents = true\nosv = true\nkev = true\nepss = true";

/// A moment in the one form the server sends to its front ends.
pub(super) fn when(unix: u64) -> String {
    format::timestamp(&time::rfc3339(unix))
}

fn day_and_time(unix: u64) -> (String, String) {
    let text = when(unix);
    (text[..10].to_string(), text[11..16].to_string())
}

fn call(id: &str, arguments: Value) -> Command {
    Command::call(id, arguments)
}

fn may_act(tx: &Texts<'_>) -> bool {
    tx.caller.is_some_and(|c| c.role.may_act())
}

/// What an item runs now, in a few characters.
#[must_use]
pub fn current(status: &ItemStatus) -> String {
    match &status.installed.installed {
        Installed::Image { image, running } => {
            let tag = image.tag_or_latest().to_string();
            match image.digest.as_deref().or(running.as_deref()) {
                Some(digest) => format!(
                    "{tag}@{}",
                    &digest.trim_start_matches("sha256:")[..8.min(digest.len().saturating_sub(7))]
                ),
                None => tag,
            }
        }
        Installed::Packages(report) => format!(
            "{} {} ({} packages)",
            report.os.id,
            report.os.version_id,
            report.packages.len()
        ),
        Installed::Paapeos { version }
        | Installed::App { version, .. }
        | Installed::Program { version, .. } => version.clone(),
    }
}

fn when_text(tx: &Texts<'_>, status: &ItemStatus) -> String {
    match (status.decision.when, status.next) {
        (When::Tonight | When::Window, Some(next)) => {
            tx.t("updates.when.at").replace("{when}", &when(next))
        }
        (When::Manual, _) => tx.t("updates.when.manual"),
        (When::Held, _) => tx.t("updates.when.held"),
        _ => tx.t("updates.when.up_to_date"),
    }
}

/// Why the decision is what it is; when this server's version holds the
/// newer one back, with the version of paapeOS it asks for.
fn why_text(tx: &Texts<'_>, status: &ItemStatus) -> String {
    let text = tx.t(&format!("updates.why.{}", status.decision.why.as_str()));
    let range = status.candidate.as_ref().and_then(|c| c.server.as_ref());
    let bound = range.and_then(|range| match status.fit {
        Fit::Fits => None,
        Fit::ServerTooOld => Some(&range.min),
        Fit::ServerTooNew => range.before.as_ref(),
    });
    match bound {
        Some(version) => text.replace("{version}", &version.to_string()),
        None => text,
    }
}

fn worst(status: &ItemStatus) -> Option<Severity> {
    status.advisories.iter().map(|a| a.severity).max()
}

fn coverage_text(tx: &Texts<'_>, coverage: &Coverage) -> String {
    match coverage {
        Coverage::Checked { scope, .. } if scope == SCOPE_LIBRARIES => {
            tx.t("updates.coverage.checked_libraries")
        }
        Coverage::Checked { .. } => tx.t("updates.coverage.checked"),
        Coverage::NotChecked => tx.t("updates.coverage.not_checked"),
        Coverage::Unsupported { .. } => tx.t("updates.coverage.unsupported"),
        Coverage::TooLarge => tx.t("updates.coverage.too_large"),
        Coverage::Failed { .. } => tx.t("updates.coverage.failed"),
        Coverage::Partial { .. } => tx.t("updates.coverage.partial"),
    }
}

/// What a full check of `scope` read, and what it does not read.
fn checked_text(tx: &Texts<'_>, scope: &str) -> String {
    tx.t(if scope == SCOPE_LIBRARIES {
        "updates.read_libraries"
    } else {
        "updates.os_only"
    })
}

/// What the machine's administrator runs there to let its security updates
/// be installed.
const ALLOW: &str = "sudo paapeos-agent install --security-updates";

/// What is asked before an update starts: packages cannot be put back.
fn confirm_text(tx: &Texts<'_>, status: &ItemStatus) -> String {
    let key = match status.installed.installed {
        Installed::Packages(_) => "updates.confirm.packages",
        _ => "updates.confirm.apply",
    };
    tx.t(key)
        .replace("{item}", &status.installed.item.to_string())
}

/// The blocks of the updates screen, without the screen around them.
#[must_use]
pub fn updates_blocks(tx: &Texts<'_>, overview: &Result<Overview, Refusal>) -> Vec<Block> {
    updates_blocks_by(tx, overview, &|_| may_act(tx))
}

/// A source of the check as a person says it: those that `[updates.sources]`
/// turns on have words, and one that its operator named keeps that name.
fn source_name(tx: &Texts<'_>, name: &str) -> String {
    let key = format!("updates.source.{name}");
    if tx.i18n.has(tx.lang, &key) {
        tx.t(&key)
    } else {
        name.to_string()
    }
}

/// The sources that did not answer the last check.
fn sources_block(tx: &Texts<'_>, scan: &Scan) -> Option<Block> {
    let failing: Vec<_> = scan.sources.iter().filter(|s| !s.ok).collect();
    let row = |source: &&SourceOutcome| {
        vec![
            Cell::text(source_name(tx, &source.name)),
            Cell::Warning {
                text: source.detail.clone().unwrap_or_default(),
            },
        ]
    };
    (!failing.is_empty()).then(|| Block::Table {
        title: tx.t("updates.sources"),
        note: None,
        columns: vec![
            Column::text(tx.t("updates.col.source")),
            Column::text(tx.t("updates.col.detail")),
        ],
        rows: failing.iter().map(row).collect(),
    })
}

/// Who vouches for an index: its signer, or nobody, and then it says so.
fn signed_by(tx: &Texts<'_>, index: &IndexView) -> Cell {
    match &index.trust {
        Some(Trust::Signed { signer, .. }) => Cell::text(signer.clone()),
        Some(Trust::Unsigned) => Cell::Warning {
            text: tx.t("updates.indexes.unsigned"),
        },
        None => Cell::text(tx.t("updates.indexes.not_read")),
    }
}

/// The indexes apps and programs come from: who vouches for each, how the
/// last look went and what it lists; for who may act, a form to add one.
fn index_blocks(tx: &Texts<'_>, overview: &Overview) -> Vec<Block> {
    let acting = may_act(tx);
    let mut blocks = Vec::new();
    if overview.indexes.is_empty() {
        blocks.push(Block::Notice {
            title: tx.t("updates.indexes.title"),
            tone: Tone::Empty,
            text: tx.t("updates.indexes.none"),
            detail: Some(tx.t("updates.indexes.none_hint")),
            code: None,
        });
    } else {
        let mut columns = vec![
            Column::text(tx.t("updates.indexes.col.index")),
            Column::text(tx.t("updates.indexes.col.signed")),
            Column::text(tx.t("updates.indexes.col.looked")),
            Column::text(tx.t("updates.indexes.col.look")),
        ];
        // Where one is read from is told to who may act alone.
        if acting {
            columns.insert(1, Column::text(tx.t("updates.indexes.col.address")));
            columns.push(Column::text(tx.t("updates.col.action")));
        }
        let row = |index: &IndexView| {
            let mut row = vec![
                Cell::text(format!("{} ({})", index.name, index.id)),
                signed_by(tx, index),
                Cell::text(index.looked_at.map_or_else(
                    || tx.t("updates.indexes.never"),
                    |at| tx.t("updates.when.at").replace("{when}", &when(at)),
                )),
                match (&index.error, &index.trust) {
                    (Some(error), _) => Cell::Warning {
                        text: error.clone(),
                    },
                    (None, Some(_)) => Cell::text(tx.t("updates.indexes.read")),
                    (None, None) => Cell::text(tx.t("updates.indexes.not_read")),
                },
            ];
            if acting {
                row.insert(1, Cell::code(index.address.clone()));
                row.push(if index.added {
                    Cell::Command {
                        label: tx.t("updates.indexes.remove"),
                        command: call("updates_index_remove", json!({"index": index.id}))
                            .confirmed(
                                tx.t("updates.indexes.remove_confirm")
                                    .replace("{index}", &index.name),
                            ),
                    }
                } else {
                    Cell::Empty
                });
            }
            row
        };
        blocks.push(Block::Table {
            title: tx.t("updates.indexes.title"),
            note: Some(tx.t("updates.indexes.note")),
            columns,
            rows: overview.indexes.iter().map(row).collect(),
        });
    }
    for index in overview.indexes.iter().filter(|i| !i.entries.is_empty()) {
        blocks.push(entries_table(tx, index, acting));
    }
    if acting {
        blocks.push(Block::Form {
            title: tx.t("updates.indexes.add"),
            note: Some(tx.t("updates.indexes.add_note")),
            command: call("updates_index_add", json!({})),
            fields: vec![Field {
                required: true,
                hint: Some("https://example.org/index.json".to_string()),
                ..Field::new(
                    "address",
                    tx.t("updates.indexes.col.address"),
                    FieldKind::Text,
                )
            }],
            submit: tx.t("updates.indexes.add_submit"),
            error: None,
        });
    }
    blocks
}

/// What `index` lists: each entry with its range, and why this server's
/// version holds it back; an app nobody installed yet can be, by who may.
fn entries_table(tx: &Texts<'_>, index: &IndexView, acting: bool) -> Block {
    let lang = tx.lang.code();
    let signed = match &index.trust {
        Some(Trust::Signed { signer, release }) => Some(
            tx.t("updates.indexes.signed_note")
                .replace("{signer}", signer)
                .replace("{release}", release),
        ),
        _ => None,
    };
    let mut columns = vec![
        Column::text(tx.t("updates.col.item")),
        Column::text(tx.t("updates.indexes.col.version")),
        Column::text(tx.t("updates.indexes.col.range")),
        Column::text(tx.t("updates.col.state")),
    ];
    if acting {
        columns.push(Column::text(tx.t("updates.col.action")));
    }
    let row = |view: &EntryView| {
        let entry = &view.entry;
        let name = entry.names.pick(&entry.name, lang);
        let kind = tx.t(match entry.kind {
            EntryKind::App => "updates.kind.app",
            EntryKind::Program | EntryKind::Unknown => "updates.kind.program",
        });
        let text = format!("{name} · {kind}");
        let range = match &entry.server.before {
            Some(before) => tx
                .t("updates.indexes.range_before")
                .replace("{before}", &before.to_string()),
            None => tx.t("updates.indexes.range"),
        };
        let held = match view.fit {
            Fit::Fits => None,
            Fit::ServerTooOld => Some(("server_too_old", Some(&entry.server.min))),
            Fit::ServerTooNew => Some(("server_too_new", entry.server.before.as_ref())),
        };
        let mut state: Vec<String> = view
            .installed
            .iter()
            .map(|version| {
                tx.t("updates.indexes.installed")
                    .replace("{version}", version)
            })
            .collect();
        if let Some((why, bound)) = held {
            state.push(tx.t(&format!("updates.why.{why}")).replace(
                "{version}",
                &bound.map(ToString::to_string).unwrap_or_default(),
            ));
        }
        if state.is_empty() {
            state.push(tx.t("updates.indexes.not_installed"));
        }
        let state = state.join(" · ");
        let mut row = vec![
            match &entry.page {
                Some(page) => Cell::Link {
                    text,
                    url: page.clone(),
                },
                None => Cell::text(text),
            },
            Cell::code(entry.version.to_string()),
            Cell::text(range.replace("{min}", &entry.server.min.to_string())),
            if held.is_some() {
                Cell::Warning { text: state }
            } else {
                Cell::text(state)
            },
        ];
        if acting {
            let free = entry.kind == EntryKind::App && held.is_none() && view.installed.is_none();
            row.push(if free {
                let confirm = if signed.is_some() {
                    "updates.install.confirm"
                } else {
                    "updates.install.confirm_unsigned"
                };
                Cell::Command {
                    label: tx.t("updates.install.action"),
                    command: call(
                        "updates_install",
                        json!({"index": index.id, "key": entry.key}),
                    )
                    .confirmed(
                        tx.t(confirm)
                            .replace("{version}", &entry.version.to_string())
                            .replace("{app}", name)
                            .replace("{index}", &index.name),
                    ),
                }
            } else {
                Cell::Empty
            });
        }
        row
    };
    Block::Table {
        title: tx
            .t("updates.indexes.entries")
            .replace("{index}", &index.name),
        note: Some(
            signed
                .clone()
                .unwrap_or_else(|| tx.t("updates.indexes.unsigned_note")),
        ),
        columns,
        rows: index.entries.iter().map(row).collect(),
    }
}

fn programs_notice(tx: &Texts<'_>, tone: Tone, text: String, code: Option<String>) -> Block {
    Block::Notice {
        title: tx.t("updates.programs.title"),
        tone,
        text,
        detail: None,
        code,
    }
}

/// The server has nowhere to keep programs, and what to write.
pub(crate) fn no_directory(tx: &Texts<'_>, title: String) -> Block {
    Block::Notice {
        title,
        tone: Tone::NotConfigured,
        text: tx.t("updates.programs.no_directory"),
        detail: None,
        code: Some("[state]\npath = \"/var/lib/paapeos/state.redb\"".to_string()),
    }
}

/// Why the programs kept cannot be shown.
pub(crate) fn failed_programs(tx: &Texts<'_>, refusal: &Refusal) -> Block {
    programs_notice(
        tx,
        Tone::Failed,
        tx.t("state.failed"),
        Some(refusal.message.clone()),
    )
}

/// The programs kept for the house's devices, each file a link a phone's
/// browser downloads it from; then those the indexes list that could be
/// kept. Nothing when no index is read and nothing is kept.
pub(crate) fn programs(
    tx: &Texts<'_>,
    overview: &Overview,
    offers: &Offers,
    can_keep: bool,
) -> Vec<Block> {
    let kept = &offers.programs;
    if overview.indexes.is_empty() && kept.is_empty() {
        return Vec::new();
    }
    let acting = may_act(tx);
    let mut blocks = Vec::new();
    if !kept.is_empty() {
        blocks.push(kept_table(tx, kept, acting));
    }
    if !can_keep {
        blocks.push(no_directory(tx, tx.t("updates.programs.title")));
        return blocks;
    }
    let free: Vec<_> = overview
        .indexes
        .iter()
        .flat_map(|index| index.entries.iter().map(move |view| (index, view)))
        .filter(|(index, view)| {
            view.entry.kind == EntryKind::Program
                && view.fit == Fit::Fits
                // The server itself is no program of a device.
                && !(index.id == PROJECT && view.entry.key == SERVER_KEY)
                && kept.iter().all(|offer| offer.key != view.entry.key)
        })
        .collect();
    if free.is_empty() {
        if kept.is_empty() {
            let text = tx.t("updates.programs.none");
            blocks.push(programs_notice(tx, Tone::Empty, text, None));
        }
        return blocks;
    }
    let mut columns = vec![
        Column::text(tx.t("updates.programs.col.program")),
        Column::text(tx.t("updates.programs.col.version")),
        Column::text(tx.t("updates.programs.col.index")),
    ];
    if acting {
        columns.push(Column::text(tx.t("updates.col.action")));
    }
    let row = |(index, view): (&IndexView, &EntryView)| {
        let entry = &view.entry;
        let name = entry.names.pick(&entry.name, tx.lang.code());
        let unsigned = !matches!(index.trust, Some(Trust::Signed { .. }));
        let mut row = vec![
            Cell::text(name),
            Cell::code(entry.version.to_string()),
            if unsigned {
                Cell::Warning {
                    text: format!("{} · {}", index.id, tx.t("updates.programs.unsigned")),
                }
            } else {
                Cell::code(index.id.clone())
            },
        ];
        if acting {
            let mut confirm = tx
                .t("updates.programs.keep_confirm")
                .replace("{program}", name)
                .replace("{version}", &entry.version.to_string());
            if unsigned {
                confirm = format!("{confirm} {}", tx.t("updates.programs.unsigned_note"));
            }
            row.push(Cell::Command {
                label: tx.t("updates.programs.keep"),
                command: call("updates_keep", json!({"index": index.id, "key": entry.key}))
                    .confirmed(confirm),
            });
        }
        row
    };
    blocks.push(Block::Table {
        title: tx.t("updates.programs.available"),
        note: Some(tx.t("updates.programs.available_note")),
        columns,
        rows: free.into_iter().map(row).collect(),
    });
    blocks
}

fn kept_table(tx: &Texts<'_>, kept: &[Offer], acting: bool) -> Block {
    let mut columns = vec![
        Column::text(tx.t("updates.programs.col.program")),
        Column::text(tx.t("updates.programs.col.version")),
        Column::text(tx.t("updates.programs.col.index")),
        Column::text(tx.t("updates.programs.col.download")),
    ];
    if acting {
        columns.push(Column::text(tx.t("updates.col.action")));
    }
    let mut rows = Vec::new();
    for offer in kept {
        for (at, file) in offer.files.iter().enumerate() {
            let mut row = vec![
                Cell::link(offer.name.clone(), offer.page.as_deref()),
                Cell::code(offer.version.to_string()),
                Cell::code(offer.index.clone()),
                Cell::Link {
                    text: format!("{} · {}", file.platform, format::bytes(tx.lang, file.size)),
                    url: file.url.clone(),
                },
            ];
            if acting {
                // Once for each program, on its first file.
                row.push(if at == 0 {
                    Cell::Command {
                        label: tx.t("updates.programs.forget"),
                        command: call("updates_forget", json!({"key": offer.key})).confirmed(
                            tx.t("updates.programs.forget_confirm")
                                .replace("{program}", &offer.name),
                        ),
                    }
                } else {
                    Cell::Empty
                });
            }
            rows.push(row);
        }
    }
    Block::Table {
        title: tx.t("updates.programs.title"),
        note: Some(tx.t("updates.programs.note")),
        columns,
        rows,
    }
}

fn schedule_form(tx: &Texts<'_>, overview: &Overview) -> Block {
    let weekdays = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
    let window = overview.window.map(|(start, _)| when(start));
    let window_time = overview
        .window
        .map(|(start, _)| day_and_time(start).1)
        .unwrap_or_default();
    let note = tx
        .t("updates.schedule_note")
        .replace("{when}", window.as_deref().unwrap_or_default());
    let number = |name: &str, label: &str, min: u64, max: u64, value: &str| Field {
        value: value.to_string(),
        ..Field::new(
            name,
            tx.t(label),
            FieldKind::Number {
                min: Some(min),
                max: Some(max),
            },
        )
    };
    let text = |name: &str, label: &str, value: &str, hint: &str| Field {
        value: value.to_string(),
        hint: Some(tx.t(hint)),
        ..Field::new(name, tx.t(label), FieldKind::Text)
    };
    Block::Form {
        title: tx.t("updates.schedule"),
        note: Some(note),
        command: call("updates_schedule", json!({})),
        fields: vec![
            number("week", "updates.field.week", 1, 5, "1"),
            Field {
                value: "sun".to_string(),
                ..Field::new(
                    "weekday",
                    tx.t("updates.field.weekday"),
                    FieldKind::Choice {
                        options: weekdays
                            .iter()
                            .map(|d| Choice::new(*d, tx.t(&format!("updates.weekday.{d}"))))
                            .collect(),
                    },
                )
            },
            text(
                "start",
                "updates.field.start",
                &window_time,
                "updates.field.utc",
            ),
            number("hours", "updates.field.hours", 1, 24, "3"),
            text(
                "night_start",
                "updates.field.night_start",
                "02:00",
                "updates.field.utc",
            ),
            text(
                "night_end",
                "updates.field.night_end",
                "05:00",
                "updates.field.utc",
            ),
        ],
        submit: tx.t("updates.schedule_save"),
        error: None,
    }
}

/// The updates screen (`GET /api/v1/updates/ui`).
#[must_use]
pub fn updates(tx: &Texts<'_>, overview: &Result<Overview, Refusal>) -> Screen {
    Screen {
        module: Module::Infra,
        title: tx.t("updates.title"),
        blocks: updates_blocks(tx, overview),
    }
}

fn run_state(tx: &Texts<'_>, state: RunState) -> Cell {
    let health = match state {
        RunState::Succeeded | RunState::Proposed => Health::Up,
        RunState::Restored | RunState::Skipped | RunState::Failed => Health::Degraded,
        RunState::Broken => Health::Down,
        _ => Health::Unknown,
    };
    Cell::Status {
        health,
        label: tx.t(&format!("updates.run.{}", state.as_str())),
    }
}

/// What changes in this item, in one sentence.
fn change_sentence(tx: &Texts<'_>, status: &ItemStatus) -> String {
    let Some(candidate) = status
        .candidate
        .as_ref()
        .filter(|_| !status.candidate_is_same())
    else {
        return tx.t("updates.headline.item_up_to_date");
    };
    if matches!(&status.installed.installed, Installed::Packages(_)) {
        return tx
            .t("updates.change.packages")
            .replace("{to}", &candidate.version);
    }
    let key = format!("updates.change.{}", candidate.class.as_str());
    let from = place::plain(&current(status)).to_string();
    let to = place::plain(&candidate.version).to_string();
    tx.t(&key).replace("{from}", &from).replace("{to}", &to)
}

/// One item in detail (`POST /api/v1/ui/open` with an updates item), with
/// what can be done to it when the reader `acts` on it.
#[must_use]
pub fn item(
    tx: &Texts<'_>,
    status: &Result<ItemStatus, Refusal>,
    runs: &[Run],
    apply: bool,
    acts: bool,
) -> Screen {
    item_with_product(tx, status, &[], runs, apply, acts)
}

/// One item in detail, with the other pieces of its product, when it has
/// more than one.
#[must_use]
pub fn item_with_product(
    tx: &Texts<'_>,
    status: &Result<ItemStatus, Refusal>,
    product: &[ItemStatus],
    runs: &[Run],
    apply: bool,
    acts: bool,
) -> Screen {
    let item_title = tx.t("updates.item");
    let status = match status {
        Ok(status) => status,
        Err(refusal) => {
            return Screen {
                module: Module::Infra,
                title: item_title.clone(),
                blocks: vec![Block::Notice {
                    title: item_title,
                    tone: Tone::Empty,
                    text: tx.t("updates.no_item"),
                    detail: None,
                    code: Some(refusal.message.clone()),
                }],
            }
        }
    };
    let name = status.installed.item.to_string();
    let grouped = if product.len() > 1 {
        products(product.iter()).into_iter().next()
    } else {
        None
    };
    let screen_title = grouped.as_ref().map_or_else(
        || status.installed.item.name.clone(),
        |group| place::product_title(tx, group),
    );
    let candidate = status
        .candidate
        .as_ref()
        .filter(|_| !status.candidate_is_same());
    let headline = match candidate {
        Some(c) => format!(
            "{} → {}",
            place::plain(&current(status)),
            place::plain(&c.version)
        ),
        None => tx.t("updates.headline.item_up_to_date"),
    };
    let advisories = if status.coverage.checked() || !status.advisories.is_empty() {
        status.advisories.len().to_string()
    } else {
        tx.t("updates.coverage.not_checked").to_string()
    };
    let mut blocks = vec![Block::Hero {
        eyebrow: item_title,
        headline,
        health: if status.decision.urgent {
            Health::Down
        } else if candidate.is_some() {
            Health::Degraded
        } else {
            Health::Up
        },
        facts: vec![
            Fact {
                value: when_text(tx, status),
                label: why_text(tx, status),
            },
            Fact {
                value: advisories,
                label: tx.t("updates.fact.advisories"),
            },
            Fact {
                value: status.fixes.len().to_string(),
                label: tx.t("updates.fact.fixed"),
            },
        ],
    }];
    if let Some(error) = &status.newer_error {
        blocks.push(Block::Notice {
            title: tx.t("updates.newer"),
            tone: Tone::NotConfigured,
            text: tx.t("updates.newer_unknown"),
            detail: None,
            code: Some(error.clone()),
        });
    }
    if product.len() > 1 {
        let rows = product
            .iter()
            .map(|one| {
                let item = &one.installed.item;
                let next = one
                    .candidate
                    .as_ref()
                    .filter(|_| !one.candidate_is_same())
                    .map(|candidate| place::plain(&candidate.version).to_string())
                    .unwrap_or_default();
                vec![
                    Cell::Open {
                        text: place::called(tx, item),
                        target: Target::UpdatesItem {
                            item: item.to_string(),
                        },
                    },
                    Cell::code(place::plain(&current(one))),
                    if next.is_empty() {
                        Cell::Empty
                    } else {
                        Cell::code(next)
                    },
                    Cell::text(when_text(tx, one)),
                ]
            })
            .collect();
        blocks.push(Block::Table {
            title: tx.t("updates.pieces"),
            note: None,
            columns: vec![
                Column::text(tx.t("updates.col.item")),
                Column::text(tx.t("updates.col.now")),
                Column::text(tx.t("updates.col.next")),
                Column::text(tx.t("updates.col.state")),
            ],
            rows,
        });
    }
    let mut changes = vec![vec![
        Cell::text(tx.t("updates.col.what")),
        Cell::text(change_sentence(tx, status)),
    ]];
    if let Installed::Packages(report) = &status.installed.installed {
        if report.reboot_required {
            changes.push(vec![
                Cell::text(tx.t("updates.restart")),
                Cell::Warning {
                    text: tx.t("updates.restart_text"),
                },
            ]);
        }
        if report.lists_refreshed_at > 0 && report.lists_are_old() {
            let (date, _) = day_and_time(report.lists_refreshed_at);
            changes.push(vec![
                Cell::text(tx.t("updates.lists")),
                Cell::Warning {
                    text: tx.t("updates.lists_old").replace("{date}", &date),
                },
            ]);
        }
        if candidate.is_some() && !report.can_apply {
            changes.push(vec![Cell::text(tx.t("updates.allow")), Cell::code(ALLOW)]);
        }
    }
    if let Some(managed) = status.managed.then(|| tx.t("updates.managed")) {
        changes.push(vec![
            Cell::text(tx.t("updates.col.where")),
            Cell::text(managed),
        ]);
    }
    blocks.push(Block::Table {
        title: tx.t("updates.changes"),
        note: None,
        columns: vec![
            Column::text(tx.t("updates.col.what")),
            Column::text(tx.t("updates.col.value")),
        ],
        rows: changes,
    });
    let mut details = vec![
        vec![
            Cell::text(tx.t("updates.col.item")),
            Cell::code(name.clone()),
        ],
        vec![
            Cell::text(tx.t("updates.col.now")),
            Cell::code(match &status.installed.installed {
                Installed::Image { image, .. } => image.to_string(),
                _ => current(status),
            }),
        ],
    ];
    if let Some(c) = candidate {
        if !c.target.is_empty() {
            details.push(vec![
                Cell::text(tx.t("updates.col.next")),
                Cell::code(c.target.clone()),
            ]);
        }
        details.push(vec![
            Cell::text(tx.t("updates.col.class")),
            Cell::text(tx.t(&format!("updates.class.{}", c.class.as_str()))),
        ]);
        if let Some(beyond) = &c.beyond {
            details.push(vec![
                Cell::text(tx.t("updates.col.beyond")),
                Cell::code(beyond.clone()),
            ]);
        }
    }
    blocks.push(Block::Table {
        title: tx.t("updates.details"),
        note: None,
        columns: vec![
            Column::text(tx.t("updates.col.what")),
            Column::text(tx.t("updates.col.value")),
        ],
        rows: details,
    });
    match (&status.coverage, status.advisories.is_empty()) {
        (Coverage::Checked { scope, .. }, true) => blocks.push(Block::Notice {
            title: tx.t("updates.advisories"),
            tone: Tone::Good,
            text: tx.t("updates.none_found"),
            detail: Some(checked_text(tx, scope)),
            code: None,
        }),
        (coverage, true) => blocks.push(Block::Notice {
            title: tx.t("updates.advisories"),
            tone: Tone::NotConfigured,
            text: coverage_text(tx, coverage),
            detail: match coverage {
                Coverage::Unsupported { reason }
                | Coverage::Failed { reason }
                | Coverage::Partial { reason, .. } => Some(reason.clone()),
                _ => Some(tx.t("updates.not_checked_hint")),
            },
            code: None,
        }),
        _ => {
            let mut advisories = status.advisories.clone();
            advisories.sort_by(|a, b| {
                b.exploited
                    .cmp(&a.exploited)
                    .then(b.severity.cmp(&a.severity))
                    .then(a.id.cmp(&b.id))
            });
            // What was looked at to find them, and what was not.
            let read = match &status.coverage {
                Coverage::Checked { scope, .. } => checked_text(tx, scope),
                Coverage::Unsupported { reason }
                | Coverage::Failed { reason }
                | Coverage::Partial { reason, .. } => {
                    let state = coverage_text(tx, &status.coverage);
                    format!("{state}: {}.", reason.trim_end_matches('.'))
                }
                other => format!("{}.", coverage_text(tx, other)),
            };
            blocks.push(Block::Table {
                title: tx.t("updates.advisories"),
                note: Some(format!("{read} {}", tx.t("updates.advisories_note"))),
                columns: vec![
                    Column::text(tx.t("updates.col.advisory")),
                    Column::text(tx.t("updates.col.severity")),
                    Column::text(tx.t("updates.col.package")),
                    Column::text(tx.t("updates.col.exploited")),
                    Column::text(tx.t("updates.col.fixed_by")),
                ],
                rows: advisories
                    .iter()
                    .take(200)
                    .map(|a| {
                        vec![
                            match &a.url {
                                Some(url) => Cell::Link {
                                    text: a.name().to_string(),
                                    url: url.clone(),
                                },
                                None => Cell::code(a.name()),
                            },
                            Cell::text(tx.t(&format!("updates.severity.{}", a.severity.as_str()))),
                            Cell::code(a.package.clone()),
                            match (a.exploited, a.epss) {
                                (Some(true), _) => Cell::Warning {
                                    text: tx.t("updates.exploited"),
                                },
                                (_, Some(epss)) => {
                                    Cell::text(format!("EPSS {:.1}%", f64::from(epss) / 10.0))
                                }
                                (Some(false), None) => {
                                    Cell::text(tx.t("updates.not_known_exploited"))
                                }
                                (None, None) => Cell::Empty,
                            },
                            if status.fixes.iter().any(|f| f == a.name()) {
                                Cell::text(tx.t("updates.yes"))
                            } else {
                                Cell::Empty
                            },
                        ]
                    })
                    .collect(),
            });
        }
    }
    if acts {
        let target = json!({"item": name});
        let mut actions = Vec::new();
        if apply && status.appliable && candidate.is_some() && status.fit == Fit::Fits {
            actions.push((
                tx.t("updates.action.update"),
                call("updates_apply", target.clone()).confirmed(confirm_text(tx, status)),
            ));
        }
        if candidate.is_some() {
            actions.push((
                tx.t("updates.action.postpone"),
                call("updates_postpone", json!({"item": name, "days": 7})),
            ));
            actions.push((
                tx.t("updates.action.skip"),
                call("updates_skip", target.clone()),
            ));
        }
        actions.push(if status.prefs.pinned {
            (
                tx.t("updates.action.unpin"),
                call("updates_pin", json!({"item": name, "pinned": false})),
            )
        } else {
            (
                tx.t("updates.action.pin"),
                call("updates_pin", json!({"item": name, "pinned": true})),
            )
        });
        actions.push(if status.prefs.auto == Some(false) {
            (
                tx.t("updates.action.auto_on"),
                call("updates_auto", json!({"item": name, "auto": "on"})),
            )
        } else {
            (
                tx.t("updates.action.auto_off"),
                call("updates_auto", json!({"item": name, "auto": "off"})),
            )
        });
        // Nor has a machine's packages, nor an app: its manifest is the
        // index's newest.
        if apply
            && !matches!(
                status.installed.item.kind,
                ItemKind::App | ItemKind::Packages
            )
            && runs.iter().any(|r| r.state == RunState::Succeeded)
        {
            actions.push((
                tx.t("updates.action.restore"),
                call("updates_restore", target).confirmed(
                    tx.t("updates.confirm.restore")
                        .replace("{item}", &screen_title),
                ),
            ));
        }
        blocks.push(Block::Table {
            title: tx.t("updates.actions"),
            note: None,
            columns: vec![Column::text(tx.t("updates.col.action"))],
            rows: actions
                .into_iter()
                .map(|(label, command)| {
                    // After an action, the item's page again.
                    let command = command.then(Target::UpdatesItem { item: name.clone() });
                    vec![Cell::Command { label, command }]
                })
                .collect(),
        });
    }
    if !runs.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("updates.history"),
            note: None,
            columns: vec![
                Column::text(tx.t("updates.col.started")),
                Column::text(tx.t("updates.col.next")),
                Column::text(tx.t("updates.col.state")),
                Column::text(tx.t("updates.col.detail")),
            ],
            rows: runs
                .iter()
                .take(20)
                .map(|run| {
                    vec![
                        Cell::text(format::timestamp(&time::rfc3339(run.started))),
                        Cell::code(place::plain(&run.version)),
                        run_state(tx, run.state),
                        match (&run.proposal, &run.detail) {
                            (Some(url), _) => Cell::Link {
                                text: tx.t("updates.change_request"),
                                url: url.clone(),
                            },
                            (None, Some(detail)) => Cell::text(detail.clone()),
                            _ => Cell::Empty,
                        },
                    ]
                })
                .collect(),
        });
    }
    Screen {
        module: Module::Infra,
        title: screen_title,
        blocks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::i18n::{I18n, Lang};
    use paapeos_core::updates::index::ServerRange;
    use paapeos_core::updates::packages::PackageReport;
    use paapeos_core::updates::policy::{Candidate, Decision, ItemPrefs, Why};
    use paapeos_core::updates::version::ChangeClass;
    use paapeos_core::updates::view::Scan;
    use paapeos_core::updates::{Advisory, InstalledItem, Traits};

    /// The app `name` with a newer version that `fit`s this server or not.
    fn app(name: &str, fit: Fit) -> ItemStatus {
        let (when, why) = match fit {
            Fit::Fits => (When::Manual, Why::AutoOff),
            Fit::ServerTooOld => (When::Held, Why::ServerTooOld),
            Fit::ServerTooNew => (When::Held, Why::ServerTooNew),
        };
        ItemStatus {
            installed: InstalledItem {
                item: format!("app:apps/home/{name}").parse().unwrap(),
                installed: Installed::App {
                    version: "1.0.0".into(),
                    exact: format!("{name}:1.0.0"),
                    index: None,
                    address: None,
                },
                traits: Traits::default(),
                health: None,
                product: None,
            },
            candidate: Some(Candidate {
                class: ChangeClass::Minor,
                version: "1.2.0".into(),
                target: format!("{name}:1.2.0"),
                beyond: None,
                server: Some(ServerRange {
                    min: "0.14.0".parse().unwrap(),
                    before: Some("0.20.0".parse().unwrap()),
                }),
            }),
            fit,
            advisories: Vec::new(),
            fixes: Vec::new(),
            coverage: Coverage::NotChecked,
            newer_error: None,
            decision: Decision {
                when,
                why,
                urgent: false,
            },
            next: None,
            appliable: true,
            managed: false,
            prefs: ItemPrefs::default(),
        }
    }

    fn sentence(items: Vec<ItemStatus>) -> (String, Health) {
        let overview = Overview {
            enabled: true,
            scan: Some(Scan {
                items,
                ..Scan::default()
            }),
            ..Overview::default()
        };
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "Home lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let blocks = updates_blocks(&tx, &Ok(overview));
        assert!(matches!(blocks[0], Block::Figure { .. }));
        let answer = blocks.into_iter().find_map(|block| match block {
            Block::Hero {
                eyebrow,
                headline,
                health,
                facts,
            } => Some((
                format!(
                    "{} {}: {headline} {eyebrow}",
                    facts[0].value, facts[0].label
                ),
                health,
            )),
            _ => None,
        });
        answer.expect("an answer")
    }

    #[test]
    fn who_may_act_looks_now_and_comes_back_to_the_updates() {
        let i18n = I18n::load().unwrap();
        let overview = Overview {
            enabled: true,
            ..Overview::default()
        };
        let looks = |role| {
            let caller = paapeos_core::model::Principal {
                name: "ana".into(),
                role,
            };
            let tx = Texts {
                i18n: &i18n,
                lang: Lang::En,
                site: "Home lab",
                adapters: &[],
                caller: Some(&caller),
                asker: &paapeos_core::people::NOBODY,
            };
            updates_blocks(&tx, &Ok(overview.clone()))
                .iter()
                .any(|block| {
                    matches!(
                        block,
                        Block::Form { command: Command::Call { action, then: Some(then), .. }, .. }
                            if action == "updates_scan" && **then == Target::Updates
                    )
                })
        };
        assert!(looks(paapeos_core::model::Role::Operator));
        assert!(!looks(paapeos_core::model::Role::Viewer));
    }

    /// The page of `status`, as text.
    fn page(status: ItemStatus) -> String {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "Home lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        serde_json::to_string(&super::item(&tx, &Ok(status), &[], true, false)).unwrap()
    }

    #[test]
    fn an_item_not_checked_does_not_say_zero_vulnerabilities() {
        let mut status = app("notes", Fit::Fits);
        status.candidate = None;
        status.coverage = Coverage::NotChecked;
        let page = page(status);
        assert!(page.contains("\"value\":\"Not checked\""), "{page}");
        assert!(
            !page.contains("\"value\":\"0\",\"label\":\"vulnerabilities\""),
            "{page}"
        );
    }

    #[test]
    fn an_items_flaws_come_with_what_was_read() {
        let found = |coverage| ItemStatus {
            advisories: vec![Advisory {
                id: "CVE-2026-0001".into(),
                aliases: Vec::new(),
                package: "openssl".into(),
                severity: Default::default(),
                fixed: Vec::new(),
                exploited: None,
                epss: None,
                summary: String::new(),
                url: None,
            }],
            coverage,
            ..app("notes", Fit::Fits)
        };
        let partial = page(found(Coverage::Partial {
            at: 1,
            reason: "a layer was too large to read".into(),
        }));
        assert!(partial.contains("CVE-2026-0001"));
        assert!(
            partial.contains("Partly checked: a layer was too large to read"),
            "{partial}"
        );
        let whole = page(found(Coverage::Checked {
            scope: SCOPE_LIBRARIES.into(),
            at: 1,
        }));
        assert!(whole.contains("Not read: Go, Java"), "{whole}");
    }

    #[test]
    fn a_machines_page_says_when_its_package_lists_are_old() {
        let of = |refreshed| {
            let mut status = app("nas", Fit::Fits);
            status.candidate = None;
            status.installed.installed = Installed::Packages(PackageReport {
                at: 1_797_501_600,
                lists_refreshed_at: refreshed,
                ..PackageReport::default()
            });
            page(status)
        };
        let old = of(1_789_000_000);
        assert!(
            old.contains("The package lists are from 2026-09-10: newer updates may exist."),
            "{old}"
        );
        for quiet in [1_797_501_000, 0] {
            assert!(!of(quiet).contains("The package lists are from"));
        }
    }

    #[test]
    fn the_sentence_counts_apart_what_the_servers_version_holds_back() {
        let old = || app("notes", Fit::ServerTooOld);
        let new = || app("lists", Fit::ServerTooNew);
        let free = || app("player", Fit::Fits);
        let (both, health) = sentence(vec![free(), old(), new()]);
        assert_eq!(
            both,
            "1 of 3: update waits It goes in when you choose. \
             2 newer versions held back by the version of paapeOS. Read only."
        );
        assert_eq!(health, Health::Degraded);
        let (held, health) = sentence(vec![old()]);
        assert_eq!(
            held,
            "0 up to date: 1 newer version held back by the version of paapeOS "
        );
        assert_eq!(health, Health::Up, "nobody has to do anything here");
        assert!(sentence(vec![free()])
            .0
            .starts_with("1 of 1: update waits "));
    }

    /// An image of `scope`, from one version to another.
    fn image(scope: &str, name: &str, from: &str, to: &str) -> ItemStatus {
        let mut status = app(name, Fit::Fits);
        status.installed.item = format!("image:cluster/{scope}/{name}").parse().unwrap();
        status.installed.installed = Installed::Image {
            image: from.parse().unwrap(),
            running: Some(format!("sha256:{}", "7c".repeat(32))),
        };
        if let Some(candidate) = &mut status.candidate {
            candidate.version = to.into();
        }
        status
    }

    fn cards(overview: Overview) -> Vec<(String, Vec<paapeos_core::presentation::ui::Card>)> {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "Home lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let blocks = updates_blocks(&tx, &Ok(overview)).into_iter();
        let rows = blocks.filter_map(|block| match block {
            Block::Cards { title, cards, .. } => Some((title, cards)),
            _ => None,
        });
        rows.collect()
    }

    #[test]
    fn the_parts_of_one_thing_are_one_row_and_no_digest_is_read() {
        let mut urgent = image("db", "store", "example.org/store:16.3", "16.4");
        urgent.fixes = vec!["CVE-2026-0001".into()];
        urgent.decision.urgent = true;
        let mut quiet = image("web", "wiki", "example.org/wiki:2.0", "2.0");
        quiet.candidate = None;
        let items = vec![
            image("edge", "proxy", "example.org/proxy:1.21.3", "1.21.4"),
            image("edge", "hook", "example.org/hook:1.21.3", "1.21.4"),
            image("search", "index", "example.org/index:22", "22@7c400d78"),
            urgent,
            quiet,
        ];
        let overview = Overview {
            enabled: true,
            scan: Some(Scan {
                items,
                ..Scan::default()
            }),
            ..Overview::default()
        };
        let lists = cards(overview);
        assert_eq!(lists[0].0, "3 to update");
        let row = |at: usize| {
            let card = &lists[0].1[at];
            (card.title.as_str(), card.subtitle.as_deref().unwrap())
        };
        // What fixes a known flaw stands first, with its mark.
        assert_eq!(row(0), ("store", "16.3 \u{2192} 16.4 · fixes 1 flaw"));
        assert!(lists[0].1[0].status.is_some());
        assert_eq!(row(1), ("edge", "1.21.3 \u{2192} 1.21.4 · 2 parts"));
        assert_eq!(row(2), ("index", "same version, rebuilt"));
        assert_eq!(lists[0].1.len(), 3);
        assert_eq!(lists[1].0, "1 up to date");
        assert!(!format!("{lists:?}").contains("7c7c"));
    }

    fn in_product(
        mut status: ItemStatus,
        hint: paapeos_core::updates::products::ProductHint,
    ) -> ItemStatus {
        status.installed.product = Some(hint);
        status
    }

    #[test]
    fn longhorn_cert_manager_and_grafana_are_one_product_each_and_the_top_counts_them() {
        use paapeos_core::updates::products::{ProductHint, ProductLabel};
        let release = |name: &str| ProductHint {
            release: Some(name.into()),
            ..ProductHint::default()
        };
        let label = |name: &str| ProductHint {
            label: Some(ProductLabel {
                key: "app.kubernetes.io/part-of".into(),
                value: name.into(),
            }),
            ..ProductHint::default()
        };
        let mut items = Vec::new();
        for at in 0..10 {
            let from = if at == 0 { "1.7.1" } else { "1.7.2" };
            let mut one = image(
                "longhorn-system",
                &format!("longhorn-part-{at}"),
                &format!("ghcr.io/longhornio/longhorn-part:{}", from),
                "1.7.3",
            );
            one = in_product(one, release("longhorn"));
            items.push(one);
        }
        for name in ["controller", "webhook", "cainjector"] {
            let one = image(
                "cert-manager",
                name,
                &format!("quay.io/jetstack/cert-manager-{name}:v1.16.2"),
                "v1.17.0",
            );
            items.push(in_product(one, release("cert-manager")));
        }
        for name in ["grafana", "sidecar", "renderer"] {
            let one = image(
                "monitoring",
                name,
                &format!("docker.io/grafana/{name}:11.0.0"),
                "11.1.0",
            );
            items.push(in_product(one, label("grafana")));
        }
        let overview = Overview {
            enabled: true,
            apply: true,
            scan: Some(Scan {
                items,
                ..Scan::default()
            }),
            ..Overview::default()
        };
        let lists = cards(overview.clone());
        assert_eq!(lists[0].0, "3 to update");
        let titles: Vec<&str> = lists[0].1.iter().map(|card| card.title.as_str()).collect();
        assert_eq!(titles, ["longhorn", "cert-manager", "grafana"]);
        assert_eq!(lists[0].1.len(), 3);
        for card in &lists[0].1 {
            assert!(card.lines.is_empty(), "{:?}", card.lines);
            let subtitle = card.subtitle.as_deref().unwrap_or_default();
            assert!(subtitle.contains('\u{2192}'), "{subtitle}");
            assert!(subtitle.contains("part"), "{subtitle}");
        }
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "Home lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let blocks = updates_blocks(&tx, &Ok(overview.clone()));
        let Some(Block::Figure { figure, .. }) = blocks.first() else {
            panic!("a figure");
        };
        let paapeos_core::presentation::figure::Figure::Phase {
            total,
            behind,
            urgent,
            ..
        } = figure
        else {
            panic!("a phase");
        };
        assert_eq!((*total, *behind, *urgent), (3, 3, 0));
        let Some(Block::Hero { facts, .. }) = blocks.get(1) else {
            panic!("an answer");
        };
        assert_eq!(facts[0].value, "3");
        assert_eq!(facts[0].label, "of 3");
        // Tapping a product shows its pieces.
        let pieces: Vec<ItemStatus> = overview
            .scan
            .as_ref()
            .unwrap()
            .items
            .iter()
            .filter(|one| one.installed.item.scope == "longhorn-system")
            .cloned()
            .collect();
        let detail =
            super::item_with_product(&tx, &Ok(pieces[0].clone()), &pieces, &[], true, false);
        assert_eq!(detail.title, "longhorn");
        let page = serde_json::to_string(&detail).unwrap();
        assert!(page.contains("Pieces"));
        assert!(page.contains("image:cluster/longhorn-system/longhorn-part-0"));
    }

    #[test]
    fn a_source_that_failed_is_named_in_words_and_one_of_the_operator_by_its_name() {
        let failed = |name: &str| SourceOutcome {
            name: name.into(),
            ok: false,
            detail: Some("no such tag".into()),
        };
        let scan = Scan {
            sources: vec![
                failed("image_contents"),
                failed("registry"),
                failed("the shelf of ana"),
                SourceOutcome {
                    name: "osv".into(),
                    ok: true,
                    detail: None,
                },
            ],
            ..Scan::default()
        };
        let i18n = I18n::load().unwrap();
        let named = |lang: Lang| {
            let tx = Texts {
                i18n: &i18n,
                lang,
                site: "Home lab",
                adapters: &[],
                caller: None,
                asker: &paapeos_core::people::NOBODY,
            };
            let Some(Block::Table { rows, .. }) = sources_block(&tx, &scan) else {
                panic!("the sources that failed")
            };
            let name = |row: &Vec<Cell>| match &row[0] {
                Cell::Text { text } => text.clone(),
                other => panic!("{other:?}"),
            };
            rows.iter().map(name).collect::<Vec<_>>()
        };
        assert_eq!(
            named(Lang::En),
            [
                "What the images hold",
                "Image registries",
                "the shelf of ana"
            ]
        );
        // No key of the configuration is the name of a row, in any language.
        for lang in [Lang::Es, Lang::Pt] {
            let names = named(lang);
            assert_eq!(names.len(), 3, "{names:?}");
            assert!(!names.contains(&"image_contents".to_string()), "{names:?}");
            assert!(!names.contains(&"registry".to_string()), "{names:?}");
        }
    }

    #[test]
    fn a_run_is_a_job_at_its_step_and_what_stopped_has_no_number() {
        use paapeos_core::presentation::figure::Figure;
        use paapeos_core::updates::run::Trigger;
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::Pt,
            site: "Home lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let one = image("edge", "proxy", "example.org/proxy:1.21.3", "1.21.4");
        let run = Run {
            id: "1".into(),
            item: one.installed.item.clone(),
            from: "example.org/proxy:1.21.3".into(),
            restore: None,
            to: "example.org/proxy:1.21.4".into(),
            version: "1.21.4@7c400d78".into(),
            state: RunState::Applying,
            trigger: Trigger::Night,
            started: 1,
            updated: 2,
            deadline: None,
            before: None,
            snapshot: None,
            proposal: None,
            fixes: Vec::new(),
            detail: None,
        };
        let mut overview = Overview {
            enabled: true,
            apply: true,
            running: Some(run),
            scan: Some(Scan {
                items: vec![one],
                ..Scan::default()
            }),
            ..Overview::default()
        };
        let blocks = updates_blocks(&tx, &Ok(overview.clone()));
        let Block::Figure {
            figure: Figure::Phase { job: Some(job), .. },
            ..
        } = &blocks[0]
        else {
            panic!("{:?}", blocks[0]);
        };
        assert_eq!(job.name, "proxy · 1.21.3 \u{2192} 1.21.4");
        assert_eq!(job.steps, ["verificar", "copiar", "aplicar", "conferir"]);
        assert_eq!((job.at, job.failed), (2, false));
        overview.stopped = Some("proxy".into());
        let blocks = updates_blocks(&tx, &Ok(overview));
        assert!(blocks.iter().any(|block| matches!(
            block,
            Block::Hero { headline, facts, health: Health::Down, .. }
                if facts.is_empty() && headline == "As atualizações pararam"
        )));
    }

    #[test]
    fn an_item_says_what_changes_and_keeps_the_image_in_details() {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::Pt,
            site: "Home lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let one = image_status("proxy", "example.org/proxy:1.2.3", "1.2.4");
        let screen = item(&tx, &Ok(one), &[], false, false);
        let table = |title: &str| {
            screen.blocks.iter().find_map(|block| {
                if let Block::Table {
                    title: name, rows, ..
                } = block
                {
                    (name == title).then(|| rows.clone())
                } else {
                    None
                }
            })
        };
        let changes = table("O que muda").unwrap();
        let Some(Cell::Text { text }) = changes.first().and_then(|row| row.get(1)) else {
            panic!("{changes:?}");
        };
        assert_eq!(text.as_str(), "Correção: 1.2.3 → 1.2.4.");
        let details = format!("{:?}", table("Detalhes").unwrap());
        assert!(details.contains("image:"), "{details}");
        assert!(details.contains("9f4f96a3"), "{details}");
        // Nothing but the details has a digest.
        for block in &screen.blocks {
            let said = format!("{block:?}");
            let details = matches!(block, Block::Table { title, .. } if title == "Detalhes");
            assert!(details || !said.contains("9f4f96a3"), "{said}");
        }
    }

    fn image_status(name: &str, from: &str, to: &str) -> ItemStatus {
        let mut status = app(name, Fit::Fits);
        let digest = format!("sha256:9f4f96a3{}", "0".repeat(56));
        status.installed.item = format!("image:cluster/edge/{name}").parse().unwrap();
        status.installed.installed = Installed::Image {
            image: format!("{from}@{digest}").parse().unwrap(),
            running: None,
        };
        if let Some(candidate) = &mut status.candidate {
            candidate.class = ChangeClass::Patch;
            candidate.version = to.into();
            candidate.target = format!("{to}@{digest}");
        }
        status
    }
}
