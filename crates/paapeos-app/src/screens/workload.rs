//! The screen of one workload: why it is, or is not, running (ADR 24).
//!
//! Reasons in the source's words, event messages and log lines are outside
//! text. They go into plain text cells and log lines only, which every
//! front end draws as text (escaped on the web), and a note says where they
//! come from. The suggested action is paapeOS's own words.

use super::Texts;
use crate::workloads::WorkloadError;
use paapeos_core::model::{Health, Module, WorkloadRef};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{
    Block, Card, CardStyle, Cell, Column, Fact, LogLine, Screen, Stream, Target, Tone,
};
use paapeos_core::workload::{Diagnosis, Instance, LogLimits, WorkloadLogs};

/// What the reader may see of the logs.
pub enum Logs<'a> {
    /// The caller is not an operator: the logs are not read.
    NotForYou,
    /// An operator who did not ask for them yet: reading is audited and
    /// counts against their actions, so it is a link, not a page view.
    Offer(String),
    /// What reading them gave.
    Read(&'a Result<WorkloadLogs, WorkloadError>),
}

impl Texts<'_> {
    /// `key` with each `{name}` replaced by its value.
    pub(super) fn with(&self, key: &str, values: &[(&str, &str)]) -> String {
        values.iter().fold(self.t(key), |text, (name, value)| {
            text.replace(&format!("{{{name}}}"), value)
        })
    }
}

/// How the instances are doing, together.
fn health_of(instances: &[Instance]) -> Health {
    let ready = instances.iter().filter(|i| i.ready).count();
    if instances.is_empty() {
        Health::Unknown
    } else if ready == instances.len() {
        Health::Up
    } else if ready == 0 {
        Health::Down
    } else {
        Health::Degraded
    }
}

/// The screen of `workload`, from its diagnosis and, for an operator, its
/// logs.
pub fn workload(
    tx: &Texts,
    workload: &WorkloadRef,
    diagnosis: &Result<Diagnosis, WorkloadError>,
    logs: Logs<'_>,
) -> Screen {
    let headline = format!("{}/{}", workload.scope, workload.name);
    let mut blocks = Vec::new();
    match diagnosis {
        Err(error) => {
            blocks.push(Block::Hero {
                eyebrow: workload.source.clone(),
                headline,
                health: Health::Unknown,
                facts: Vec::new(),
            });
            blocks.push(Block::Notice {
                title: tx.t("workload.diagnosis"),
                tone: Tone::Failed,
                text: tx.t("state.failed"),
                detail: None,
                code: Some(error.to_string()),
            });
        }
        Ok(diagnosis) => {
            let restarts: u64 = diagnosis.instances.iter().map(|i| i.restarts).sum();
            blocks.push(Block::Hero {
                eyebrow: workload.source.clone(),
                headline,
                health: health_of(&diagnosis.instances),
                facts: vec![
                    Fact {
                        value: diagnosis.instances.len().to_string(),
                        label: tx.t("workload.instances"),
                    },
                    Fact {
                        value: restarts.to_string(),
                        label: tx.t("workload.restarts"),
                    },
                    Fact {
                        value: tx.t(diagnosis.kind.text_key()),
                        label: tx.t("infra.kind"),
                    },
                ],
            });
            if let Some(reason) = diagnosis.reason() {
                blocks.push(Block::Notice {
                    title: tx.t("workload.suggestion"),
                    tone: Tone::Failed,
                    text: tx.t(reason.text_key()),
                    detail: Some(tx.t(reason.suggestion().text_key())),
                    code: None,
                });
            }
            blocks.push(instances_block(tx, &diagnosis.instances));
            blocks.push(events_block(tx, diagnosis));
        }
    }
    blocks.extend(logs_blocks(tx, workload, logs));
    Screen {
        module: Module::Infra,
        title: tx.t("workload.title"),
        blocks,
    }
}

