//! What `paapeos app`, `paapeos sections`, `paapeos events` and
//! `paapeos notifications` do. Every rule is the server's: these commands
//! send what was typed and print the answer.

use crate::args::{AppCommand, GrantArgs, NotificationsCommand};
use crate::commands::{confirm, Ctx};
use crate::render::{self, Line, Role};
use crate::text::clean;
use crate::CliError;
use paapeos_client::Client;
use paapeos_core::api::apps::{ActionRequest, InstallRequest, Installed, UpdateRequest};
use paapeos_core::apps::{app_action_id, Grants, InstalledApp, LocalId, Manifest, ParamKind};
use paapeos_core::events::{Event, EventKind, Topic};
use paapeos_core::model::Health;
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Cell, Column, Screen};
use paapeos_core::service::Capability;
use serde_json::{json, Map, Value};
use std::io::IsTerminal;
use std::path::Path;
use std::time::Duration;

/// How often `paapeos events --follow` asks for more.
const FOLLOW_EVERY: Duration = Duration::from_secs(2);

pub(crate) fn table(ctx: &Ctx<'_>, title: &str, headings: &[&str], rows: Vec<Vec<Cell>>) -> Block {
    Block::Table {
        title: ctx.t(title),
        note: None,
        columns: headings
            .iter()
            .map(|key| Column::text(ctx.t(key)))
            .collect(),
        rows,
    }
}

pub(crate) fn draw(ctx: &mut Ctx<'_>, blocks: Vec<Block>) -> Result<(), CliError> {
    let screen = Screen {
        module: paapeos_core::model::Module::Apps,
        title: String::new(),
        blocks,
    };
    ctx.lines(&render::screen_said(&screen, ctx.texts))
}

pub(crate) fn json_of<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or_default()
}

fn read_manifest(path: &Path) -> Result<String, CliError> {
    std::fs::read_to_string(path)
        .map_err(|error| CliError::Usage(format!("cannot read {}: {error}", path.display())))
}

/// The grants typed, checked only for their form: what may be granted is
/// the server's to decide.
fn grants(args: &GrantArgs, manifest: Option<&str>) -> Result<Grants, CliError> {
    if args.all {
        let Some(text) = manifest else {
            return Err(CliError::Usage(
                "--grant-all of an update needs --manifest: name each grant of an app served over HTTP"
                    .into(),
            ));
        };
        let manifest =
            Manifest::from_toml(text).map_err(|error| CliError::Usage(error.to_string()))?;
        return Ok(Grants::all(&manifest));
    }
    let reads = args
        .reads
        .iter()
        .map(|text| {
            serde_json::from_value::<Capability>(json!(text))
                .ok()
                .filter(|capability| *capability != Capability::Unknown)
                .ok_or_else(|| CliError::Usage(format!("{text:?} is not a capability")))
        })
        .collect::<Result<_, _>>()?;
    let actions = args
        .actions
        .iter()
        .map(|text| {
            LocalId::new(text).map_err(|_| CliError::Usage(format!("{text:?} is not an action id")))
        })
        .collect::<Result<_, _>>()?;
    Ok(Grants {
        reads,
        actions,
        notify: args.notify,
    })
}

fn named(args: &GrantArgs) -> bool {
    args.all || args.notify || !args.reads.is_empty() || !args.actions.is_empty()
}

/// The command line that grants `app` every action it declares, keeping the
/// rest of its grants.
fn grant_line(app: &InstalledApp) -> String {
    let mut line = format!("paapeos app update {}", app.id());
    for read in &app.grants.reads {
        line.push_str(&format!(" --grant-read {}", read.slug()));
    }
    for action in &app.manifest.actions {
        line.push_str(&format!(" --grant-action {}", action.id));
    }
    if app.grants.notify {
        line.push_str(" --grant-notify");
    }
    line
}

fn health_cell(ctx: &Ctx<'_>, health: Option<Health>) -> Cell {
    match health {
        Some(health) => Cell::Status {
            health,
            label: ctx.t(paapeos_core::presentation::i18n::TextKey::text_key(&health)),
        },
        None => Cell::Empty,
    }
}

fn app_rows(ctx: &Ctx<'_>, apps: &[InstalledApp]) -> Vec<Vec<Cell>> {
    apps.iter()
        .map(|app| {
            let info = &app.manifest.app;
            vec![
                Cell::code(info.id.as_str()),
                Cell::text(info.names.pick(&info.name, ctx.texts.lang().code())),
                Cell::text(info.version.to_string()),
                Cell::text(app.manifest.entry.kind()),
                Cell::text(info.section.as_str()),
                Cell::text(ctx.t(if app.enabled() {
                    "cli.app.enabled"
                } else {
                    "cli.app.disabled"
                })),
                health_cell(ctx, app.health),
            ]
        })
        .collect()
}

