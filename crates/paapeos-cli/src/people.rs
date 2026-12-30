//! What `paapeos people` does (ADR 44): the people of the house, read
//! from the Settings → People screen, and changed through the action
//! catalog on an explicit `--version`, or on the version read just before
//! the action. Every rule is the server's.

use crate::actions::{call, RunOptions};
use crate::args::PeopleCommand;
use crate::commands::Ctx;
use crate::render;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::presentation::ui::Target;
use paapeos_core::settings::SettingsPart;
use serde_json::{json, Map, Value};

/// Runs `paapeos people`.
///
/// # Errors
///
/// Any [`CliError`].
pub(crate) async fn run(
    client: &Client,
    command: Option<&PeopleCommand>,
    expected_version: Option<u64>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let command = command.unwrap_or(&PeopleCommand::List);
    let plain = RunOptions {
        files: &[],
        dry_run: false,
        key: None,
        yes: false,
        wait: false,
    };
    // Changes of settings carry the version; acts on devices do not.
    let (id, arguments, options, versioned) = match command {
        PeopleCommand::List => return open(client, None, ctx).await,
        PeopleCommand::Show { name } => return open(client, Some(name), ctx).await,
        PeopleCommand::Programs { command } => {
            let command = command.clone().unwrap_or(crate::args::AgentsCommand::List);
            return crate::commands::agents(client, &command, ctx).await;
        }
        PeopleCommand::Add {
            name,
            role,
            display,
            accounts,
            test,
        } => {
            let mut fields = object(json!({ "name": name, "role": role.slug() }));
            if let Some(display) = display {
                fields.insert("display".into(), json!(display));
            }
            if !accounts.is_empty() {
                fields.insert("accounts".into(), json!(accounts));
            }
            (
                "people_add",
                fields,
                RunOptions {
                    dry_run: *test,
                    ..plain
                },
                true,
            )
        }
        PeopleCommand::Rename { name, display } => (
            "people_set",
            object(json!({ "name": name, "display": display })),
            plain,
            true,
        ),
        PeopleCommand::Role { name, role } => (
            "people_set",
            object(json!({ "name": name, "role": role.slug() })),
            plain,
            true,
        ),
        PeopleCommand::Sees { name, sections } => (
            "people_set",
            object(json!({ "name": name, "sees": sections })),
            plain,
            true,
        ),
        PeopleCommand::Accounts {
            name,
            unlink: Some(address),
            yes,
            ..
        } => (
            "people_account_unlink",
            object(json!({ "name": name, "account": address })),
            RunOptions { yes: *yes, ..plain },
            false,
        ),
        PeopleCommand::Accounts {
            name, addresses, ..
        } => (
            "people_set",
            object(json!({ "name": name, "accounts": addresses })),
            plain,
            true,
        ),
        PeopleCommand::Remove { name, yes } => (
            "people_remove",
            object(json!({ "name": name })),
            RunOptions { yes: *yes, ..plain },
            true,
        ),
        PeopleCommand::FromFile { name, key, test } => {
            let mut fields = object(json!({ "name": name }));
            if let Some(key) = key {
                fields.insert("key".into(), json!(key));
            }
            (
                "people_from_file",
                fields,
                RunOptions {
                    dry_run: *test,
                    ..plain
                },
                true,
            )
        }
        PeopleCommand::Link {
            name,
            service,
            how,
            unlink,
        } => {
            if how != "owner" && how != "reader" {
                return Err(CliError::Usage("--as takes owner or reader".into()));
            }
            (
                "people_link",
                object(json!({ "name": name, "service": service, "as": how, "linked": !unlink })),
                plain,
                true,
            )
        }
        PeopleCommand::Access {
            name,
            household,
            service,
            app,
            link,
            may,
            only,
            agents,
            test,
        } => {
            let thing = [("service", service), ("app", app), ("link", link)]
                .into_iter()
                .find_map(|(kind, id)| Some((kind, id.as_ref()?)));
            let Some((kind, id)) = thing else {
                let item = format!("access:{}", name.as_deref().unwrap_or_default());
                return open(client, Some(&item), ctx).await;
            };
            if may.is_none() && agents.is_none() {
                return Err(CliError::Usage("give --may or --agents".into()));
            }
            let mut fields = object(json!({ "kind": kind, "id": id }));
            if let Some(may) = may {
                fields.insert("may".into(), json!(may));
                match name {
                    Some(name) => fields.insert("person".into(), json!(name)),
                    None => fields.insert("household".into(), json!(household)),
                };
            }
            if !only.is_empty() {
                fields.insert("only".into(), json!(only));
            }
            if let Some(agents) = agents {
                fields.insert("agents".into(), json!(agents));
            }
            (
                "access_set",
                fields,
                RunOptions {
                    dry_run: *test,
                    ..plain
                },
                true,
            )
        }
        PeopleCommand::Invite {
            name,
            code,
            remember,
            yes,
        } => {
            return match code {
                Some(code) => invite(client, name, code, *remember, *yes, ctx).await,
                None => invite_link(client, name, ctx).await,
            }
        }
        PeopleCommand::SignOut { session, yes } => (
            "people_end_session",
            object(json!({ "id": session })),
            RunOptions { yes: *yes, ..plain },
            false,
        ),
    };
    let mut arguments = arguments;
    if versioned {
        let version = match expected_version {
            Some(version) => version,
            None => current_version(client).await?,
        };
        arguments.insert("version".into(), json!(version));
    }
    let json = Value::Object(arguments).to_string();
    call(client, id, &[], Some(&json), &options, ctx).await
}

/// Prints a single-use link and its QR code that signs their device in as
/// `name` (ADR 44).
async fn invite_link(client: &Client, name: &str, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let invitation = client.invite_person(name).await?;
    crate::commands::show_invitation(&invitation, "cli.people.invite_link", name, ctx)
}

/// Lets the device that shows `code` in for `name`, with the caller's own
/// token as proof (ADR 44), after showing what asks unless `yes`.
async fn invite(
    client: &Client,
    name: &str,
    code: &str,
    remember: bool,
    yes: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    use std::io::IsTerminal;
    if !yes {
        if !std::io::stdin().is_terminal() {
            return Err(CliError::Usage(ctx.t("cli.devices.needs_tty")));
        }
        let asking = client.lookup_device(code).await?;
        eprintln!("{}", crate::commands::describe_asking(&asking, ctx));
        let question = ctx
            .texts
            .fill("cli.people.confirm_invite", &[("name", name)]);
        if !crate::commands::confirm(&question)? {
            return Err(CliError::Cancelled(ctx.t("cli.cancelled")));
        }
    }
    let reply = client.admit_device(code, name, remember).await?;
    if ctx.json {
        return ctx.json_value(&reply);
    }
    let text = ctx.texts.fill("cli.people.invited", &[("name", name)]);
    ctx.lines(&[render::Line::of(text, render::Role::Good)])
}

/// The People screen, or one person's.
async fn open(client: &Client, name: Option<&String>, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let opened = client
        .open(&Target::Settings {
            part: SettingsPart::People,
            item: name.cloned(),
        })
        .await?;
    if ctx.json {
        return ctx.json_value(&crate::apps::json_of(&opened.screen));
    }
    ctx.lines(&render::screen(&opened.screen))
}

fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(fields) => fields,
        _ => Map::new(),
    }
}

async fn current_version(client: &Client) -> Result<u64, CliError> {
    let settings = client.get_json("api/v1/settings").await?;
    Ok(settings["version"].as_u64().unwrap_or_default())
}