fn instances_block(tx: &Texts, instances: &[Instance]) -> Block {
    let title = tx.t("workload.instances");
    if instances.is_empty() {
        return Block::Notice {
            title,
            tone: Tone::Empty,
            text: tx.t("workload.no_instances"),
            detail: None,
            code: None,
        };
    }
    Block::Table {
        title,
        note: Some(tx.t("workload.outside_text")),
        columns: vec![
            Column::text(tx.t("infra.name")),
            Column::text(tx.t("workload.machine")),
            Column::text(tx.t("workload.phase")),
            Column::text(tx.t("infra.ready")),
            Column::number(tx.t("workload.restarts")),
            Column::text(tx.t("workload.reason")),
            Column::text(tx.t("workload.last_end")),
        ],
        rows: instances
            .iter()
            .map(|instance| {
                let reason = match (&instance.reason, &instance.detail) {
                    (Some(reason), Some(detail)) => {
                        format!("{} · {detail}", tx.t(reason.text_key()))
                    }
                    (Some(reason), None) => tx.t(reason.text_key()),
                    (None, Some(detail)) => detail.clone(),
                    (None, None) => String::new(),
                };
                let ended = instance.last_termination.as_ref().map(|end| {
                    let mut parts = Vec::new();
                    if let Some(code) = end.exit_code {
                        parts.push(tx.with("workload.exit_code", &[("code", &code.to_string())]));
                    }
                    if let Some(reason) = end.reason {
                        parts.push(tx.t(reason.text_key()));
                    }
                    if let Some(detail) = &end.detail {
                        parts.push(detail.clone());
                    }
                    if let Some(at) = &end.finished_at {
                        parts.push(format::timestamp(at));
                    }
                    parts.join(" · ")
                });
                vec![
                    Cell::text(instance.name.as_str()),
                    Cell::optional(instance.machine.as_deref()),
                    Cell::text(tx.t(instance.phase.text_key())),
                    tx.status_cell(if instance.ready {
                        Health::Up
                    } else {
                        Health::Down
                    }),
                    Cell::text(instance.restarts.to_string()),
                    Cell::optional(Some(reason.as_str())),
                    Cell::optional(ended.as_deref()),
                ]
            })
            .collect(),
    }
}

fn events_block(tx: &Texts, diagnosis: &Diagnosis) -> Block {
    let title = tx.t("workload.events");
    if diagnosis.events.is_empty() {
        return Block::Notice {
            title,
            tone: Tone::Empty,
            text: tx.t("workload.no_events"),
            detail: None,
            code: None,
        };
    }
    Block::Table {
        title,
        note: Some(tx.t("workload.outside_text")),
        columns: vec![
            Column::text(tx.t("workload.when")),
            Column::text(tx.t("workload.object")),
            Column::text(tx.t("workload.reason")),
            Column::text(tx.t("workload.message")),
            Column::number(tx.t("workload.count")),
        ],
        rows: diagnosis
            .events
            .iter()
            .map(|event| {
                let reason = if event.warning {
                    Cell::Warning {
                        text: event.reason.clone(),
                    }
                } else {
                    Cell::text(event.reason.as_str())
                };
                let at = event
                    .at
                    .as_deref()
                    .map_or(Cell::Empty, |at| Cell::text(format::timestamp(at)));
                vec![
                    at,
                    Cell::text(event.object.as_str()),
                    reason,
                    Cell::text(event.message.as_str()),
                    Cell::text(event.count.to_string()),
                ]
            })
            .collect(),
    }
}

fn logs_blocks(tx: &Texts, workload: &WorkloadRef, logs: Logs<'_>) -> Vec<Block> {
    let title = tx.t("workload.logs");
    match logs {
        Logs::NotForYou => vec![Block::Notice {
            title,
            tone: Tone::Empty,
            text: tx.t("workload.logs_operators"),
            detail: None,
            code: None,
        }],
        Logs::Offer(url) => vec![Block::Cards {
            title,
            style: CardStyle::Panel,
            cards: vec![Card {
                title: tx.t("workload.logs_show"),
                lines: vec![tx.t("workload.logs_audited")],
                url: Some(url),
                target: Some(Target::Workload {
                    source: workload.source.clone(),
                    scope: workload.scope.clone(),
                    name: workload.name.clone(),
                    logs: Some(LogLimits::DEFAULT_LINES),
                }),
                ..Card::default()
            }],
        }],
        Logs::Read(Err(error)) => vec![Block::Notice {
            title,
            tone: Tone::Failed,
            text: tx.t("state.failed"),
            detail: None,
            code: Some(error.to_string()),
        }],
        Logs::Read(Ok(logs)) if logs.instances.is_empty() => vec![Block::Notice {
            title,
            tone: Tone::Empty,
            text: tx.t("workload.no_logs"),
            detail: None,
            code: None,
        }],
        Logs::Read(Ok(logs)) => logs
            .instances
            .iter()
            .map(|instance| {
                let mut note = vec![tx.with(
                    "workload.logs_bounds",
                    &[
                        ("lines", &logs.limits.lines.to_string()),
                        ("hours", &(logs.limits.since_seconds / 3600).to_string()),
                    ],
                )];
                if instance.truncated {
                    note.push(tx.t("workload.logs_truncated"));
                }
                if logs.redacted > 0 {
                    note.push(tx.with(
                        "workload.logs_redacted",
                        &[("count", &logs.redacted.to_string())],
                    ));
                }
                note.push(tx.t("workload.outside_text"));
                Block::Log {
                    title: format!("{title} · {}", instance.instance),
                    note: Some(note.join(" ")),
                    lines: instance
                        .lines
                        .iter()
                        .map(|line| LogLine {
                            stream: Stream::Output,
                            text: line.clone(),
                        })
                        .collect(),
                }
            })
            .collect(),
    }
}
