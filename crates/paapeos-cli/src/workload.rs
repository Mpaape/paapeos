//! `paapeos workload`: why a workload is, or is not, running (ADR 24), and
//! its last lines for an operator who asks. Every text the workload or its
//! source wrote goes through the same cleaning as the rest of the screen:
//! control characters are shown escaped, never sent to the terminal.

use crate::apps::{draw, json_of, table};
use crate::commands::Ctx;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::model::{Health, WorkloadRef};
use paapeos_core::presentation::ui::{Block, Cell, LogLine, Stream, Tone};
use paapeos_core::workload::{Diagnosis, WorkloadLogs};
use serde_json::json;

/// Shows the diagnosis of `workload`, and its logs when `logs` is set.
///
/// # Errors
///
/// Any error of the client: not found, not an operator for the logs.
pub(crate) async fn show(
    client: &Client,
    workload: &WorkloadRef,
    logs: bool,
    tail: Option<usize>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let diagnosis = client.diagnose(workload).await?;
    let lines = if logs {
        Some(client.workload_logs(workload, tail).await?)
    } else {
        None
    };
    if ctx.json {
        return ctx.json_value(&json!({
            "diagnosis": json_of(&diagnosis),
            "logs": lines.as_ref().map(json_of),
        }));
    }
    let mut blocks = diagnosis_blocks(ctx, &diagnosis);
    if let Some(lines) = &lines {
        blocks.extend(log_blocks(ctx, lines));
    }
    draw(ctx, blocks)
}

fn diagnosis_blocks(ctx: &Ctx<'_>, diagnosis: &Diagnosis) -> Vec<Block> {
    let mut blocks = Vec::new();
    if let Some(reason) = diagnosis.reason() {
        blocks.push(Block::Notice {
            title: diagnosis.workload.to_string(),
            tone: Tone::Failed,
            text: ctx.t(reason.text_key()),
            detail: Some(ctx.t(reason.suggestion().text_key())),
            code: None,
        });
    }
    let instances = diagnosis
        .instances
        .iter()
        .map(|instance| {
            let reason = instance
                .reason
                .map(|reason| ctx.t(reason.text_key()))
                .into_iter()
                .chain(instance.detail.clone())
                .collect::<Vec<_>>()
                .join(" · ");
            vec![
                Cell::text(instance.name.as_str()),
                Cell::optional(instance.machine.as_deref()),
                Cell::text(ctx.t(instance.phase.text_key())),
                Cell::Status {
                    health: if instance.ready {
                        Health::Up
                    } else {
                        Health::Down
                    },
                    label: ctx.t(if instance.ready {
                        "health.up"
                    } else {
                        "health.down"
                    }),
                },
                Cell::text(instance.restarts.to_string()),
                Cell::optional(Some(reason.as_str())),
            ]
        })
        .collect();
    blocks.push(table(
        ctx,
        "workload.instances",
        &[
            "infra.name",
            "workload.machine",
            "workload.phase",
            "infra.ready",
            "workload.restarts",
            "workload.reason",
        ],
        instances,
    ));
    let events = diagnosis
        .events
        .iter()
        .map(|event| {
            vec![
                Cell::optional(event.at.as_deref()),
                Cell::text(event.object.as_str()),
                if event.warning {
                    Cell::Warning {
                        text: event.reason.clone(),
                    }
                } else {
                    Cell::text(event.reason.as_str())
                },
                Cell::text(event.message.as_str()),
                Cell::text(event.count.to_string()),
            ]
        })
        .collect();
    blocks.push(table(
        ctx,
        "workload.events",
        &[
            "workload.when",
            "workload.object",
            "workload.reason",
            "workload.message",
            "workload.count",
        ],
        events,
    ));
    blocks
}

fn log_blocks(ctx: &Ctx<'_>, logs: &WorkloadLogs) -> Vec<Block> {
    logs.instances
        .iter()
        .map(|instance| Block::Log {
            title: format!("{} · {}", ctx.t("workload.logs"), instance.instance),
            note: Some(ctx.t("workload.outside_text")),
            lines: instance
                .lines
                .iter()
                .map(|line| LogLine {
                    stream: Stream::Output,
                    text: line.clone(),
                })
                .collect(),
        })
        .collect()
}