const APP_HEADINGS: [&str; 7] = [
    "cli.app.id",
    "cli.app.name",
    "cli.app.version",
    "cli.app.entry",
    "cli.app.section",
    "cli.app.state",
    "cli.app.health",
];

pub(crate) fn done(ctx: &mut Ctx<'_>, value: &Value, line: String) -> Result<(), CliError> {
    if ctx.json {
        ctx.json_value(value)
    } else {
        ctx.lines(&[Line::of(line, Role::Good)])
    }
}

pub(crate) fn ask(ctx: &Ctx<'_>, yes: bool, question: String) -> Result<(), CliError> {
    if yes {
        return Ok(());
    }
    if !std::io::stdin().is_terminal() {
        return Err(CliError::Usage(ctx.t("cli.confirm.needs_tty")));
    }
    if confirm(&question)? {
        Ok(())
    } else {
        Err(CliError::Cancelled(ctx.t("cli.cancelled")))
    }
}

fn said_installed(ctx: &mut Ctx<'_>, installed: &Installed) -> Result<(), CliError> {
    let line = ctx.texts.fill(
        "cli.app.installed",
        &[
            ("id", installed.app.id().as_str()),
            ("secret", &installed.secret),
        ],
    );
    done(ctx, &json_of(installed), line)
}

/// What `manifest` asks for, a line each, with an action's label.
fn asked_for(ctx: &Ctx<'_>, manifest: &Manifest) -> Vec<Line> {
    let lang = ctx.texts.lang().code();
    let mut lines = Vec::new();
    for capability in &manifest.permissions.reads {
        let read = format!("  {}: {}", ctx.t("cli.app.reads"), capability.slug());
        lines.push(Line::of(read, Role::Plain));
    }
    for action in &manifest.actions {
        let label = clean(action.labels.pick(&action.label, lang));
        let mut line = format!("  {}: {} · {label}", ctx.t("cli.app.actions"), action.id);
        if action.for_members() {
            line.push_str(&format!(" · {}", ctx.t("cli.app.for_members")));
        }
        if let Some(file) = action.params.iter().find(|param| param.kind.is_file()) {
            let most = file.max_megabytes().to_string();
            let receives = ctx.texts.fill("apps.receives_file", &[("max", &most)]);
            line.push_str(&format!(" · {receives}"));
        }
        let role = if action.danger {
            Role::Warn
        } else {
            Role::Plain
        };
        lines.push(Line::of(line, role));
    }
    if manifest.permissions.notify {
        lines.push(Line::of(
            format!("  {}", ctx.t("cli.app.notify")),
            Role::Plain,
        ));
    }
    lines
}

/// Installs an app served over HTTP with everything it asks for. The server
/// reads the manifest, and granting later does not read it again: so the
/// app is installed disabled and granted nothing, what the kept manifest
/// asks for is shown, and only that is granted. A no, or a failure on the
/// way, removes it.
async fn grant_what_is_shown(
    client: &Client,
    endpoint: &str,
    service: Option<&String>,
    disabled: bool,
    yes: bool,
    ctx: &mut Ctx<'_>,
) -> Result<Installed, CliError> {
    // Before anything is installed; and what is asked about is not shown
    // where a program reads.
    if !yes && (ctx.json || !std::io::stdin().is_terminal()) {
        return Err(CliError::Usage(ctx.t("cli.app.grant_needs_yes")));
    }
    let mut installed = client
        .install_app(&InstallRequest {
            endpoint: Some(endpoint.to_string()),
            // The server says that it is only for a native app.
            service: service.cloned(),
            disabled: true,
            ..InstallRequest::default()
        })
        .await?;
    let id = installed.app.id().to_string();
    match granted(client, &installed.app, disabled, yes, ctx).await {
        Ok(app) => {
            installed.app = app;
            Ok(installed)
        }
        Err(error) => {
            if client.remove_app(&id).await.is_err() {
                let left = ctx.texts.fill("cli.app.left_disabled", &[("id", &id)]);
                ctx.lines(&[Line::of(left, Role::Warn)])?;
            }
            Err(error)
        }
    }
}

async fn granted(
    client: &Client,
    app: &InstalledApp,
    disabled: bool,
    yes: bool,
    ctx: &mut Ctx<'_>,
) -> Result<InstalledApp, CliError> {
    let id = app.id().as_str();
    let grants = Grants::all(&app.manifest);
    if !ctx.json {
        let head = if grants == Grants::default() {
            "cli.app.asks_nothing"
        } else {
            "cli.app.asks_for"
        };
        let mut lines = vec![Line::of(ctx.texts.fill(head, &[("id", id)]), Role::Heading)];
        lines.extend(asked_for(ctx, &app.manifest));
        ctx.lines(&lines)?;
    }
    ask(
        ctx,
        yes || grants == Grants::default(),
        ctx.texts.fill("cli.confirm.app_grant", &[("id", id)]),
    )?;
    let request = UpdateRequest {
        manifest: None,
        grants: Some(grants),
    };
    let app = client.update_app(id, &request).await?;
    if disabled {
        Ok(app)
    } else {
        Ok(client.set_app_enabled(id, true).await?)
    }
}

