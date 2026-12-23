//! Settings → Reports (ADR 60): the failures people reported, one line for
//! each code and place. An operator marks one solved, or opens a new issue
//! of the project in their own browser, with the facts already written.

use super::{button, place, screen, Texts};
use crate::actions::catalog::REPORTS_SOLVE;
use crate::reports::ReportGroup;
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::ui::{Block, Cell, Column, Command, Screen, Tone};
use paapeos_core::settings::SettingsPart;
use serde_json::json;

/// The groups of reports; `None` when this server keeps no reports.
#[must_use]
pub fn reports(tx: &Texts<'_>, groups: Option<&[ReportGroup]>) -> Screen {
    let block = match groups {
        None => Block::Notice {
            title: tx.t("settings.part.reports"),
            tone: Tone::NotConfigured,
            text: tx.t("reports.not_kept"),
            detail: None,
            code: None,
        },
        Some([]) => tx.empty(tx.t("settings.part.reports")),
        Some(groups) => Block::Table {
            title: tx.t("settings.part.reports"),
            note: Some(tx.t("reports.read_first")),
            columns: vec![
                Column::text(tx.t("reports.code")),
                Column::text(tx.t("reports.place")),
                Column::text(tx.t("reports.application")),
                Column::number(tx.t("reports.count")),
                Column::text(tx.t("reports.last")),
                Column::text(tx.t("reports.running")),
                Column::text(tx.t("reports.notes")),
                Column::text(String::new()),
                Column::text(String::new()),
            ],
            rows: groups.iter().map(|group| row(tx, group)).collect(),
        },
    };
    screen(
        tx,
        Module::Overview,
        Some(SettingsPart::Reports),
        vec![block],
    )
}

fn row(tx: &Texts<'_>, group: &ReportGroup) -> Vec<Cell> {
    let client = serde_json::to_value(group.client)
        .ok()
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .map(|client| tx.t(&format!("reports.client.{client}")))
        .unwrap_or_default();
    let solved = if group.solved {
        Cell::Status {
            health: Health::Up,
            label: tx.t("reports.solved"),
        }
    } else {
        button(
            tx.t("reports.solve"),
            Command::Call {
                action: REPORTS_SOLVE.to_string(),
                arguments: std::iter::once(("key".to_string(), json!(group.key))).collect(),
                confirm: None,
                then: Some(Box::new(place(SettingsPart::Reports, None))),
            },
        )
    };
    vec![
        Cell::code(group.code.clone()),
        Cell::code(group.place.clone()),
        Cell::text(client),
        Cell::text(group.count.to_string()),
        Cell::text(group.last.clone()),
        Cell::Tags {
            tags: group
                .versions
                .iter()
                .chain(&group.systems)
                .chain(&group.ended)
                .cloned()
                .collect(),
        },
        if group.notes.is_empty() {
            Cell::Empty
        } else {
            Cell::text(group.notes.join(" · "))
        },
        Cell::Link {
            text: tx.t("reports.open_issue"),
            url: group.issue.clone(),
        },
        solved,
    ]
}
