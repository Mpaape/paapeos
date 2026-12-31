//! `paapeos comms`: the channels, the outbox, and sending (ADR 18); and
//! `paapeos command`, which runs a screen's command as any front end does.

use crate::actions::RunOptions;
use crate::apps::{ask, done, draw, json_of, table};
use crate::args::{CommsCommand, RoutesCommand};
use crate::commands::Ctx;
use crate::render::{Line, Role};
use crate::text::clean;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::api::commands::CommandAnswer;
use paapeos_core::comms::{DeliveryId, Message, MessageKind, Outcome, Priority, Recipient};
use paapeos_core::model::time;
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Cell, Command, Target};
use paapeos_core::settings::SettingsPart;
use serde_json::json;
use std::collections::BTreeMap;

/// A recipient as typed: an address when it holds `@`, a user otherwise.
fn recipient(text: &str) -> Recipient {
    if text.contains('@') {
        Recipient::Address(text.to_string())
    } else {
        Recipient::User(text.to_string())
    }
}

fn read(path: &std::path::Path) -> Result<String, CliError> {
    std::fs::read_to_string(path)
        .map_err(|error| CliError::Usage(format!("cannot read {}: {error}", path.display())))
}

/// An outcome on one line: the word, the reason, what the other end said.
fn outcome(last: Option<&Outcome>) -> String {
    match last {
        None => String::new(),
        Some(outcome) => {
            let reason = outcome
                .reason()
                .map(|reason| format!(" ({})", reason.slug()))
                .unwrap_or_default();
            clean(&format!("{}{reason}: {}", outcome.slug(), outcome.detail()))
        }
    }
}