/// Runs `paapeos app ...`.
pub(crate) async fn app(
    client: &Client,
    command: &AppCommand,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    match command {
        // Writing an app needs no server; `run` answers them before a
        // client is made, and this keeps `execute` complete.
        AppCommand::New { .. }
        | AppCommand::Validate { .. }
        | AppCommand::Check { .. }
        | AppCommand::Index { .. } => crate::app_dev::run(command, ctx.json, ctx.out).await,
        AppCommand::List => {
            let list = client.installed_apps().await?;
            if ctx.json {
                return ctx.json_value(&json_of(&list));
            }
            if !list.enabled && list.apps.is_empty() {
                return ctx.lines(&[Line::of(ctx.t("cli.app.off"), Role::Muted)]);
            }
            if list.apps.is_empty() {
                return ctx.lines(&[Line::of(ctx.t("cli.app.none"), Role::Muted)]);
            }
            let rows = app_rows(ctx, &list.apps);
            let block = table(ctx, "cli.app.title", &APP_HEADINGS, rows);
            draw(ctx, vec![block])
        }
        AppCommand::Show { id } => {
            let detail = client.installed_app(id).await?;
            if ctx.json {
                return ctx.json_value(&json_of(&detail));
            }
            let mut blocks = vec![table(
                ctx,
                "cli.app.title",
                &APP_HEADINGS,
                app_rows(ctx, std::slice::from_ref(&detail.app)),
            )];
            let grants = &detail.app.grants;
            let reads: Vec<String> = grants.reads.iter().map(|c| c.slug().to_string()).collect();
            let actions: Vec<String> = grants.actions.iter().map(|a| a.to_string()).collect();
            blocks.push(table(
                ctx,
                "cli.app.grants",
                &["cli.app.reads", "cli.app.actions", "cli.app.notify"],
                vec![vec![
                    Cell::Tags { tags: reads },
                    Cell::Tags { tags: actions },
                    Cell::text(if grants.notify { "✓" } else { "–" }),
                ]],
            ));
            let versions = detail
                .manifests
                .iter()
                .map(|revision| {
                    vec![
                        Cell::text(revision.revision.to_string()),
                        Cell::text(revision.version.to_string()),
                        Cell::text(format::timestamp(&paapeos_core::model::time::rfc3339(
                            revision.at,
                        ))),
                    ]
                })
                .collect();
            blocks.push(table(
                ctx,
                "cli.app.versions",
                &["cli.app.revision", "cli.app.version", "cli.app.at"],
                versions,
            ));
            draw(ctx, blocks)?;
            // What may be granted, whether it was or not.
            let asked = asked_for(ctx, &detail.app.manifest);
            let head = if asked.is_empty() {
                "cli.app.asks_nothing"
            } else {
                "cli.app.asks"
            };
            let head = ctx.texts.fill(head, &[("id", id)]);
            let mut lines = vec![Line::of(head, Role::Heading)];
            lines.extend(asked);
            ctx.lines(&lines)
        }
        AppCommand::Install {
            endpoint,
            manifest,
            grants: grant_args,
            service,
            disabled,
            yes,
        } => {
            if let (Some(endpoint), true) = (endpoint, grant_args.all) {
                let service = service.as_ref();
                let installed =
                    grant_what_is_shown(client, endpoint, service, *disabled, *yes, ctx).await?;
                return said_installed(ctx, &installed);
            }
            let manifest = manifest.as_deref().map(read_manifest).transpose()?;
            let request = InstallRequest {
                endpoint: endpoint.clone(),
                grants: grants(grant_args, manifest.as_deref())?,
                manifest,
                service: service.clone(),
                disabled: *disabled,
            };
            let installed = client.install_app(&request).await?;
            said_installed(ctx, &installed)
        }
        AppCommand::Update {
            id,
            manifest,
            grants: grant_args,
            set_grants,
        } => {
            let manifest = manifest.as_deref().map(read_manifest).transpose()?;
            let grants = if named(grant_args) || *set_grants {
                Some(grants(grant_args, manifest.as_deref())?)
            } else {
                None
            };
            let app = client
                .update_app(id, &UpdateRequest { manifest, grants })
                .await?;
            if ctx.json {
                return ctx.json_value(&json_of(&app));
            }
            let line = ctx.texts.fill(
                "cli.app.updated",
                &[
                    ("id", app.id().as_str()),
                    ("version", &app.manifest.app.version.to_string()),
                ],
            );
            let mut lines = vec![Line::of(line, Role::Good)];
            if !app.ungranted.is_empty() {
                let actions = app
                    .ungranted
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                let missing = ctx
                    .texts
                    .fill("cli.app.ungranted", &[("actions", &actions)]);
                lines.push(Line::of(missing, Role::Warn));
                let command = grant_line(&app);
                let grant = ctx
                    .texts
                    .fill("cli.app.grant_them", &[("command", &command)]);
                lines.push(Line::of(grant, Role::Plain));
            }
            ctx.lines(&lines)
        }
        AppCommand::Remove { id, yes } => {
            ask(
                ctx,
                *yes,
                ctx.texts
                    .fill("cli.confirm.app_remove", &[("id", &clean(id))]),
            )?;
            client.remove_app(id).await?;
            let line = ctx.texts.fill("cli.app.removed", &[("id", &clean(id))]);
            done(ctx, &json!({ "removed": id }), line)
        }
        AppCommand::Enable { id } | AppCommand::Disable { id } => {
            let enable = matches!(command, AppCommand::Enable { .. });
            let app = client.set_app_enabled(id, enable).await?;
            let key = if enable {
                "cli.app.now_enabled"
            } else {
                "cli.app.now_disabled"
            };
            let line = ctx.texts.fill(key, &[("id", app.id().as_str())]);
            done(ctx, &json_of(&app), line)
        }
        AppCommand::Requests => requests(client, ctx).await,
        AppCommand::Screen { id, widget } => {
            let widget = match widget {
                Some(widget) => widget.clone(),
                None => {
                    let list = client.installed_apps().await?;
                    let app = list
                        .apps
                        .iter()
                        .find(|app| app.manifest.app.id.as_str() == id.as_str())
                        .ok_or_else(|| {
                            CliError::Usage(format!("no installed app called {id:?}"))
                        })?;
                    app.manifest
                        .app
                        .places
                        .first()
                        .map(|place| place.as_str().to_string())
                        .ok_or_else(|| {
                            CliError::Usage(format!("the app {id:?} has no screens of its own"))
                        })?
                }
            };
            let screen = client.app_screen(id, &widget).await?;
            if ctx.json {
                return ctx.json_value(&json_of(&screen));
            }
            ctx.lines(&render::screen_said(&screen, ctx.texts))
        }
        AppCommand::Run {
            id,
            action,
            params,
            yes,
        } => {
            // The catalog, which whoever may run the action reads, says what
            // each value is.
            let catalog = client.actions().await.ok();
            let called = app_action_id(id, action);
            let declared = catalog
                .iter()
                .flat_map(|catalog| &catalog.actions)
                .find(|spec| spec.id == called);
            let mut values = Map::new();
            for param in params {
                let Some((name, value)) = param.split_once('=') else {
                    return Err(CliError::Usage(format!("{param:?} is not NAME=VALUE")));
                };
                let kind = declared
                    .and_then(|spec| spec.params.iter().find(|param| param.name == name))
                    .map(|param| param.kind);
                let value = typed(kind, name, value).map_err(CliError::Usage)?;
                values.insert(name.to_string(), value);
            }
            ask(
                ctx,
                *yes,
                ctx.texts.fill(
                    "cli.confirm.app_action",
                    &[("id", &clean(id)), ("action", &clean(action))],
                ),
            )?;
            let outcome = client
                .run_app_action(id, action, &ActionRequest { params: values })
                .await?;
            if ctx.json {
                ctx.json_value(&json_of(&outcome))?;
            } else {
                let line = format!(
                    "{} {} · {}",
                    outcome.event.action,
                    outcome.event.outcome.slug(),
                    clean(outcome.message.as_deref().unwrap_or(""))
                );
                let role = if outcome.event.outcome == paapeos_core::model::AuditOutcome::Succeeded
                {
                    Role::Good
                } else {
                    Role::Bad
                };
                ctx.lines(&[Line::of(line, role)])?;
            }
            if outcome.event.outcome == paapeos_core::model::AuditOutcome::Succeeded {
                Ok(())
            } else {
                Err(CliError::NotDone(outcome.event.outcome.slug().to_string()))
            }
        }
        AppCommand::Search { query } => {
            let results = client.search_apps(query).await?;
            if ctx.json {
                return ctx.json_value(&json_of(&results));
            }
            let rows = results
                .hits
                .iter()
                .map(|hit| {
                    vec![
                        Cell::code(hit.app.as_str()),
                        Cell::text(hit.kind.as_str()),
                        Cell::link(hit.title.clone(), hit.url.as_deref()),
                        Cell::optional(hit.subtitle.as_deref()),
                    ]
                })
                .collect();
            let mut blocks = vec![table(
                ctx,
                "cli.app.search",
                &[
                    "cli.app.id",
                    "cli.app.kind",
                    "cli.app.result",
                    "cli.app.detail",
                ],
                rows,
            )];
            for failed in &results.failed {
                blocks.push(Block::Notice {
                    title: failed.app.to_string(),
                    tone: paapeos_core::presentation::ui::Tone::Failed,
                    text: failed.message.clone(),
                    detail: None,
                    code: None,
                });
            }
            draw(ctx, blocks)
        }
    }
}

