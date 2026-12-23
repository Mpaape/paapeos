//! `paapeos security`: who may reach each service (ADR 33). One service in
//! detail, declaring its reach, and applying it: the exact change is shown
//! and asked about before anything is written.

use crate::apps::{ask, draw, json_of};
use crate::args::SecurityCommand;
use crate::commands::Ctx;
use crate::render::{Line, Role};
use crate::text::clean;
use crate::CliError;
use paapeos_client::{Called, Client};
use paapeos_core::api::actions::{CallRequest, OperationState};
use paapeos_core::exposure::enforce::{ApplyAnswer, ApplyOutcome, Refusal};
use paapeos_core::exposure::reach::Reach;
use paapeos_core::presentation::ui::Target;
use serde_json::{json, Map, Value};

fn arguments(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn reach(ctx: &Ctx<'_>, text: &str) -> Result<Reach, CliError> {
    Reach::from_slug(text).ok_or_else(|| CliError::Usage(ctx.t("cli.security.bad_reach")))
}

/// Why the proxy in front cannot be changed, in the person's language; the
/// other refusals are shown by their name.
fn refused(ctx: &Ctx<'_>, refusal: &Refusal) -> Option<String> {
    match refusal {
        Refusal::SeveralSources { sources } => Some(ctx.texts.fill(
            "cli.security.several_sources",
            &[("sources", &sources.join(", "))],
        )),
        Refusal::ProxyNotSupported { route } => Some(
            ctx.texts
                .fill("cli.security.proxy_not_supported", &[("route", route)]),
        ),
        _ => None,
    }
}

/// Runs `paapeos security ...`.
pub(crate) async fn run(
    client: &Client,
    command: &SecurityCommand,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    match command {
        SecurityCommand::Show { id } => {
            if ctx.json {
                return ctx.json_value(&json_of(&client.security_service(id).await?));
            }
            let opened = client
                .open(&Target::SecurityService {
                    service: id.clone(),
                })
                .await?;
            draw(ctx, opened.screen.blocks)
        }
        SecurityCommand::Declare {
            id,
            reach: to,
            reason,
            days,
            yes,
        } => {
            let to = reach(ctx, to)?;
            if to != Reach::House {
                ask(
                    ctx,
                    *yes,
                    ctx.texts.fill(
                        "cli.security.ask_open",
                        &[("service", id), ("reach", to.slug())],
                    ),
                )?;
            }
            let mut args =
                json!({ "service": id, "reach": to.slug(), "reason": reason, "confirm": true });
            if let Some(days) = days {
                args["days"] = json!(days);
            }
            finish(client, "exposure_declare", arguments(args), ctx).await
        }
        SecurityCommand::Apply { id, reach: to, yes } => {
            let mut args = json!({ "service": id });
            if let Some(to) = to {
                args["reach"] = json!(reach(ctx, to)?.slug());
            }
            // First the exact change, written nowhere.
            let shown = client
                .call_action(
                    "exposure_apply",
                    &CallRequest {
                        arguments: arguments(args.clone()),
                        dry_run: true,
                    },
                    None,
                )
                .await?;
            let Called::DryRun(dry) = shown else {
                return Err(CliError::NotDone(ctx.t("cli.security.no_plan")));
            };
            let answer: Option<ApplyAnswer> = dry
                .plan
                .clone()
                .and_then(|plan| serde_json::from_value(plan).ok());
            if !ctx.json {
                let why = match answer.as_ref().map(|a| &a.outcome) {
                    Some(ApplyOutcome::Refused { refusal }) => refused(ctx, refusal),
                    _ => None,
                };
                let why = why.unwrap_or_else(|| dry.reason.clone());
                let mut lines = vec![Line::of(clean(&why), Role::Strong)];
                for change in answer.iter().flat_map(|a| &a.plan.changes) {
                    lines.push(Line::blank());
                    lines.push(Line::of(clean(&change.object), Role::Heading));
                    // One line of JSON, or a file of many.
                    let before = change.before.as_deref().unwrap_or("(none)").lines();
                    lines.extend(before.map(|l| Line::of(format!("- {}", clean(l)), Role::Bad)));
                    let after = change.after.as_deref().unwrap_or("(removed)").lines();
                    lines.extend(after.map(|l| Line::of(format!("+ {}", clean(l)), Role::Good)));
                }
                let cut_off: Vec<&String> = answer.iter().flat_map(|a| &a.plan.cut_off).collect();
                if !cut_off.is_empty() {
                    lines.push(Line::blank());
                    lines.push(Line::of(ctx.t("cli.security.cut_off"), Role::Warn));
                    for who in cut_off {
                        lines.push(Line::of(format!("  {}", clean(who)), Role::Plain));
                    }
                }
                if answer.as_ref().is_some_and(|a| a.plan.until_reload) {
                    lines.push(Line::blank());
                    lines.push(Line::of(ctx.t("cli.security.until_reload"), Role::Warn));
                }
                ctx.lines(&lines)?;
            }
            if !dry.would_run {
                return if ctx.json {
                    ctx.json_value(&json_of(&dry))
                } else {
                    Ok(())
                };
            }
            ask(
                ctx,
                *yes,
                ctx.texts.fill("cli.security.ask_apply", &[("service", id)]),
            )?;
            args["confirm"] = json!(true);
            finish(client, "exposure_apply", arguments(args), ctx).await
        }
    }
}

async fn finish(
    client: &Client,
    action: &str,
    arguments: Map<String, Value>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let called = client
        .call_action(
            action,
            &CallRequest {
                arguments,
                dry_run: false,
            },
            None,
        )
        .await?;
    let Called::Ran(answer) = called else {
        return Err(CliError::NotDone(ctx.t("cli.security.no_plan")));
    };
    if ctx.json {
        return ctx.json_value(&json_of(&answer.operation));
    }
    let operation = &answer.operation;
    match operation.state {
        OperationState::Succeeded => ctx.lines(&[Line::of(ctx.t("cli.security.done"), Role::Good)]),
        _ => Err(CliError::NotDone(clean(
            operation
                .detail
                .as_deref()
                .unwrap_or(&ctx.t("cli.security.not_done")),
        ))),
    }
}