/// Runs `paapeos comms ...`.
pub(crate) async fn run(
    client: &Client,
    command: Option<&CommsCommand>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    match command.unwrap_or(&CommsCommand::Channels) {
        CommsCommand::Channels => {
            let list = client.comms_channels().await?;
            if ctx.json {
                return ctx.json_value(&json_of(&list));
            }
            if !list.enabled {
                return ctx.lines(&[Line::of(ctx.t("cli.comms.off"), Role::Muted)]);
            }
            let rows = list
                .channels
                .iter()
                .map(|channel| {
                    vec![
                        Cell::text(&channel.name),
                        Cell::text(&channel.adapter),
                        Cell::text(clean(&channel.target)),
                        Cell::text(channel.stats.delivered.to_string()),
                        Cell::text(channel.stats.deferred.to_string()),
                        Cell::text(channel.stats.failed.to_string()),
                        Cell::text(outcome(channel.stats.last.as_ref())),
                    ]
                })
                .collect();
            let block = table(
                ctx,
                "cli.comms.channels",
                &[
                    "cli.comms.name",
                    "cli.comms.adapter",
                    "cli.comms.target",
                    "cli.comms.delivered",
                    "cli.comms.deferred",
                    "cli.comms.failed",
                    "cli.comms.last",
                ],
                rows,
            );
            draw(ctx, vec![block])
        }
        CommsCommand::Outbox {
            state,
            before,
            limit,
        } => {
            let list = client
                .comms_outbox(state.as_deref(), before.map(DeliveryId), *limit)
                .await?;
            if ctx.json {
                return ctx.json_value(&json_of(&list));
            }
            if !list.enabled {
                return ctx.lines(&[Line::of(ctx.t("cli.comms.off"), Role::Muted)]);
            }
            let rows = list
                .entries
                .iter()
                .map(|entry| {
                    let delivery = &entry.delivery;
                    let summary = entry.summary.as_ref();
                    vec![
                        Cell::text(delivery.id.to_string()),
                        Cell::text(format::timestamp(&time::rfc3339(delivery.updated_at))),
                        Cell::text(&delivery.channel),
                        Cell::text(clean(&delivery.address)),
                        Cell::text(delivery.state.slug()),
                        Cell::text(delivery.attempts.to_string()),
                        Cell::text(
                            summary
                                .map(|s| format!("{} · {}", s.kind.slug(), s.priority.slug()))
                                .unwrap_or_default(),
                        ),
                        Cell::text(clean(
                            summary
                                .and_then(|s| s.subject.as_deref())
                                .unwrap_or_default(),
                        )),
                        Cell::text(outcome(delivery.last.as_ref())),
                    ]
                })
                .collect();
            let block = table(
                ctx,
                "cli.comms.outbox",
                &[
                    "cli.comms.id",
                    "cli.comms.updated",
                    "cli.comms.channel",
                    "cli.comms.address",
                    "cli.comms.state",
                    "cli.comms.attempts",
                    "cli.comms.kind",
                    "cli.comms.subject",
                    "cli.comms.last",
                ],
                rows,
            );
            draw(ctx, vec![block])?;
            if let Some(next) = list.next {
                let next = next.to_string();
                ctx.lines(&[Line::of(
                    ctx.texts.fill("cli.comms.next", &[("before", &next)]),
                    Role::Muted,
                )])?;
            }
            Ok(())
        }
        CommsCommand::Send {
            to,
            kind,
            priority,
            subject,
            text,
            text_file,
            html_file,
            dedup_key,
            yes,
        } => {
            let kind: MessageKind = kind.parse().map_err(CliError::Usage)?;
            let priority: Priority = priority.parse().map_err(CliError::Usage)?;
            let text = match (text, text_file) {
                (Some(text), _) => text.clone(),
                (None, Some(path)) => read(path)?,
                (None, None) => String::new(),
            };
            let message = Message {
                kind,
                priority,
                recipient: recipient(to),
                subject: subject.clone(),
                text,
                html: html_file.as_deref().map(read).transpose()?,
                dedup_key: dedup_key.clone(),
                place: None,
            };
            message
                .validate()
                .map_err(|error| CliError::Usage(error.to_string()))?;
            ask(
                ctx,
                *yes,
                ctx.texts.fill("cli.comms.send_ask", &[("to", &clean(to))]),
            )?;
            let sent = client.comms_send(&message).await?;
            let line = if sent.duplicate {
                ctx.t("cli.comms.duplicate")
            } else {
                let count = sent.deliveries.len().to_string();
                ctx.texts.fill("cli.comms.sent", &[("count", &count)])
            };
            done(ctx, &json_of(&sent), line)
        }
        CommsCommand::Test { channel, to } => {
            let sent = client
                .comms_test(channel, to.as_deref().map(recipient))
                .await?;
            let line = ctx
                .texts
                .fill("cli.comms.tested", &[("channel", &clean(channel))]);
            done(ctx, &json_of(&sent), line)
        }
        CommsCommand::Routes { command, version } => {
            routes(client, command.as_ref(), *version, ctx).await
        }
        CommsCommand::Retry { id, yes } => {
            let id_text = id.to_string();
            ask(
                ctx,
                *yes,
                ctx.texts.fill("cli.comms.retry_ask", &[("id", &id_text)]),
            )?;
            let delivery = client.comms_retry(DeliveryId(*id)).await?;
            let line = ctx.texts.fill("cli.comms.retried", &[("id", &id_text)]);
            done(ctx, &json_of(&delivery), line)
        }
    }
}