/// Runs `paapeos requests` and `paapeos app requests`: the installed apps'
/// requests that wait for a person.
pub(crate) async fn requests(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let list = client.app_requests().await?;
    if ctx.json {
        return ctx.json_value(&json_of(&list));
    }
    if list.requests.is_empty() {
        return ctx.lines(&[Line::of(ctx.t("cli.requests.none"), Role::Muted)]);
    }
    let rows = list
        .requests
        .iter()
        .map(|one| {
            let since = format::timestamp(&one.since);
            let open = match one.url.as_deref() {
                Some(url) => {
                    Cell::link(format!("{} · {url}", ctx.t("cli.requests.open")), Some(url))
                }
                None => Cell::Empty,
            };
            vec![
                Cell::text(format!("{} ({})", one.name, one.app)),
                Cell::text(one.text.clone()),
                Cell::code(since),
                open,
            ]
        })
        .collect();
    let block = table(
        ctx,
        "cli.requests.title",
        &[
            "cli.requests.app",
            "cli.requests.ask",
            "cli.requests.since",
            "cli.requests.open",
        ],
        rows,
    );
    draw(ctx, vec![block])
}

/// Runs `paapeos sections [ID]`.
pub(crate) async fn sections(
    client: &Client,
    id: Option<&str>,
    data: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    if let (Some(id), true) = (id, data) {
        let data = client.section_data(id).await?;
        return ctx.json_value(&json_of(&data));
    }
    if let Some(id) = id {
        let screen = match client.section_screen(id).await {
            Ok(opened) => opened.screen,
            // A server older than personal sections (ADR 25).
            Err(paapeos_client::ClientError::NotFound(_)) => client.section_apps(id).await?,
            Err(error) => return Err(error.into()),
        };
        if ctx.json {
            return ctx.json_value(&json_of(&screen));
        }
        return ctx.lines(&render::screen_said(&screen, ctx.texts));
    }
    let sections = client.sections().await?;
    if ctx.json {
        return ctx.json_value(&json_of(&sections));
    }
    let lang = ctx.texts.lang().code();
    let rows = sections
        .sections
        .iter()
        .map(|section| {
            vec![
                Cell::code(section.id.as_str()),
                Cell::text(section.names.get(lang)),
                Cell::text(section.icon.as_str()),
                Cell::text(section.order.to_string()),
                Cell::text(ctx.t(if section.module.is_some() {
                    "cli.sections.builtin"
                } else {
                    "cli.sections.declared"
                })),
            ]
        })
        .collect();
    let block = table(
        ctx,
        "cli.sections.title",
        &[
            "cli.app.id",
            "cli.app.name",
            "cli.sections.icon",
            "cli.sections.order",
            "cli.sections.kind",
        ],
        rows,
    );
    let mut blocks = vec![block];
    // Where each place stands in this person's menu, as every front end
    // shows it. A server from before the menu says nothing of it.
    if let Ok(menu) = client.menu().await {
        let mut rows = Vec::new();
        for group in &menu.groups {
            for place in &group.places {
                let state = if place.on {
                    "cli.menu.on"
                } else {
                    "cli.menu.off"
                };
                rows.push(vec![
                    Cell::text(group.name.as_str()),
                    Cell::text(place.name.as_str()),
                    Cell::code(place.key.as_str()),
                    Cell::text(ctx.t(state)),
                ]);
            }
        }
        let heads = [
            "cli.menu.group",
            "cli.app.name",
            "cli.app.id",
            "cli.menu.state",
        ];
        blocks.push(table(ctx, "cli.menu.title", &heads, rows));
    }
    if let Some(list) = client
        .installed_apps()
        .await
        .ok()
        .filter(|list| !list.apps.is_empty())
    {
        let rows = list
            .apps
            .iter()
            .map(|app| {
                let info = &app.manifest.app;
                vec![
                    Cell::code(info.id.as_str()),
                    Cell::text(info.names.pick(&info.name, lang)),
                    Cell::text(info.section.as_str()),
                ]
            })
            .collect();
        blocks.push(table(
            ctx,
            "cli.app.title",
            &["cli.app.id", "cli.app.name", "cli.app.section"],
            rows,
        ));
    }
    draw(ctx, blocks)
}

