//! `paapeos updates`: what is old or vulnerable in the lab, when it is
//! fixed, and the actions of the catalog (ADR 34).

use crate::args::{UpdatesCommand as Cli, UpdatesIndexCommand};
use crate::commands::Ctx;
use crate::render::{self, Line, Role};
use crate::text::clean;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::Target;
use serde_json::{json, Map, Value};
use std::io::{IsTerminal, Write};

fn arguments(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// Asks before a change, unless `yes` or not at a terminal (then refuses).
fn confirm(question: &str, yes: bool) -> Result<bool, CliError> {
    if yes {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        eprintln!("{question} (pass --yes to do it without asking)");
        return Ok(false);
    }
    eprint!("{question} [y/N] ");
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(matches!(
        line.trim(),
        "y" | "Y" | "yes" | "s" | "sim" | "sí" | "si"
    ))
}

async fn act(client: &Client, ctx: &mut Ctx<'_>, id: &str, args: Value) -> Result<(), CliError> {
    let item = args
        .get("item")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let answer = client.updates_action(id, arguments(args)).await?;
    if ctx.json {
        return ctx.json_value(&serde_json::to_value(&answer).unwrap_or_default());
    }
    let result = answer.operation.result.clone().unwrap_or(Value::Null);
    let text = |value: &Value| clean(value.as_str().unwrap_or(""));
    let line = match result.get("id").and_then(Value::as_str) {
        _ if id == "updates_index_add" => {
            let signed = result["trust"]["type"] == "signed";
            let trust = if signed {
                String::new()
            } else {
                ctx.t("updates.indexes.unsigned_note")
            };
            ctx.t("cli.updates.index_added")
                .replace("{count}", &result["entries"].to_string())
                .replace("{trust}", &trust)
                .replace("{index}", &text(&result["index"]))
                .replace("{name}", &text(&result["name"]))
        }
        _ if id == "updates_index_remove" => ctx
            .t("cli.updates.index_removed")
            .replace("{index}", &text(&result["index"])),
        // As `paapeos app install` says it: the secret is shown only now.
        _ if id == "updates_install" => ctx
            .t("cli.app.installed")
            .replace("{secret}", &text(&result["secret"]))
            .replace("{id}", &text(&result["app"]["manifest"]["app"]["id"])),
        Some(run) => ctx
            .t("cli.updates.started")
            .replace("{id}", run)
            .replace("{item}", &clean(&item))
            .replace(
                "{version}",
                &clean(result.get("version").and_then(Value::as_str).unwrap_or("")),
            ),
        None => ctx.t("cli.updates.done"),
    };
    ctx.lines(&[Line::of(line, Role::Good)])
}

/// Runs `paapeos updates ...`.
pub(crate) async fn run(
    client: &Client,
    command: Option<&Cli>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    match command {
        None | Some(Cli::List) => {
            if ctx.json {
                let overview = client.updates().await?;
                return ctx.json_value(&serde_json::to_value(overview).unwrap_or_default());
            }
            let screen = client.updates_screen().await?;
            ctx.lines(&render::screen(&screen))
        }
        Some(Cli::Show { item }) => {
            let screen = client
                .open(&Target::UpdatesItem { item: item.clone() })
                .await?;
            if ctx.json {
                return ctx.json_value(&serde_json::to_value(&screen.screen).unwrap_or_default());
            }
            ctx.lines(&render::screen(&screen.screen))
        }
        Some(Cli::Runs { item }) => {
            let runs = client.updates_runs(item.as_deref(), 50).await?;
            if ctx.json {
                return ctx.json_value(&serde_json::to_value(&runs).unwrap_or_default());
            }
            if runs.is_empty() {
                return ctx.lines(&[Line::of(ctx.t("cli.updates.no_runs"), Role::Muted)]);
            }
            let lines: Vec<Line> = runs
                .iter()
                .map(|run| {
                    Line::of(
                        format!(
                            "{}  {}  {}  {} → {}  {}",
                            run.id,
                            &format::timestamp(&paapeos_core::model::time::rfc3339(run.started,)),
                            run.state.as_str(),
                            run.item,
                            clean(&run.version),
                            clean(run.detail.as_deref().unwrap_or(""))
                        ),
                        Role::Plain,
                    )
                })
                .collect();
            ctx.lines(&lines)
        }
        Some(Cli::Programs) => {
            let offers = client.offers().await?;
            if ctx.json {
                return ctx.json_value(&serde_json::to_value(&offers).unwrap_or_default());
            }
            if offers.programs.is_empty() {
                return ctx.lines(&[Line::of(ctx.t("cli.updates.no_programs"), Role::Muted)]);
            }
            let mut lines = Vec::new();
            for offer in &offers.programs {
                lines.push(Line::of(
                    format!(
                        "{}  {}  {}  ({})",
                        offer.key,
                        offer.version,
                        clean(&offer.name),
                        offer.index
                    ),
                    Role::Plain,
                ));
                for file in &offer.files {
                    lines.push(Line::of(
                        format!("  {}  {}  {}", file.platform, file.size, clean(&file.url)),
                        Role::Muted,
                    ));
                }
            }
            ctx.lines(&lines)
        }
        Some(Cli::Keep { index, key }) => {
            act(
                client,
                ctx,
                "updates_keep",
                json!({"index": index, "key": key}),
            )
            .await
        }
        Some(Cli::Forget { key, yes }) => {
            if confirm(&format!("Stop keeping {key}, and remove its files?"), *yes)? {
                act(client, ctx, "updates_forget", json!({"key": key})).await
            } else {
                Ok(())
            }
        }
        Some(Cli::Scan) => act(client, ctx, "updates_scan", json!({})).await,
        Some(Cli::Apply { item, yes }) => {
            if confirm(&format!("Update {item} now?"), *yes)? {
                act(client, ctx, "updates_apply", json!({"item": item})).await
            } else {
                Ok(())
            }
        }
        Some(Cli::Restore { item, yes }) => {
            if confirm(&format!("Return {item} to its previous version?"), *yes)? {
                act(client, ctx, "updates_restore", json!({"item": item})).await
            } else {
                Ok(())
            }
        }
        Some(Cli::Postpone { item, days }) => {
            act(
                client,
                ctx,
                "updates_postpone",
                json!({"item": item, "days": days}),
            )
            .await
        }
        Some(Cli::Skip { item }) => act(client, ctx, "updates_skip", json!({"item": item})).await,
        Some(Cli::Pin { item }) => {
            act(
                client,
                ctx,
                "updates_pin",
                json!({"item": item, "pinned": true}),
            )
            .await
        }
        Some(Cli::Unpin { item }) => {
            act(
                client,
                ctx,
                "updates_pin",
                json!({"item": item, "pinned": false}),
            )
            .await
        }
        Some(Cli::Auto { item, mode }) => {
            act(
                client,
                ctx,
                "updates_auto",
                json!({"item": item, "auto": mode}),
            )
            .await
        }
        Some(Cli::Schedule {
            week,
            weekday,
            start,
            hours,
            night_start,
            night_end,
        }) => {
            let mut args = Map::new();
            let mut put = |key: &str, value: Option<Value>| {
                if let Some(value) = value {
                    args.insert(key.to_string(), value);
                }
            };
            put("week", week.map(Value::from));
            put("weekday", weekday.clone().map(Value::from));
            put("start", start.clone().map(Value::from));
            put("hours", hours.map(Value::from));
            put("night_start", night_start.clone().map(Value::from));
            put("night_end", night_end.clone().map(Value::from));
            act(client, ctx, "updates_schedule", Value::Object(args)).await
        }
        Some(Cli::Resume) => act(client, ctx, "updates_resume", json!({})).await,
        Some(Cli::Index {
            command: UpdatesIndexCommand::Add { address },
        }) => {
            act(
                client,
                ctx,
                "updates_index_add",
                json!({"address": address}),
            )
            .await
        }
        Some(Cli::Index {
            command: UpdatesIndexCommand::Remove { id, yes },
        }) => {
            if confirm(
                &format!(
                    "Remove the index {id}? What came from it stays, and is offered nothing newer."
                ),
                *yes,
            )? {
                act(client, ctx, "updates_index_remove", json!({"index": id})).await
            } else {
                Ok(())
            }
        }
        Some(Cli::Install {
            index,
            key,
            endpoint,
            service,
            yes,
        }) => {
            let question = format!(
                "Install {key} from the index {index}? An index that is not signed is trusted only for its address and the sums it gives."
            );
            if !confirm(&question, *yes)? {
                return Ok(());
            }
            let mut args = arguments(json!({"index": index, "key": key}));
            for (name, value) in [("endpoint", endpoint), ("service", service)] {
                if let Some(value) = value {
                    args.insert(name.to_string(), json!(value));
                }
            }
            act(client, ctx, "updates_install", Value::Object(args)).await
        }
    }
}