/// Runs `paapeos comms routes ...`: the list is the Settings →
/// Communications screen; a change is an action of the catalog.
async fn routes(
    client: &Client,
    command: Option<&RoutesCommand>,
    expected_version: Option<u64>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let Some(command) = command else {
        let opened = client
            .open(&Target::Settings {
                part: SettingsPart::Comms,
                item: None,
            })
            .await?;
        if ctx.json {
            return ctx.json_value(&json_of(&opened.screen));
        }
        return ctx.lines(&crate::render::screen(&opened.screen));
    };
    let mut options = RunOptions {
        files: &[],
        dry_run: false,
        key: None,
        yes: false,
        wait: false,
    };
    let (id, mut arguments) = match command {
        RoutesCommand::Set {
            index,
            kinds,
            min_priority,
            channels,
            digest,
            test,
        } => {
            options.dry_run = *test;
            let mut arguments = json!({ "kinds": kinds, "channels": channels, "digest": digest });
            if let Some(index) = index {
                arguments["index"] = json!(index);
            }
            if let Some(priority) = min_priority {
                arguments["min_priority"] = json!(priority);
            }
            ("settings_comms_route_set", arguments)
        }
        RoutesCommand::Remove { index, yes } => {
            options.yes = *yes;
            ("settings_comms_route_remove", json!({ "index": index }))
        }
    };
    let version = match expected_version {
        Some(version) => version,
        None => client.get_json("api/v1/settings").await?["version"]
            .as_u64()
            .unwrap_or_default(),
    };
    arguments["version"] = json!(version);
    let json = arguments.to_string();
    crate::actions::call(client, id, &[], Some(&json), &options, ctx).await
}

/// Runs `paapeos open <json>`: draws the screen of a place a screen leads
/// to, as any front end does.
pub(crate) async fn open_place(
    client: &Client,
    target: &str,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let target: Target = serde_json::from_str(target)
        .map_err(|error| CliError::Usage(format!("the place is not a screen's place: {error}")))?;
    let opened = client.open(&target).await?;
    if ctx.json {
        ctx.json_value(&json_of(&opened.screen))?;
    } else {
        draw(ctx, opened.screen.blocks.clone())?;
    }
    if (200..300).contains(&opened.status) {
        Ok(())
    } else {
        Err(CliError::NotDone(ctx.texts.fill(
            "cli.command.not_done",
            &[("status", &opened.status.to_string())],
        )))
    }
}

/// Runs `paapeos command <json> [--field NAME=VALUE]...`: what a front end
/// does when a person presses a screen's button or submits its form.
pub(crate) async fn run_screen_command(
    client: &Client,
    command: &str,
    fields: &[String],
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let command: Command = serde_json::from_str(command).map_err(|error| {
        CliError::Usage(format!("the command is not a screen's command: {error}"))
    })?;
    let mut values = BTreeMap::new();
    for field in fields {
        let (name, value) = field
            .split_once('=')
            .ok_or_else(|| CliError::Usage(format!("--field takes NAME=VALUE, not \"{field}\"")))?;
        values.insert(name.to_string(), value.to_string());
    }
    let ran = client.run_command(&command, &values).await?;
    if ctx.json {
        ctx.json_value(&json_of(&ran.answer))?;
    } else {
        match &ran.answer {
            CommandAnswer::Done { target, message } => {
                if let Some(message) = message {
                    ctx.lines(&[Line::of(message.clone(), Role::Good)])?;
                }
                let place = serde_json::to_string(target).unwrap_or_default();
                ctx.lines(&[Line::of(
                    ctx.texts.fill("cli.command.done", &[("target", &place)]),
                    Role::Good,
                )])?;
            }
            CommandAnswer::Screen { screen } => draw(ctx, screen.blocks.clone())?,
            _ => ctx.lines(&[Line::of(ctx.t("cli.command.unknown"), Role::Muted)])?,
        }
    }
    if ran.succeeded() {
        Ok(())
    } else {
        Err(CliError::NotDone(ctx.texts.fill(
            "cli.command.not_done",
            &[("status", &ran.status.to_string())],
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recipient_is_an_address_when_it_holds_an_at() {
        assert_eq!(recipient("ana"), Recipient::User("ana".into()));
        assert_eq!(
            recipient("ops@example.com"),
            Recipient::Address("ops@example.com".into())
        );
    }

    #[test]
    fn an_outcome_fits_one_clean_line() {
        let line = outcome(Some(&Outcome::failed(
            paapeos_core::comms::Reason::Auth,
            "535 no",
        )));
        assert_eq!(line, "failed (auth): 535 no");
        assert_eq!(outcome(None), "");
    }
}
