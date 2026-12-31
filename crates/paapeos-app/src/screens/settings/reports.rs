//! Settings → Reports (ADR 60): the failures people reported, one line for
//! each code and place. An operator marks one solved, or opens a new issue
//! of the project in their own browser, with the facts already written.

use super::{place, screen, Texts};
use crate::actions::catalog::REPORTS_SOLVE;
use crate::reports::ReportGroup;
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{
    Action, Block, Card, CardCommand, CardStyle, Command, Screen, Since, Status, Tone,
};
use paapeos_core::settings::SettingsPart;
use serde_json::json;

/// The groups of reports; `None` when this server keeps no reports.
#[must_use]
pub fn reports(tx: &Texts<'_>, groups: Option<&[ReportGroup]>) -> Screen {
    let blocks = match groups {
        None => vec![Block::Notice {
            title: String::new(),
            tone: Tone::NotConfigured,
            text: tx.t("reports.not_kept"),
            detail: None,
            code: None,
        }],
        Some([]) => vec![tx.empty(String::new())],
        Some(groups) => vec![
            Block::Notice {
                title: String::new(),
                tone: Tone::Empty,
                text: tx.t("reports.read_first"),
                detail: None,
                code: None,
            },
            Block::Cards {
                title: String::new(),
                style: CardStyle::Row,
                cards: groups.iter().map(|group| row(tx, group)).collect(),
            },
        ],
    };
    screen(tx, Module::Overview, Some(SettingsPart::Reports), blocks)
}

/// One failure: its code, where it happened and in which application, how
/// many reported it and when last, and what the applications were.
fn row(tx: &Texts<'_>, group: &ReportGroup) -> Card {
    let client = serde_json::to_value(group.client)
        .ok()
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .map(|client| tx.t(&format!("reports.client.{client}")))
        .unwrap_or_default();
    let pattern = tx.t("reports.last_at");
    let since = time::unix(&group.last).map(|unix| {
        let at = time::rfc3339(unix);
        Since {
            text: pattern.replace("{at}", &format::timestamp(&at)),
            pattern: pattern.clone(),
            at,
        }
    });
    let about: Vec<String> = group
        .versions
        .iter()
        .chain(&group.systems)
        .chain(&group.ended)
        .cloned()
        .collect();
    let mut lines = Vec::new();
    if !about.is_empty() {
        lines.push(about.join(" · "));
    }
    lines.extend(group.notes.iter().cloned());
    Card {
        title: group.code.clone(),
        subtitle: Some(if client.is_empty() {
            group.place.clone()
        } else {
            format!("{} · {client}", group.place)
        }),
        value: Some(tx.count(
            "reports.counted",
            u64::try_from(group.count).unwrap_or(u64::MAX),
        )),
        status: group.solved.then(|| Status {
            health: Health::Up,
            label: tx.t("reports.solved"),
        }),
        lines,
        since,
        action: Some(Action {
            label: tx.t("reports.open_issue"),
            url: group.issue.clone(),
            target: None,
        }),
        command: (!group.solved).then(|| CardCommand {
            label: tx.t("reports.solve"),
            command: Command::call(REPORTS_SOLVE, json!({ "key": group.key }))
                .then(place(SettingsPart::Reports, None)),
        }),
        ..Card::default()
    }
}
