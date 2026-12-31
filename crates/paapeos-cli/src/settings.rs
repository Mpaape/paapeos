//! What `paapeos settings` does (ADR 30): reads the settings, and changes
//! them through the action catalog on an explicit `--version`, or on the
//! current version read just before the action. Every rule is the server's.

use crate::actions::{call, RunOptions};
use crate::args::SettingsCommand;
use crate::commands::Ctx;
use crate::render;
use crate::text::clean;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::presentation::ui::{Block, Command, Screen, Target};
use paapeos_core::settings::SettingsPart;
use serde_json::{json, Map, Value};
use std::io::IsTerminal;

/// Runs `paapeos settings`.
///
/// # Errors
///
/// Any [`CliError`].
pub(crate) async fn run(
    client: &Client,
    command: Option<&SettingsCommand>,
    expected_version: Option<u64>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let command = command.unwrap_or(&SettingsCommand::Show);
    let plain = RunOptions {
        files: &[],
        dry_run: false,
        key: None,
        yes: false,
        wait: false,
    };
    let (id, arguments, options) = match command {
        SettingsCommand::Show => return show(client, ctx).await,
        SettingsCommand::History => return history(client, ctx).await,
        SettingsCommand::Open { part, item } => {
            let Some(part) = SettingsPart::from_slug(part) else {
                return Err(CliError::Usage(format!(
                    "{part}: one of {}",
                    SettingsPart::ALL.map(SettingsPart::slug).join(", ")
                )));
            };
            let opened = client
                .open(&Target::Settings {
                    part,
                    item: item.clone(),
                })
                .await?;
            if ctx.json {
                return ctx.json_value(&crate::apps::json_of(&opened.screen));
            }
            return ctx.lines(&render::screen(&opened.screen));
        }
        SettingsCommand::Service {
            id,
            adapter,
            name,
            service_url,
            service_token_file,
            runs_on,
            category,
            place,
            health_path,
            options,
            private_to,
            test,
        } => {
            let mut fields = Map::new();
            fields.insert("id".into(), json!(id));
            for (key, value) in [
                ("adapter", adapter),
                ("name", name),
                ("url", service_url),
                ("token_file", service_token_file),
                ("runs_on", runs_on),
                ("category", category),
                ("place", place),
                ("health_path", health_path),
                ("private_to", private_to),
            ] {
                if let Some(value) = value {
                    fields.insert(key.into(), json!(value));
                }
            }
            if !options.is_empty() {
                let mut table = Map::new();
                for pair in options {
                    let Some((key, text)) = pair.split_once('=') else {
                        return Err(CliError::Usage(format!("{pair}: write KEY=VALUE")));
                    };
                    let value = serde_json::from_str(text).unwrap_or_else(|_| json!(text));
                    table.insert(key.to_string(), value);
                }
                fields.insert("options".into(), Value::Object(table));
            }
            (
                "settings_service_set",
                fields,
                RunOptions {
                    dry_run: *test,
                    ..plain
                },
            )
        }
        SettingsCommand::Disable { id } | SettingsCommand::Enable { id } => {
            let disabled = matches!(command, SettingsCommand::Disable { .. });
            (
                "settings_service_disable",
                object(json!({ "id": id, "disabled": disabled })),
                plain,
            )
        }
        SettingsCommand::Remove { id, yes } => (
            "settings_service_remove",
            object(json!({ "id": id })),
            RunOptions { yes: *yes, ..plain },
        ),
        SettingsCommand::Network {
            resolvers,
            names,
            measure,
        } => {
            if resolvers.is_empty() && names.is_empty() && measure.is_none() {
                return Err(CliError::Usage(
                    "give --resolver \"NAME ADDRESS\", --name NAME or --measure on|off".into(),
                ));
            }
            let mut fields = Map::new();
            if !resolvers.is_empty() {
                fields.insert("resolvers".into(), json!(resolvers.join("\n")));
            }
            if !names.is_empty() {
                fields.insert("names".into(), json!(names));
            }
            if let Some(measure) = measure {
                let on = match measure.as_str() {
                    "on" | "true" => true,
                    "off" | "false" => false,
                    _ => return Err(CliError::Usage("--measure takes on or off".into())),
                };
                fields.insert("measure".into(), json!(on));
            }
            ("settings_network_set", fields, plain)
        }
        SettingsCommand::Interface {
            default_lang,
            theme,
            shell,
            orders,
            hide,
            show,
        } => {
            let mut fields = Map::new();
            if let Some(lang) = default_lang {
                fields.insert("default_lang".into(), json!(lang));
            }
            if let Some(theme) = theme {
                fields.insert("theme".into(), json!(theme));
            }
            if let Some(shell) = shell {
                let on = match shell.as_str() {
                    "on" | "true" => true,
                    "off" | "false" => false,
                    _ => return Err(CliError::Usage("--shell takes on or off".into())),
                };
                fields.insert("shell".into(), json!(on));
            }
            let mut sections = Map::new();
            for pair in orders {
                let Some((id, order)) = pair.split_once('=') else {
                    return Err(CliError::Usage(format!("{pair}: write ID=ORDER")));
                };
                let order: u32 = order
                    .parse()
                    .map_err(|_| CliError::Usage(format!("{pair}: ORDER is a whole number")))?;
                layout(&mut sections, id, "order", json!(order));
            }
            for id in hide {
                layout(&mut sections, id, "hidden", json!(true));
            }
            for id in show {
                layout(&mut sections, id, "hidden", json!(false));
            }
            if !sections.is_empty() {
                fields.insert("sections".into(), Value::Object(sections));
            }
            if fields.is_empty() {
                return Err(CliError::Usage(
                    "give --default-lang, --theme, --shell, --order, --hide or --show".into(),
                ));
            }
            ("settings_interface_set", fields, plain)
        }
        SettingsCommand::Reset { key } => ("settings_reset", object(json!({ "key": key })), plain),
        SettingsCommand::Restore { to, yes } => {
            if !*yes {
                if !std::io::stdin().is_terminal() {
                    return Err(CliError::Usage(ctx.t("cli.actions.needs_tty")));
                }
                let question = restore_question(client, *to, ctx).await;
                let question = format!("{} [y/N] ", clean(&question));
                if !crate::commands::confirm(&question)? {
                    return Err(CliError::Cancelled(ctx.t("cli.cancelled")));
                }
            }
            (
                "settings_restore",
                object(json!({ "to": to })),
                RunOptions { yes: true, ..plain },
            )
        }
    };
    let mut arguments = arguments;
    let version = match expected_version {
        Some(version) => version,
        None => current_version(client).await?,
    };
    arguments.insert("version".into(), json!(version));
    let json = Value::Object(arguments).to_string();
    call(client, id, &[], Some(&json), &options, ctx).await
}

fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(fields) => fields,
        _ => Map::new(),
    }
}

fn layout(sections: &mut Map<String, Value>, id: &str, field: &str, value: Value) {
    if let Some(fields) = sections
        .entry(id.to_string())
        .or_insert_with(|| json!({}))
        .as_object_mut()
    {
        fields.insert(field.to_string(), value);
    }
}

async fn current_version(client: &Client) -> Result<u64, CliError> {
    let settings = client.get_json("api/v1/settings").await?;
    Ok(settings["version"].as_u64().unwrap_or_default())
}

/// `paapeos settings show`.
async fn show(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let settings = client.get_json("api/v1/settings").await?;
    if ctx.json {
        return ctx.json_value(&settings);
    }
    let text = |value: &Value| value.as_str().map_or_else(|| "–".to_string(), clean);
    ctx.write(&format!(
        "version {}{}",
        settings["version"],
        match settings["ignored"].as_str() {
            Some(why) => format!(" · not applied: {}", clean(why)),
            None => String::new(),
        }
    ))?;
    for value in settings["values"].as_array().into_iter().flatten() {
        let origin = value["origin"].as_str().unwrap_or("default");
        let mut line = format!(
            "{}  {}  [{origin}]",
            text(&value["key"]),
            text(&value["value"])
        );
        if origin == "here" && !value["file"].is_null() {
            line = format!("{line}  file: {}", text(&value["file"]));
        }
        ctx.write(&line)?;
    }
    Ok(())
}

/// The confirmation question for going back to `to`, with what it undoes.
async fn restore_question(client: &Client, to: u64, ctx: &Ctx<'_>) -> String {
    let opened = client
        .open(&Target::Settings {
            part: SettingsPart::History,
            item: None,
        })
        .await
        .ok();
    if let Some(question) = opened.and_then(|opened| restore_question_of(&opened.screen, to)) {
        return question;
    }
    ctx.texts
        .fill("settings.ask_restore", &[("name", &to.to_string())])
}

fn restore_question_of(screen: &Screen, to: u64) -> Option<String> {
    screen.blocks.iter().find_map(|block| {
        let Block::Cards { cards, .. } = block else {
            return None;
        };
        cards.iter().find_map(|card| {
            let Some(command) = &card.command else {
                return None;
            };
            match &command.command {
                Command::Call {
                    action,
                    arguments,
                    confirm: Some(question),
                    ..
                } if action.as_str() == "settings_restore"
                    && arguments.get("to").and_then(Value::as_u64) == Some(to) =>
                {
                    Some(question.clone())
                }
                _ => None,
            }
        })
    })
}

/// `paapeos settings history`.
async fn history(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        let history = client.get_json("api/v1/settings/history").await?;
        return ctx.json_value(&history);
    }
    let opened = client
        .open(&Target::Settings {
            part: SettingsPart::History,
            item: None,
        })
        .await?;
    ctx.lines(&render::screen(&opened.screen))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_restore_question_names_what_it_undoes() {
        let command = Command::call("settings_restore", json!({ "to": 1 }))
            .confirmed("Go back to version 1? This undoes: Appearance.");
        let screen = Screen {
            module: paapeos_core::model::Module::Overview,
            title: "History".into(),
            blocks: vec![Block::Cards {
                title: "Today".into(),
                style: paapeos_core::presentation::ui::CardStyle::News,
                cards: vec![paapeos_core::presentation::ui::Card {
                    title: "Appearance".into(),
                    command: Some(paapeos_core::presentation::ui::CardCommand {
                        label: "Go back".into(),
                        command,
                    }),
                    ..Default::default()
                }],
            }],
        };
        assert_eq!(
            restore_question_of(&screen, 1).as_deref(),
            Some("Go back to version 1? This undoes: Appearance.")
        );
        assert_eq!(restore_question_of(&screen, 2), None);
    }
}