/// One line for an event.
fn event_line(event: &Event) -> Line {
    let (text, role) = match &event.kind {
        EventKind::HealthChanged { subject, from, to } => (
            format!("{subject}: {} → {}", from.slug(), to.slug()),
            match to {
                Health::Up => Role::Good,
                Health::Degraded => Role::Warn,
                Health::Down => Role::Bad,
                Health::Unknown => Role::Muted,
            },
        ),
        EventKind::ActionRan {
            action,
            target,
            actor,
            outcome,
        } => (
            format!("{action} {target} · {actor} · {}", outcome.slug()),
            Role::Plain,
        ),
        EventKind::AppInstalled {
            app,
            version,
            actor,
        } => (format!("{app} {version} · {actor}"), Role::Plain),
        EventKind::AppUpdated {
            app,
            from,
            to,
            actor,
        } => (format!("{app} {from} → {to} · {actor}"), Role::Plain),
        EventKind::AppRemoved { app, actor } | EventKind::AppStateChanged { app, actor, .. } => {
            (format!("{app} · {actor}"), Role::Plain)
        }
        EventKind::TaskFinished { task, state } => (format!("task {task} · {state}"), Role::Plain),
        EventKind::AttentionChanged {
            title,
            detail,
            severity,
            over,
            ..
        } => (
            format!(
                "{}: {}{}",
                clean(title),
                clean(detail),
                if *over { " ✓" } else { "" }
            ),
            match (over, severity) {
                (true, _) => Role::Good,
                (false, Health::Down) => Role::Bad,
                (false, _) => Role::Warn,
            },
        ),
        EventKind::AppEvent {
            app,
            event,
            text,
            resolved,
            ..
        } => (
            format!(
                "{app}/{event}: {}{}",
                clean(text),
                if *resolved { " ✓" } else { "" }
            ),
            if *resolved { Role::Good } else { Role::Warn },
        ),
        EventKind::RequestChanged {
            source,
            title,
            state,
            ..
        } => (
            format!("{} · {} · {source}", clean(title), clean(state)),
            match state.as_str() {
                "available" | "partial" => Role::Good,
                "stuck" | "declined" | "failed" => Role::Warn,
                _ => Role::Plain,
            },
        ),
        EventKind::DeviceMoved { device, from, to } => {
            let list = |all: &[String]| clean(&all.join(", "));
            (
                format!("{} · {} → {}", clean(device), list(from), list(to)),
                Role::Warn,
            )
        }
        EventKind::Message {
            subject,
            source,
            priority,
            ..
        } => (
            format!("{} · {source} · {}", clean(subject), priority.slug()),
            match priority {
                paapeos_core::comms::Priority::Urgent | paapeos_core::comms::Priority::High => {
                    Role::Warn
                }
                _ => Role::Plain,
            },
        ),
        EventKind::DeviceAdmitted { subject, text, .. }
        | EventKind::PasswordChanged { subject, text, .. }
        | EventKind::SecondFactorChanged { subject, text, .. } => {
            (format!("{} · {}", clean(subject), clean(text)), Role::Warn)
        }
        EventKind::DeviceAsking { text, .. } => (clean(text), Role::Warn),
        EventKind::Unknown => (String::new(), Role::Muted),
    };
    Line::of(
        format!(
            "{:>6}  {}  {:<18} {}",
            event.seq,
            event.at,
            event.kind.slug(),
            text
        ),
        role,
    )
}

/// Runs `paapeos events`.
pub(crate) async fn events(
    client: &Client,
    after: u64,
    limit: usize,
    follow: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let mut cursor = after;
    loop {
        let page = client.events(cursor, limit).await?;
        if ctx.json {
            ctx.json_value(&json_of(&page))?;
        } else {
            if page.missed > 0 {
                let missed = page.missed.to_string();
                ctx.lines(&[Line::of(
                    ctx.texts.fill("cli.events.missed", &[("count", &missed)]),
                    Role::Warn,
                )])?;
            }
            let lines: Vec<Line> = page.events.iter().map(event_line).collect();
            if !lines.is_empty() {
                ctx.lines(&lines)?;
            } else if !follow {
                ctx.lines(&[Line::of(ctx.t("cli.events.none"), Role::Muted)])?;
            }
        }
        cursor = page.next;
        if !follow {
            return Ok(());
        }
        if page.events.is_empty() {
            tokio::time::sleep(FOLLOW_EVERY).await;
        }
    }
}

/// The approval an access notice may undo, when it offers "not me".
fn undo_approval(event: &Event) -> Option<&str> {
    match &event.kind {
        EventKind::DeviceAdmitted {
            approval: Some(id),
            person: None,
            ..
        } if !id.is_empty() => Some(id.as_str()),
        _ => None,
    }
}

/// The line that runs the "not me" action a new-access notice offers.
fn action_line(ctx: &Ctx<'_>, event: &Event) -> Option<Line> {
    let id = undo_approval(event)?;
    Some(Line::of(
        format!(
            "  {}: paapeos notifications not-me {}",
            ctx.t("notices.not_me"),
            clean(id)
        ),
        Role::Accent,
    ))
}

/// Runs `paapeos notifications ...`.
pub(crate) async fn notifications(
    client: &Client,
    command: Option<&NotificationsCommand>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    match command.unwrap_or(&NotificationsCommand::List { unread: false }) {
        NotificationsCommand::List { unread } => {
            let list = client.notifications(*unread).await?;
            if ctx.json {
                return ctx.json_value(&json_of(&list));
            }
            let unread_count = list.unread.to_string();
            let mut lines = vec![Line::of(
                ctx.texts
                    .fill("cli.notifications.unread", &[("count", &unread_count)]),
                Role::Heading,
            )];
            if list.notifications.is_empty() {
                lines.push(Line::of(ctx.t("cli.notifications.none"), Role::Muted));
            }
            for notification in &list.notifications {
                let mut line = event_line(&notification.event);
                if notification.read {
                    for span in &mut line.spans {
                        span.role = Role::Muted;
                    }
                }
                lines.push(line);
                if let Some(action) = action_line(ctx, &notification.event) {
                    lines.push(action);
                }
            }
            ctx.lines(&lines)
        }
        NotificationsCommand::Read { id } => {
            let marked = client.mark_read(*id).await?;
            let count = marked.marked.to_string();
            let line = ctx
                .texts
                .fill("cli.notifications.marked", &[("count", &count)]);
            done(ctx, &json_of(&marked), line)
        }
        NotificationsCommand::NotMe { id, yes } => {
            if !*yes {
                if !std::io::stdin().is_terminal() {
                    return Err(CliError::Usage(ctx.t("cli.notifications.not_me_needs_tty")));
                }
                let question = ctx
                    .texts
                    .fill("cli.notifications.not_me_ask", &[("id", &clean(id))]);
                if !confirm(&question)? {
                    return Err(CliError::Cancelled(ctx.t("cli.cancelled")));
                }
            }
            let command = paapeos_core::presentation::ui::Command::call(
                "device_access_undo",
                json!({ "id": id }),
            );
            let encoded = serde_json::to_string(&command).unwrap_or_default();
            crate::comms::run_screen_command(client, &encoded, &[], ctx).await
        }
        NotificationsCommand::Clear { group } => {
            let options = crate::actions::RunOptions {
                files: &[],
                dry_run: false,
                key: None,
                yes: false,
                wait: false,
            };
            let arguments = match group {
                Some(group) => json!({ "group": group }),
                None => json!({}),
            }
            .to_string();
            crate::actions::call(
                client,
                "notifications_clear",
                &[],
                Some(&arguments),
                &options,
                ctx,
            )
            .await
        }
        NotificationsCommand::Subscriptions => {
            let subscriptions = client.subscriptions().await?;
            if ctx.json {
                return ctx.json_value(&json_of(&subscriptions));
            }
            topics(ctx, &subscriptions.topics)
        }
        NotificationsCommand::Subscribe { topics: typed } => {
            let parsed = typed
                .iter()
                .map(|text| {
                    text.parse::<Topic>()
                        .map_err(|error| CliError::Usage(error.to_string()))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let subscriptions = client.subscribe(parsed).await?;
            if ctx.json {
                return ctx.json_value(&json_of(&subscriptions));
            }
            topics(ctx, &subscriptions.topics)
        }
    }
}

fn topics(ctx: &mut Ctx<'_>, topics: &[Topic]) -> Result<(), CliError> {
    if topics.is_empty() {
        return ctx.lines(&[Line::of(ctx.t("cli.notifications.no_topics"), Role::Muted)]);
    }
    let lines: Vec<Line> = topics
        .iter()
        .map(|topic| Line::of(format!("● {topic}"), Role::Plain))
        .collect();
    ctx.lines(&lines)
}

/// A value typed for a parameter of an app's action. A day, a choice, several
/// of them, a file's handle and an exact number are text, also when they read
/// as JSON: `7` is a value an app may offer, and `1.5` as a JSON number is not
/// exact.
fn typed(kind: Option<ParamKind>, name: &str, text: &str) -> Result<Value, String> {
    match kind {
        Some(kind) if kind.is_exact() => crate::actions::exact(name, text),
        Some(
            ParamKind::Date
            | ParamKind::Choice
            | ParamKind::Many
            | ParamKind::Photo
            | ParamKind::File,
        ) => Ok(json!(text.trim())),
        _ => Ok(serde_json::from_str(text).unwrap_or_else(|_| json!(text))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_an_app_names_is_text_also_when_it_reads_as_a_number() {
        for (kind, text, value) in [
            (Some(ParamKind::Choice), "7", json!("7")),
            (Some(ParamKind::Many), "7", json!("7")),
            (Some(ParamKind::Photo), "12", json!("12")),
            (Some(ParamKind::Date), "2027-01-31", json!("2027-01-31")),
            (Some(ParamKind::Decimal), "1,5", json!("1.5")),
            (Some(ParamKind::Integer), "7", json!(7)),
            (Some(ParamKind::Boolean), "true", json!(true)),
            (None, "7", json!(7)),
            (None, "words", json!("words")),
        ] {
            assert_eq!(typed(kind, "it", text), Ok(value), "{kind:?} {text}");
        }
        assert!(typed(Some(ParamKind::Amount), "it", "1.234,5").is_err());
    }

    #[test]
    fn the_grant_line_keeps_the_other_grants_and_grants_every_action() {
        let manifest = Manifest::from_toml(
            "manifest_version = 1\n[app]\nid = \"notes\"\nversion = \"1.2.0\"\nname = \"Notes\"\nsection = \"apps\"\nicon = \"apps\"\nlevels = [\"shortcut\", \"actions\"]\n[entry]\nkind = \"http\"\nprotocol = \"paapeos-app/1\"\n[[actions]]\nid = \"wave\"\nlabel = \"Wave\"\nrole = \"member\"\nconfirm = \"Wave?\"\naudit = { verb = \"wave\" }\n[[actions]]\nid = \"unwave\"\nlabel = \"Unwave\"\nrole = \"member\"\nconfirm = \"Unwave?\"\naudit = { verb = \"unwave\" }\n",
        )
        .unwrap();
        let app = InstalledApp {
            manifest,
            state: paapeos_core::apps::AppState::Enabled,
            grants: Grants {
                reads: vec![Capability::Machines],
                actions: vec![LocalId::new("wave").unwrap()],
                notify: true,
            },
            ungranted: vec![LocalId::new("unwave").unwrap()],
            endpoint: None,
            service: None,
            installed_by: "owner".into(),
            installed_at: 0,
            updated_at: 0,
            revision: 1,
            health: None,
            events_cursor: None,
            origin: None,
        };
        assert_eq!(
            grant_line(&app),
            "paapeos app update notes --grant-read machines --grant-action wave --grant-action unwave --grant-notify"
        );
    }

    #[test]
    fn grants_are_read_as_typed() {
        let args = GrantArgs {
            reads: vec!["machines".into()],
            actions: vec!["mark_paid".into()],
            notify: true,
            all: false,
        };
        let grants = grants(&args, None).unwrap();
        assert!(
            grants.may_read(Capability::Machines) && grants.may_run("mark_paid") && grants.notify
        );
        let bad = GrantArgs {
            reads: vec!["root".into()],
            ..GrantArgs::default()
        };
        assert!(grants_err(&bad));
        let all_without_manifest = GrantArgs {
            all: true,
            ..GrantArgs::default()
        };
        assert!(grants_err(&all_without_manifest));
    }

    fn grants_err(args: &GrantArgs) -> bool {
        grants(args, None).is_err()
    }

    #[test]
    fn an_event_is_one_line() {
        let event = Event {
            seq: 3,
            at: "2026-12-15T10:00:00Z".into(),
            kind: EventKind::HealthChanged {
                subject: "wiki".into(),
                from: Health::Up,
                to: Health::Down,
            },
        };
        let line = event_line(&event);
        assert_eq!(line.spans[0].role, Role::Bad);
        assert!(line.spans[0].text.contains("wiki: up → down"));
    }

    #[test]
    fn a_new_access_notice_has_the_not_me_line() {
        let admitted = Event {
            seq: 4,
            at: "2026-12-15T10:00:00Z".into(),
            kind: EventKind::DeviceAdmitted {
                subject: "New access".into(),
                text: "A device was let in".into(),
                by: "ana".into(),
                device: "Chrome".into(),
                from: "192.0.2.10".into(),
                approval: Some("appr-1".into()),
                person: None,
            },
        };
        assert_eq!(undo_approval(&admitted), Some("appr-1"));
        let texts = crate::Texts::new(crate::Lang::En);
        let mut out = Vec::new();
        let ctx = Ctx {
            texts: &texts,
            paint: crate::render::Paint { color: false },
            json: false,
            out: &mut out,
        };
        let line = action_line(&ctx, &admitted).unwrap();
        let text: String = line.spans.iter().map(|span| span.text.as_str()).collect();
        assert!(
            text.contains("Not me") && text.contains("not-me appr-1"),
            "{text}"
        );
        let other = Event {
            kind: EventKind::DeviceAdmitted {
                subject: String::new(),
                text: String::new(),
                by: String::new(),
                device: String::new(),
                from: String::new(),
                approval: Some("appr-1".into()),
                person: Some("bo".into()),
            },
            ..admitted
        };
        assert_eq!(undo_approval(&other), None);
    }
}
