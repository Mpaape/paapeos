//! What each command does.

use crate::args::{
    module_api_path, Cli, Command, Global, SessionsAction, ShellCommand, Target, ThemeCommand,
};
use crate::config::{self, remember_server, Settings, TokenSource};
use crate::failure;
use crate::render::{self, Line, Paint, Role, Span};
use crate::text::{clean, clean_document};
use crate::{CliError, Texts};
use clap::CommandFactory;
use paapeos_client::approval::{self, SignInError};
use paapeos_client::reports::Shelf;
use paapeos_client::{Client, ClientConfig, ClientError, PasswordAnswer, RestartOutcome, ToolInfo};
use paapeos_core::contract::feature;
use paapeos_core::games::{GameQuery, PAGE};
use paapeos_core::model::{time, AuditOutcome, Health, Module};
use paapeos_core::presentation::ui::{Block, Cell, Column, Tone};
use paapeos_core::session::{
    group_sessions, left_behind, CodeSignIn, DeviceCredential, DeviceInvitation, PasswordRefusal,
    PasswordSignIn, SessionGroup, SessionInfo, SessionKind,
};
use paapeos_core::shell::launcher::CodeTab;
use paapeos_core::Section;
use serde_json::{json, Value};
use std::io::{IsTerminal, Write};
use std::path::Path;

/// Runs the command line of this process and returns its exit code.
///
/// What [`start`] does with the process's arguments and standard output.
pub fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().collect();
    start(args, &mut std::io::stdout())
}

/// Runs one command line, from the program's name on, and returns its exit
/// code; what it prints goes to `out`, its errors to standard error (as
/// JSON to `out` with `--json`).
///
/// The command runs on a thread with
/// [`PROGRAM_STACK_BYTES`](paapeos_core::stack::PROGRAM_STACK_BYTES) of
/// stack, the same on every system, whatever stack the caller has: built
/// unoptimised, parsing the command line alone needs more than the one
/// mebibyte Windows gives a program's first thread.
pub fn start<I, T>(args: I, out: &mut (dyn Write + Send)) -> std::process::ExitCode
where
    I: IntoIterator<Item = T> + Send,
    T: Into<std::ffi::OsString> + Clone,
{
    let ran = paapeos_core::stack::on_program_stack(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        Ok::<_, std::io::Error>(runtime.block_on(command_line(args, out)))
    });
    match ran.and_then(|code| code) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("paapeos: cannot start: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Parses a command line and runs it.
async fn command_line<I, T>(args: I, out: &mut dyn Write) -> std::process::ExitCode
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let args: Vec<std::ffi::OsString> = args.into_iter().map(Into::into).collect();
    let cli = match Cli::read(args.clone()) {
        Ok(cli) => cli,
        Err(error) => error.exit(),
    };
    let json = cli.global.json;
    match run(&cli, &mut *out).await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(CliError::OutputClosed) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            let settings = Settings::for_an_error(&cli.global);
            let texts = Texts::new(settings.lang);
            let shelf = settings.state_dir.clone().map(Shelf::new);
            let kept = failure::keep(&error, name_of(args), shelf.as_ref(), &texts);
            if json {
                // The action catalog's envelope as the server sent it
                // (docs/reference/errors.md); else the command's own words.
                let body = match error.envelope() {
                    Some(envelope) => json!({ "error": envelope }),
                    None => {
                        let mut body =
                            json!({ "kind": error.kind(), "message": error.to_string() });
                        if let CliError::Client(why) = &error {
                            if let Some(code) = failure::told(why, &texts).code {
                                body["code"] = code.into();
                            }
                        }
                        json!({ "error": body })
                    }
                };
                let _ = writeln!(out, "{}", pretty(&body));
            } else {
                let explained = crate::explain::error(&settings, &texts, &error).await;
                let verbose = cli.global.verbose;
                for line in failure::lines_of(&error, &texts, verbose, kept, explained) {
                    eprintln!("{line}");
                }
            }
            std::process::ExitCode::from(error.exit_code())
        }
    }
}

/// The name of the command of a command line that was already read, as a
/// report names it: never what it was given.
fn name_of(args: Vec<std::ffi::OsString>) -> &'static str {
    let read = Cli::command().try_get_matches_from(args).ok();
    let name = read.as_ref().and_then(clap::ArgMatches::subcommand_name);
    // The parity table is where a name is written in the program.
    crate::parity::ROUTES
        .iter()
        .filter_map(|entry| entry.cli.split(' ').next())
        .find(|known| Some(*known) == name)
        .unwrap_or("command")
}

/// Runs one command line, writing what it prints to `out`.
///
/// # Errors
///
/// Any [`CliError`]; the caller prints it and exits with its code.
pub async fn run(cli: &Cli, out: &mut dyn Write) -> Result<(), CliError> {
    if let Command::Completions { shell } = &cli.command {
        let mut command = Cli::command();
        let mut script = Vec::new();
        clap_complete::generate(*shell, &mut command, "paapeos", &mut script);
        out.write_all(&script)?;
        out.flush()?;
        return Ok(());
    }
    if let Command::Docs { slug } = &cli.command {
        return docs(slug.as_deref(), cli.global.json, out);
    }
    if let Command::App { command } = &cli.command {
        if crate::app_dev::is_offline(command) {
            return crate::app_dev::run(command, cli.global.json, out).await;
        }
    }
    if let Command::Tv { command } = &cli.command {
        return crate::tv::run(command, out).await;
    }
    if let Command::Man { dir } = &cli.command {
        std::fs::create_dir_all(dir)?;
        clap_mangen::generate_to(Cli::command(), dir)?;
        return Ok(());
    }
    let settings = Settings::resolve(&cli.global)?;
    let texts = Texts::new(settings.lang);
    match &cli.command {
        Command::Theme { command } => {
            let command = command.as_ref().unwrap_or(&ThemeCommand::List);
            return crate::themes::run(command, &settings, &texts, out).await;
        }
        Command::Shell { command } => {
            let command = command.as_ref().unwrap_or(&ShellCommand::Show);
            return crate::shell::run(command, &settings, &texts, out);
        }
        _ => {}
    }
    execute(cli, &settings, out).await
}

/// Runs one command with settings already resolved.
///
/// # Errors
///
/// Any [`CliError`].
pub async fn execute(cli: &Cli, settings: &Settings, out: &mut dyn Write) -> Result<(), CliError> {
    let texts = Texts::new(settings.lang);
    let paint = Paint {
        color: settings.color,
    };
    let mut ctx = Ctx {
        texts: &texts,
        paint,
        json: settings.json,
        out,
    };
    match &cli.command {
        Command::Login {
            user,
            device,
            prompt,
        } => {
            let settings = &known_house(settings, &mut ctx).await?;
            return if let Some(user) = user {
                password_login(settings, user, &mut ctx).await
            } else if login_by_device(&cli.global, *device, *prompt) {
                device_login(settings, &mut ctx).await
            } else {
                login(&cli.global, settings, *prompt, &mut ctx).await
            };
        }
        Command::Logout => return logout(settings, &mut ctx).await,
        Command::Trust { command } => {
            let house = unproven_house(settings, &texts)?;
            return crate::trust::run(&house, command, &mut ctx).await;
        }
        Command::Report { note, yes, discard } => {
            let note = note.as_deref();
            return failure::report(settings, note, *yes, *discard, &mut ctx).await;
        }
        _ => {}
    }
    let client = client(settings, &texts)?;
    let command = &cli.command;
    if matches!(command, Command::Status) && crate::tui::status::is_drawn(settings) {
        let palette = crate::themes::current_palette(settings);
        let text = crate::tui::status::status(&client, &texts, palette.as_ref(), ctx.paint).await?;
        return ctx.write(&text);
    }
    match command {
        Command::Code { tab, filter } if tab.is_some() || filter.is_some() => {
            let tab = match tab {
                Some(tab) => *tab,
                None if filter.is_some() => CodeTab::Repositories,
                None => CodeTab::Projects,
            };
            let opened = client
                .open(&paapeos_core::presentation::ui::Target::Code {
                    tab,
                    q: filter.clone(),
                })
                .await?;
            if ctx.json {
                return ctx.json_value(&crate::apps::json_of(&opened.screen));
            }
            return ctx.lines(&render::screen(&opened.screen));
        }
        _ => {}
    }
    if let Some(module) = command.module() {
        return module_view(&client, module, &module_api_path(module), &mut ctx).await;
    }
    match command {
        Command::Ui { module } => {
            let path = format!("api/v1/ui/{}", module.slug());
            module_view(&client, *module, &path, &mut ctx).await
        }
        Command::Topology { view } => {
            let query = view
                .as_ref()
                .map(|v| format!("?view={v}"))
                .unwrap_or_default();
            if ctx.json {
                let graph = client
                    .get_json(&format!("api/v1/infra/topology{query}"))
                    .await?;
                return ctx.json_value(&graph);
            }
            let screen = client
                .get(&format!("api/v1/ui/infra/topology{query}"))
                .await?;
            ctx.lines(&render::screen(&screen))
        }
        Command::Inventory => inventory(&client, &mut ctx).await,
        Command::Adapters => adapters(&client, &mut ctx).await,
        Command::Routes => routes(&client, &mut ctx).await,
        Command::Context { full } => {
            let document = client.context(*full).await?;
            if ctx.json {
                ctx.json_value(&json!({ "context": document }))
            } else {
                ctx.write(&clean_document(&document))
            }
        }
        Command::Alerts => alerts(&client, &mut ctx).await,
        Command::Audit {
            limit,
            actor,
            action,
            target,
            since,
            outcome,
        } => {
            let filter = paapeos_core::model::AuditFilter {
                actor: actor.clone(),
                action: action.clone(),
                target: target.clone(),
                since: since.clone(),
                outcome: outcome.clone(),
            };
            audit(&client, *limit, &filter, &mut ctx).await
        }
        Command::Agents {
            command: Some(command),
        } => agents(&client, command, &mut ctx).await,
        Command::History { service, limit } => history(&client, service, *limit, &mut ctx).await,
        Command::Whoami => whoami(&client, settings, &mut ctx).await,
        Command::Sessions { action } => match action.as_ref().unwrap_or(&SessionsAction::List) {
            SessionsAction::Invite { role, name } => {
                let invitation = client.invite_device(name, *role).await?;
                show_invitation(&invitation, "cli.devices.invited", name, &mut ctx)
            }
            SessionsAction::Approve {
                code,
                role,
                remember,
                name,
                yes,
            } => {
                if !yes {
                    if !std::io::stdin().is_terminal() {
                        return Err(CliError::Usage(ctx.t("cli.devices.needs_tty")));
                    }
                    let asking = client.lookup_device(code).await?;
                    eprintln!("{}", describe_asking(&asking, &ctx));
                    if !confirm(&ctx.t("cli.devices.confirm"))? {
                        return Err(CliError::Cancelled(ctx.t("cli.cancelled")));
                    }
                }
                let reply = client
                    .approve_device(code, *role, *remember, name.as_deref())
                    .await?;
                if ctx.json {
                    ctx.json_value(&reply)
                } else {
                    let text = ctx.t("cli.devices.approved");
                    ctx.lines(&[Line::of(text, Role::Good)])
                }
            }
            SessionsAction::List => sessions(&client, &mut ctx).await,
            SessionsAction::Revoke { id } => revoke_session(&client, id, &mut ctx).await,
            SessionsAction::RevokeIdle { yes } => revoke_idle(&client, *yes, &mut ctx).await,
        },
        Command::Version => version(&client, &mut ctx).await,
        Command::Schema => {
            let schema = client.schema().await?;
            ctx.json_value(&schema)
        }
        Command::Ping => {
            let body = client.health().await?;
            if ctx.json {
                ctx.json_value(&json!({ "ok": true, "answer": body }))
            } else {
                ctx.lines(&[Line::of(format!("● {}", clean(&body)), Role::Good)])
            }
        }
        Command::Restart { target, yes } => restart(&client, target, *yes, &mut ctx).await,
        Command::Workload {
            workload,
            logs,
            tail,
        } => crate::workload::show(&client, workload, *logs, *tail, &mut ctx).await,
        Command::Call { tool, arguments } => {
            call(&client, tool.as_deref(), arguments.as_deref(), &mut ctx).await
        }
        Command::Pool { command } => {
            crate::pool::commands::pool(&client, command.as_ref(), settings, &mut ctx).await
        }
        Command::Tasks { command } => {
            crate::pool::commands::tasks(&client, command, &mut ctx).await
        }
        Command::App { command } => crate::apps::app(&client, command, &mut ctx).await,
        Command::Requests => crate::apps::requests(&client, &mut ctx).await,
        Command::Sections { id, data } => {
            crate::apps::sections(&client, id.as_deref(), *data, &mut ctx).await
        }
        Command::Events {
            after,
            limit,
            follow,
        } => crate::apps::events(&client, *after, *limit, *follow, &mut ctx).await,
        Command::Open { target } => crate::comms::open_place(&client, target, &mut ctx).await,
        Command::Command { command, fields } => {
            crate::comms::run_screen_command(&client, command, fields, &mut ctx).await
        }
        Command::Comms { command } => crate::comms::run(&client, command.as_ref(), &mut ctx).await,
        Command::Games {
            command: Some(crate::args::GamesCommand::Play),
            ..
        } => crate::games::to_play(&client, &mut ctx).await,
        Command::Games {
            command: Some(crate::args::GamesCommand::Televisions),
            ..
        } => crate::games::televisions(&client, &mut ctx).await,
        Command::Games {
            command: Some(crate::args::GamesCommand::Computers),
            ..
        } => crate::games::computers(&client, &mut ctx).await,
        Command::Games {
            command: None,
            search,
            platform,
            favourites,
            playable,
            offset,
            limit,
        } => {
            let query = GameQuery {
                search: search.clone(),
                platform: platform.clone(),
                favourites: *favourites,
                playable: *playable,
                offset: offset.unwrap_or(0),
                // `--offset 0` asks for the first page, not for the overview.
                limit: limit.or(offset.map(|_| PAGE)),
            };
            crate::games::run(&client, &query, &mut ctx).await
        }
        Command::Packages { command } => {
            crate::packages::run(&client, command.as_ref(), &mut ctx).await
        }
        Command::Projects { command } => {
            crate::projects::run(&client, command.as_ref(), &mut ctx).await
        }
        Command::Study { command } => crate::study::run(&client, command.as_ref(), &mut ctx).await,
        Command::Files { command } => crate::files::run(&client, command.as_ref(), &mut ctx).await,
        Command::Updates { command } => {
            crate::updates::run(&client, command.as_ref(), &mut ctx).await
        }
        Command::Home { command } => crate::home::run(&client, command.as_ref(), &mut ctx).await,
        Command::Messages { command } => {
            crate::messages::run(&client, command.as_ref(), &mut ctx).await
        }
        Command::Studio { command } => {
            crate::studio::run(&client, command.as_ref(), &mut ctx).await
        }
        Command::Net { command } => crate::network::run(&client, command, &mut ctx).await,
        Command::Security {
            command: Some(command),
        } => crate::security::run(&client, command, &mut ctx).await,
        Command::Actions { command } => {
            crate::actions::run(&client, command.as_ref(), &mut ctx).await
        }
        Command::Settings { command, version } => {
            crate::settings::run(&client, command.as_ref(), *version, &mut ctx).await
        }
        Command::People { command, version } => {
            crate::people::run(&client, command.as_ref(), *version, &mut ctx).await
        }
        Command::Notifications { command } => {
            crate::apps::notifications(&client, command.as_ref(), &mut ctx).await
        }
        Command::Tui {
            interval,
            mouse,
            module,
        } => {
            let options = crate::tui::Options {
                server: client.base().to_string(),
                interval: std::time::Duration::from_secs(
                    interval
                        .or(settings.file.refresh_seconds)
                        .unwrap_or(15)
                        .max(2),
                ),
                mouse: *mouse || settings.file.mouse.unwrap_or(false),
                color: !cli.global.no_color
                    && !config::Environment::current().no_color
                    && settings.file.color.unwrap_or(true),
                first: module.unwrap_or(crate::tui::app::Tab::Module(Module::Overview)),
                theme: crate::themes::current(settings).to_string(),
                motion: settings.file.motion.unwrap_or(true),
                config: settings.path.clone(),
                state: settings.state_dir.clone(),
            };
            crate::tui::run(client, texts.clone(), options).await
        }
        _ => Err(CliError::Usage("this command needs no server".into())),
    }
}

/// Builds the client from the settings.
///
/// # Errors
///
/// [`CliError::Usage`] without a server address, and any error reading the
/// token or the CA file.
pub fn client(settings: &Settings, texts: &Texts) -> Result<Client, CliError> {
    let url = settings
        .url
        .as_deref()
        .ok_or_else(|| CliError::Usage(texts.t("cli.no_server")))?;
    let mut config = ClientConfig::new(url)?
        .with_timeout(settings.timeout)
        .with_lang(settings.lang)
        .named("cli");
    if let Some(source) = &settings.token {
        warn_in_clear(config.base(), texts);
        config = config.with_token(source.read()?);
    }
    if let Some(path) = &settings.ca_cert {
        config = config.extra_ca_pem(read_authority(path)?);
    }
    Ok(Client::new(config)?)
}

fn read_authority(path: &Path) -> Result<Vec<u8>, CliError> {
    std::fs::read(path).map_err(|error| {
        CliError::Client(ClientError::Config(format!(
            "cannot read {}: {error}",
            path.display()
        )))
    })
}

/// Says that a credential crosses a network in clear, once per command.
fn warn_in_clear(url: &paapeos_client::Url, texts: &Texts) {
    static SAID: std::sync::Once = std::sync::Once::new();
    if config::in_clear(url) {
        SAID.call_once(|| {
            let said = texts.fill("cli.connect.plain_http", &[("url", url.as_str())]);
            eprintln!("{}", clean(&said));
        });
    }
}

/// The house as `paapeos trust` asks it: with nothing it was given to trust
/// it by.
fn unproven_house(settings: &Settings, texts: &Texts) -> Result<crate::trust::House, CliError> {
    let url = settings
        .url
        .as_deref()
        .ok_or_else(|| CliError::Usage(texts.t("cli.no_server")))?;
    let own = settings
        .file
        .url
        .as_deref()
        .is_some_and(|own| config::same_server(url, &config::with_scheme(own)));
    Ok(crate::trust::House {
        plain: ClientConfig::new(url)?
            .with_timeout(settings.timeout)
            .with_lang(settings.lang)
            .named("cli"),
        token: settings.token.as_ref().map(TokenSource::read).transpose()?,
        config: own.then(|| settings.path.clone()),
    })
}

/// The settings to sign in with at a house: as they are when this machine
/// can check who answers, else with the authority the person compared just
/// now. One given with `--ca-cert` for the first time is shown, to compare.
async fn known_house(settings: &Settings, ctx: &mut Ctx<'_>) -> Result<Settings, CliError> {
    let anonymous = Settings {
        token: None,
        ..settings.clone()
    };
    if let Err(error) = client(&anonymous, ctx.texts)?.trust().await {
        if error.untrusted_authority() {
            let house = unproven_house(&anonymous, ctx.texts)?;
            let authority = match crate::trust::compare(&house.plain, ctx).await {
                // It has no authority to show, so there is nothing to compare.
                Err(CliError::Client(ClientError::NotFound(_))) => {
                    let url = house.plain.base().as_str();
                    let said = ctx.texts.fill("cli.login.no_authority", &[("url", url)]);
                    return Err(CliError::Usage(said));
                }
                compared => compared?,
            };
            let kept =
                config::keep_authority(&settings.path, &authority.file_name(), &authority.pem)?;
            return Ok(Settings {
                ca_cert: Some(kept),
                ..settings.clone()
            });
        }
    }
    if let Some(path) = settings
        .ca_cert
        .as_deref()
        .filter(|path| settings.file.ca_cert.as_deref() != Some(path))
    {
        let pem = read_authority(path)?;
        if let Some(authority) = crate::trust::store::Authority::of(&String::from_utf8_lossy(&pem))
        {
            let lines = [
                Line::of(ctx.t("cli.login.authority"), Role::Muted),
                Line::of(authority.fingerprint, Role::Code),
            ];
            eprintln!("{}", ctx.paint.lines(&lines));
        }
    }
    Ok(settings.clone())
}

/// Where a command writes, and how.
pub(crate) struct Ctx<'a> {
    pub(crate) texts: &'a Texts,
    pub(crate) paint: Paint,
    pub(crate) json: bool,
    pub(crate) out: &'a mut dyn Write,
}

impl Ctx<'_> {
    pub(crate) fn write(&mut self, text: &str) -> Result<(), CliError> {
        self.out.write_all(text.as_bytes())?;
        if !text.ends_with('\n') {
            self.out.write_all(b"\n")?;
        }
        self.out.flush()?;
        Ok(())
    }

    pub(crate) fn lines(&mut self, lines: &[Line]) -> Result<(), CliError> {
        let text = self.paint.lines(lines);
        self.write(&text)
    }

    pub(crate) fn json_value(&mut self, value: &Value) -> Result<(), CliError> {
        let text = pretty(value);
        self.write(&text)
    }

    pub(crate) fn blocks(&mut self, blocks: &[Block]) -> Result<(), CliError> {
        self.lines(&render::blocks(blocks))
    }

    pub(crate) fn t(&self, key: &str) -> String {
        self.texts.t(key)
    }
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

async fn module_view(
    client: &Client,
    module: Module,
    api_path: &str,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    if ctx.json {
        let value = client.get_json(api_path).await?;
        return ctx.json_value(&value);
    }
    let screen = client.screen(module).await?;
    ctx.lines(&render::screen_said(&screen, ctx.texts))
}

/// A table block with translated headings.
fn table(ctx: &Ctx<'_>, title: &str, headings: &[(&str, bool)], rows: Vec<Vec<Cell>>) -> Block {
    Block::Table {
        title: ctx.t(title),
        note: None,
        columns: headings
            .iter()
            .map(|(key, numeric)| Column {
                label: ctx.t(key),
                numeric: *numeric,
            })
            .collect(),
        rows,
    }
}

/// The notice for a section that holds no data.
fn section_notice<T>(ctx: &Ctx<'_>, title: &str, section: &Section<T>) -> Option<Block> {
    match section {
        Section::Ready(_) => None,
        Section::NotConfigured => Some(Block::Notice {
            title: ctx.t(title),
            tone: Tone::NotConfigured,
            text: ctx.t("state.not_configured"),
            detail: None,
            code: None,
        }),
        Section::Failed(error) => Some(Block::Notice {
            title: ctx.t(title),
            tone: Tone::Failed,
            text: ctx.t("state.failed"),
            detail: Some(error.message.clone()),
            code: None,
        }),
    }
}

fn status(ctx: &Ctx<'_>, health: Health) -> Cell {
    use paapeos_core::presentation::i18n::TextKey;
    Cell::Status {
        health,
        label: ctx.t(health.text_key()),
    }
}

fn empty_or(ctx: &Ctx<'_>, block: Block, empty: bool) -> Block {
    if empty {
        Block::Notice {
            title: match &block {
                Block::Table { title, .. } => title.clone(),
                _ => String::new(),
            },
            tone: Tone::Empty,
            text: ctx.t("cli.empty"),
            detail: None,
            code: None,
        }
    } else {
        block
    }
}

async fn inventory(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        let value = client.get_json("api/v1/inventory").await?;
        return ctx.json_value(&value);
    }
    let hosts = client.inventory().await?;
    let rows: Vec<Vec<Cell>> = hosts
        .iter()
        .map(|host| {
            vec![
                Cell::text(&host.name),
                Cell::Code {
                    text: host.address.clone().unwrap_or_default(),
                },
                Cell::optional(host.role.as_deref()),
                Cell::optional(host.os.as_deref()),
                Cell::Tags {
                    tags: host.runs.clone(),
                },
            ]
        })
        .collect();
    let block = table(
        ctx,
        "cli.inventory",
        &[
            ("cli.col.name", false),
            ("cli.col.address", false),
            ("cli.col.role", false),
            ("cli.col.os", false),
            ("cli.col.capabilities", false),
        ],
        rows,
    );
    let block = empty_or(ctx, block, hosts.is_empty());
    ctx.blocks(&[block])
}

async fn adapters(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        let value = client.get_json("api/v1/adapters").await?;
        return ctx.json_value(&value);
    }
    let adapters = client.adapters().await?;
    let rows = adapters
        .iter()
        .map(|adapter| {
            vec![
                Cell::code(&adapter.name),
                Cell::Tags {
                    tags: adapter
                        .capabilities
                        .iter()
                        .map(|c| c.slug().to_string())
                        .collect(),
                },
                Cell::text(&adapter.summary),
            ]
        })
        .collect();
    let block = table(
        ctx,
        "cli.adapters",
        &[
            ("cli.col.adapter", false),
            ("cli.col.capabilities", false),
            ("cli.col.summary", false),
        ],
        rows,
    );
    let block = empty_or(ctx, block, adapters.is_empty());
    ctx.blocks(&[block])
}

async fn routes(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        let value = client.get_json("api/v1/routes").await?;
        return ctx.json_value(&value);
    }
    let routes = client.routes().await?;
    let rows = routes
        .iter()
        .map(|route| {
            vec![
                Cell::text(&route.method),
                Cell::code(&route.path),
                Cell::text(&route.kind),
                Cell::text(&route.access),
                Cell::text(&route.summary),
            ]
        })
        .collect();
    let block = table(
        ctx,
        "cli.routes",
        &[
            ("cli.col.method", false),
            ("cli.col.path", false),
            ("cli.col.kind", false),
            ("cli.col.access", false),
            ("cli.col.summary", false),
        ],
        rows,
    );
    ctx.blocks(&[block])
}

async fn alerts(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        let value = client.get_json("api/v1/monitoring").await?;
        let list = value
            .get("attention")
            .filter(|attention| attention.is_array())
            .or_else(|| value.get("alerts"))
            .unwrap_or(&Value::Null);
        return ctx.json_value(list);
    }
    let monitoring = client.monitoring().await?;
    if monitoring.attention.is_empty() {
        return ctx.blocks(&[Block::Notice {
            title: ctx.t("cli.alerts"),
            tone: Tone::Good,
            text: ctx.t("overview.all_good"),
            detail: None,
            code: None,
        }]);
    }
    let now = paapeos_core::model::time::now_unix();
    let since = |at: &str| {
        let unix = paapeos_core::model::time::unix(at);
        let lasts = unix.map(|unix| crate::pool::view::span(now.saturating_sub(unix)));
        match (render::here(at), lasts) {
            (Some(here), Some(lasts)) => format!("{here} ({lasts})"),
            _ => at.to_string(),
        }
    };
    let rows = paapeos_core::attention::lines(&monitoring.attention)
        .into_iter()
        .map(|line| {
            vec![
                status(ctx, line.severity),
                Cell::text(ctx.texts.attention_line(&line)),
                line.since().map_or_else(
                    || Cell::text(ctx.t("attention.not_known")),
                    |at| Cell::code(since(at)),
                ),
            ]
        })
        .collect();
    let mut block = table(
        ctx,
        "cli.alerts",
        &[
            ("cli.col.severity", false),
            ("cli.col.name", false),
            ("cli.col.since", false),
        ],
        rows,
    );
    if let Block::Table { title, .. } = &mut block {
        let total = paapeos_core::attention::Counts::of(&monitoring.attention).total();
        *title = format!(
            "{title} · {}",
            ctx.texts.count("figure.state_attention", total as u64)
        );
    }
    ctx.blocks(&[block])
}

fn outcome_cell(ctx: &Ctx<'_>, outcome: &AuditOutcome) -> Cell {
    let health = match outcome {
        AuditOutcome::Succeeded => Health::Up,
        AuditOutcome::Refused(_) => Health::Degraded,
        AuditOutcome::Failed(_) => Health::Down,
        _ => Health::Unknown,
    };
    let mut label = ctx.t(&format!("cli.outcome.{}", outcome.slug()));
    if let AuditOutcome::Refused(reason) | AuditOutcome::Failed(reason) = outcome {
        label = format!("{label}: {reason}");
    }
    Cell::Status { health, label }
}

async fn audit(
    client: &Client,
    limit: usize,
    filter: &paapeos_core::model::AuditFilter,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let events = client.audit_filtered(limit, filter).await?;
    if ctx.json {
        return ctx.json_value(&serde_json::to_value(&events).unwrap_or(Value::Null));
    }
    if let Some(notice) = section_notice(ctx, "cli.audit", &events) {
        return ctx.blocks(&[notice]);
    }
    let events = events.ready().cloned().unwrap_or_default();
    let rows = events
        .iter()
        .map(|event| {
            let via = event.via.map_or("", |via| via.slug());
            let mut target = event.target.clone();
            if let Some(reason) = &event.reason {
                // Untrusted: shown as a quotation, never as our own words.
                target = format!("{target} «{reason}»");
            }
            vec![
                Cell::code(&event.at),
                Cell::text(if via.is_empty() {
                    event.actor.clone()
                } else {
                    format!("{} ({via})", event.actor)
                }),
                Cell::text(&event.action),
                Cell::code(target),
                outcome_cell(ctx, &event.outcome),
            ]
        })
        .collect();
    let block = table(
        ctx,
        "cli.audit",
        &[
            ("cli.col.when", false),
            ("cli.col.actor", false),
            ("cli.col.action", false),
            ("cli.col.target", false),
            ("cli.col.outcome", false),
        ],
        rows,
    );
    let block = empty_or(ctx, block, events.is_empty());
    ctx.blocks(&[block])
}

async fn history(
    client: &Client,
    service: &str,
    limit: usize,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    if ctx.json {
        let value = client
            .get_json(&format!(
                "api/v1/history/{}?limit={limit}",
                escape_segment(service)
            ))
            .await?;
        return ctx.json_value(&value);
    }
    let samples = client.history(service, limit).await?;
    if let Some(notice) = section_notice(ctx, "cli.history", &samples) {
        return ctx.blocks(&[notice]);
    }
    let samples = samples.ready().cloned().unwrap_or_default();
    let rows = samples
        .iter()
        .map(|sample| vec![Cell::code(&sample.at), status(ctx, sample.health)])
        .collect();
    let mut block = table(
        ctx,
        "cli.history",
        &[("cli.col.when", false), ("cli.col.health", false)],
        rows,
    );
    if let Block::Table { title, .. } = &mut block {
        *title = format!("{title}: {service}");
    }
    let block = empty_or(ctx, block, samples.is_empty());
    ctx.blocks(&[block])
}

fn escape_segment(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

async fn whoami(client: &Client, settings: &Settings, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        let value = client.get_json("api/v1/whoami").await?;
        return ctx.json_value(&value);
    }
    let me = client.whoami().await?;
    let who = match (&me.name, &me.role) {
        (Some(name), Some(role)) => format!("{name} ({role})"),
        (Some(name), None) => name.clone(),
        _ => ctx.t("cli.anonymous"),
    };
    let (symbol, role) = if me.signed_in {
        ("●", Role::Good)
    } else {
        ("○", Role::Muted)
    };
    let lines = vec![
        Line {
            spans: vec![
                Span::new(format!("{symbol} "), role),
                Span::new(clean(&who), Role::Strong),
            ],
            action: None,
        },
        Line::of(
            format!("{}: {}", ctx.t("cli.col.mode"), clean(&me.mode)),
            Role::Muted,
        ),
        Line::of(
            format!(
                "{}: {}",
                ctx.t("cli.col.server"),
                settings.url.as_deref().unwrap_or_default()
            ),
            Role::Muted,
        ),
    ];
    ctx.lines(&lines)
}

async fn version(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        let mut value = client.get_json("api/v1/version").await?;
        if let Some(object) = value.as_object_mut() {
            object.insert("client".into(), json!(env!("CARGO_PKG_VERSION")));
        }
        return ctx.json_value(&value);
    }
    let server = client.version().await?;
    ctx.lines(&[
        Line::of(
            format!("{} {}", clean(&server.name), clean(&server.version)),
            Role::Strong,
        ),
        Line::of(
            format!("paapeos {} · {}", env!("CARGO_PKG_VERSION"), client.base()),
            Role::Muted,
        ),
    ])?;
    // The two numbers are of no use to whoever does not know they do not fit.
    match paapeos_client::check_compatible(&server, env!("CARGO_PKG_VERSION")) {
        Err(error) => {
            let url = client.base().as_str();
            let said = crate::explain::explained(ctx.texts, url, true, &error)
                .map_or_else(|| error.to_string(), |said| said.line);
            ctx.lines(&[Line::of(clean(&said), Role::Warn)])
        }
        Ok(()) => match crate::outdated_notice(ctx.texts, &server.version) {
            Some(notice) => ctx.lines(&[Line::of(clean(&notice), Role::Warn)]),
            None => Ok(()),
        },
    }
}

/// `paapeos docs`: the reference pages compiled into this program, the
/// same the server serves at `/api/v1/docs`.
fn docs(slug: Option<&str>, json: bool, out: &mut dyn Write) -> Result<(), CliError> {
    let text = match slug {
        Some(slug) => {
            let page = paapeos_docs::page(slug).ok_or_else(|| {
                CliError::Usage(format!(
                    "no reference page is called {slug:?}; `paapeos docs` lists them"
                ))
            })?;
            if json {
                pretty(&json!({ "slug": page.slug, "title": page.title, "text": page.text }))
            } else {
                page.text.to_string()
            }
        }
        None if json => pretty(&json!({
            "pages": paapeos_docs::PAGES
                .iter()
                .map(|page| json!({ "slug": page.slug, "title": page.title }))
                .collect::<Vec<_>>()
        })),
        None => {
            let width = paapeos_docs::PAGES
                .iter()
                .map(|page| page.slug.len())
                .max()
                .unwrap_or(0);
            paapeos_docs::PAGES
                .iter()
                .map(|page| format!("{:width$}  {}\n", page.slug, page.title))
                .collect()
        }
    };
    out.write_all(text.as_bytes())?;
    if !text.ends_with('\n') {
        writeln!(out)?;
    }
    out.flush()?;
    Ok(())
}

/// Asks a yes-or-no question on the terminal; anything but yes is no.
pub(crate) fn confirm(question: &str) -> Result<bool, CliError> {
    eprint!("{question}");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    let answer = answer.trim().to_lowercase();
    Ok(matches!(
        answer.as_str(),
        "y" | "yes" | "s" | "sim" | "si" | "sí"
    ))
}

async fn restart(
    client: &Client,
    target: &Target,
    yes: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    if !yes {
        if !std::io::stdin().is_terminal() {
            return Err(CliError::Usage(ctx.t("cli.confirm.needs_tty")));
        }
        let question = ctx.texts.fill(
            "cli.confirm.restart",
            &[("target", &format!("{} {}", target.kind, target.workload))],
        );
        if !confirm(&question)? {
            return Err(CliError::Cancelled(ctx.t("cli.cancelled")));
        }
    }
    let outcome = client.restart(target.kind, &target.workload).await?;
    report_restart(&outcome, ctx)
}

fn report_restart(outcome: &RestartOutcome, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let event = &outcome.event;
    if ctx.json {
        ctx.json_value(&serde_json::to_value(outcome).unwrap_or(Value::Null))?;
    } else {
        let Cell::Status { health, label } = outcome_cell(ctx, &event.outcome) else {
            unreachable!("outcome_cell makes a status");
        };
        let (symbol, role) = render::health_mark(health);
        ctx.lines(&[Line {
            spans: vec![
                Span::new(format!("{symbol} "), role),
                Span::new(clean(&label), role),
                Span::new(format!("  {}", clean(&event.target)), Role::Code),
            ],
            action: None,
        }])?;
    }
    match &event.outcome {
        AuditOutcome::Refused(reason) | AuditOutcome::Failed(reason) => {
            Err(CliError::NotDone(format!("{}: {reason}", event.target)))
        }
        _ => Ok(()),
    }
}

async fn call(
    client: &Client,
    tool: Option<&str>,
    arguments: Option<&str>,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let Some(tool) = tool else {
        let tools = client.tools().await?;
        if ctx.json {
            return ctx.json_value(&serde_json::to_value(&tools).unwrap_or(Value::Null));
        }
        return ctx.blocks(&[tools_table(ctx, &tools)]);
    };
    let arguments: Value = match arguments {
        None => json!({}),
        Some(text) => serde_json::from_str(text)
            .ok()
            .filter(Value::is_object)
            .ok_or_else(|| CliError::Usage(ctx.t("cli.call.not_json")))?,
    };
    let result = client.call_tool(tool, arguments).await?;
    if ctx.json {
        ctx.json_value(&serde_json::to_value(&result).unwrap_or(Value::Null))?;
    } else {
        ctx.write(&clean_document(&result.text))?;
    }
    if result.is_error {
        return Err(CliError::NotDone(format!("{tool} reported a failure")));
    }
    Ok(())
}

fn tools_table(ctx: &Ctx<'_>, tools: &[ToolInfo]) -> Block {
    let rows = tools
        .iter()
        .map(|tool| {
            let mut description = tool.description.clone();
            if tool.is_destructive() {
                description = format!("{} ({})", description, ctx.t("cli.destructive"));
            }
            vec![
                if tool.is_destructive() {
                    Cell::Warning {
                        text: tool.name.clone(),
                    }
                } else {
                    Cell::code(&tool.name)
                },
                Cell::text(description),
            ]
        })
        .collect();
    table(
        ctx,
        "cli.tools",
        &[("cli.col.tool", false), ("cli.col.description", false)],
        rows,
    )
}

/// Reads the token to log in with: from the command line, the environment
/// or a prompt; never from the file being written.
fn login_token(
    global: &Global,
    prompt: bool,
    texts: &Texts,
) -> Result<(TokenSource, String), CliError> {
    let source = if prompt {
        let token = rpassword::prompt_password(texts.t("cli.login.prompt"))?;
        TokenSource::Literal(token)
    } else if let Some(token) = &global.token {
        TokenSource::Literal(token.clone())
    } else if let Some(path) = &global.token_file {
        TokenSource::File(path.clone())
    } else if let Some(command) = &global.token_cmd {
        TokenSource::Command(command.clone())
    } else if std::io::stdin().is_terminal() {
        let token = rpassword::prompt_password(texts.t("cli.login.prompt"))?;
        TokenSource::Literal(token)
    } else {
        let mut token = String::new();
        std::io::stdin().read_line(&mut token)?;
        TokenSource::Literal(token)
    };
    let token = source.read()?;
    Ok((source, token))
}

/// Whether `paapeos login` approves this device from another one: when
/// asked to, or in a terminal when no token is given and no prompt asked
/// for.
fn login_by_device(global: &Global, device: bool, prompt: bool) -> bool {
    let token_given =
        global.token.is_some() || global.token_file.is_some() || global.token_cmd.is_some();
    device || (!prompt && !token_given && std::io::stdin().is_terminal())
}

async fn login(
    global: &Global,
    settings: &Settings,
    prompt: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let url = settings
        .url
        .clone()
        .ok_or_else(|| CliError::Usage(ctx.t("cli.no_server")))?;
    let (source, token) = login_token(global, prompt, ctx.texts)?;
    let with_it = Settings {
        token: Some(TokenSource::Literal(token.clone())),
        ..settings.clone()
    };
    let client = client(&with_it, ctx.texts)?;
    approval::fits(&client).await?;
    let me = match client.whoami().await {
        Ok(me) if me.signed_in => me,
        Ok(_) | Err(ClientError::Unauthorized(_)) => {
            return Err(CliError::NotRecognised(ctx.t("cli.login.not_recognised")))
        }
        Err(error) => return Err(error.into()),
    };
    let warning = end_saved_credential(settings, ctx.texts).await;
    config::update_file(&settings.path, |table| {
        remember_server(table, &url, settings.ca_cert.as_deref());
        for key in ["token", "token_file", "token_cmd"] {
            table.remove(key);
        }
        match &source {
            TokenSource::Literal(_) => {
                table.insert("token".into(), token.clone().into());
            }
            TokenSource::File(path) => {
                table.insert("token_file".into(), path.display().to_string().into());
            }
            TokenSource::Command(command) => {
                table.insert("token_cmd".into(), command.clone().into());
            }
        }
    })?;
    let name = me.name.clone().unwrap_or_default();
    let role = me.role.clone().unwrap_or_default();
    let shown = ctx.t(&format!("role.{role}"));
    let path = settings.path.display().to_string();
    if ctx.json {
        ctx.json_value(&json!({ "saved": path, "name": name, "role": role, "warning": warning }))
    } else {
        let text = ctx.texts.fill(
            "cli.login.saved",
            &[("name", &name), ("role", &shown), ("path", &path)],
        );
        let mut lines = vec![Line::of(format!("● {}", clean(&text)), Role::Good)];
        lines.extend(warning.map(|warning| Line::of(clean(&warning), Role::Bad)));
        ctx.lines(&lines)
    }
}

/// The id of the session a device credential stands for: a credential a
/// server handed to this device when a person approved it from another
/// one, `paapeos_device_<id>_<secret>`. `None` for an API token.
fn device_session(token: &str) -> Option<&str> {
    let (id, secret) = token
        .trim()
        .strip_prefix("paapeos_device_")?
        .split_once('_')?;
    let valid = id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit());
    (valid && !secret.is_empty()).then_some(id)
}

/// Revokes on the server the device credential saved in the configuration
/// file, when it holds one, before it is removed or replaced: a copy of
/// the file (a backup, another account on the machine) must not keep
/// working. Returns a warning when it could not be revoked; a credential
/// the server no longer knows needs nothing.
async fn end_saved_credential(settings: &Settings, texts: &Texts) -> Option<String> {
    let file = config::UserConfig::load(&settings.path).ok()?;
    let saved = file.token?;
    let id = device_session(&saved)?.to_string();
    let url = file.url.or_else(|| settings.url.clone())?;
    let with_it = Settings {
        url: Some(url),
        token: Some(TokenSource::Literal(saved)),
        ..settings.clone()
    };
    let revoked = match client(&with_it, texts) {
        Ok(client) => client.revoke_session(&id).await.map_err(CliError::Client),
        Err(error) => Err(error),
    };
    match revoked {
        Ok(event) if event.outcome == AuditOutcome::Succeeded => None,
        Err(CliError::Client(ClientError::Unauthorized(_) | ClientError::NotFound(_))) => None,
        _ => Some(texts.fill("cli.logout.not_revoked", &[("device", &device_name())])),
    }
}

/// How this device names itself when it asks to sign in: the program and
/// the system, and the machine's name when the environment gives one.
fn device_name() -> String {
    let host = ["HOSTNAME", "COMPUTERNAME"]
        .iter()
        .find_map(|key| std::env::var(key).ok())
        .filter(|host| !host.trim().is_empty());
    match host {
        Some(host) => format!("paapeos · {} ({})", host.trim(), std::env::consts::OS),
        None => format!("paapeos · {}", std::env::consts::OS),
    }
}

/// What `paapeos login` shows while a person approves this device: the code
/// and where to give it, the link that holds both, and the digits whoever
/// approves compares, which a server older than they are does not send.
fn device_lines(asked: &paapeos_core::session::DeviceAuthorization, texts: &Texts) -> Vec<Line> {
    let say =
        |key: &str, values: &[(&str, &str)], role| Line::of(clean(&texts.fill(key, values)), role);
    let minutes = asked.expires_in.div_ceil(60).to_string();
    let mut lines = vec![
        say(
            "cli.login.device_open",
            &[("uri", &asked.verification_uri), ("code", &asked.user_code)],
            Role::Strong,
        ),
        say(
            "cli.login.device_link",
            &[("link", &asked.verification_uri_complete)],
            Role::Muted,
        ),
    ];
    if let Some(code) = asked.verification() {
        lines.push(say(
            "cli.login.device_verify",
            &[("code", &code)],
            Role::Strong,
        ));
    }
    lines.push(say(
        "cli.login.device_waiting",
        &[("minutes", &minutes)],
        Role::Muted,
    ));
    lines
}

/// `paapeos login` without a token: asks the server for a code, shows it
/// with the link to approve it, waits for a person to approve it on a
/// device where they are signed in, and saves the credential this device
/// gets in the configuration file (mode 600).
async fn device_login(settings: &Settings, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let url = settings
        .url
        .clone()
        .ok_or_else(|| CliError::Usage(ctx.t("cli.no_server")))?;
    let anonymous = Settings {
        token: None,
        ..settings.clone()
    };
    let client = client(&anonymous, ctx.texts)?;
    // The credential comes back the same way.
    warn_in_clear(client.base(), ctx.texts);
    let asked = approval::ask(&client, &device_name()).await?;
    let lines = device_lines(&asked, ctx.texts);
    if ctx.json {
        // The answer on standard output stays one JSON document; people
        // read the code on the standard error.
        eprintln!("{}", ctx.paint.lines(&lines));
    } else {
        ctx.lines(&lines)?;
    }
    let waited = approval::wait(
        &client,
        &asked.device_code,
        asked.interval,
        asked.expires_in,
        tokio::time::sleep,
    );
    let credential = waited.await.map_err(|error| match error {
        SignInError::Denied => CliError::NotDone(ctx.t("cli.login.device_denied")),
        SignInError::Mismatch => CliError::NotDone(ctx.t("end.mismatch")),
        SignInError::Expired => CliError::NotDone(ctx.t("cli.login.device_expired")),
        SignInError::Client(error) => CliError::Client(error),
        other => CliError::NotDone(other.to_string()),
    })?;
    keep_credential(settings, &url, &credential, ctx).await
}

/// `paapeos login --user NAME`: signs in with the user's password, and
/// saves the credential this device gets as [`device_login`] does. The
/// password itself is written nowhere.
async fn password_login(
    settings: &Settings,
    user: &str,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let url = settings
        .url
        .clone()
        .ok_or_else(|| CliError::Usage(ctx.t("cli.no_server")))?;
    let anonymous = Settings {
        token: None,
        ..settings.clone()
    };
    let client = client(&anonymous, ctx.texts)?;
    warn_in_clear(client.base(), ctx.texts);
    if !client.compatibility().await?.has(feature::PASSWORD) {
        return Err(CliError::NotDone(ctx.t("cli.login.no_password")));
    }
    let password = if std::io::stdin().is_terminal() {
        rpassword::prompt_password(ctx.t("cli.login.password"))?
    } else {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        line.trim_end_matches(['\r', '\n']).to_string()
    };
    let ask = PasswordSignIn {
        name: user.to_string(),
        password,
        device: device_name(),
    };
    let mut answer = client.sign_in_with_password(&ask).await?;
    // A user with a second factor (ADR 90) types a code too: again after a
    // wrong one, at a terminal, for as long as the server takes another.
    let mut ticket = None;
    let credential = loop {
        let refused = match answer {
            PasswordAnswer::SignedIn(credential) => break credential,
            PasswordAnswer::Refused(refused) => refused,
        };
        let again = refused.error == PasswordRefusal::WrongCode && std::io::stdin().is_terminal();
        if refused.error == PasswordRefusal::SecondFactor {
            ticket = refused.ticket;
        } else if again {
            eprintln!("{}", ctx.t("cli.login.wrong_code"));
        } else {
            return Err(match refused.error {
                PasswordRefusal::WrongPassword => {
                    CliError::NotRecognised(ctx.t("auth.wrong_password"))
                }
                PasswordRefusal::TooManyAttempts => {
                    let wait = refused.retry_after.unwrap_or(60).div_ceil(60).max(1);
                    let wait = format!("{wait} min");
                    let text = ctx.texts.fill("auth.too_many_attempts", &[("wait", &wait)]);
                    CliError::NotDone(text)
                }
                PasswordRefusal::WrongCode => {
                    CliError::NotRecognised(ctx.t("cli.login.wrong_code"))
                }
                PasswordRefusal::SignInOver => CliError::NotRecognised(ctx.t("cli.login.over")),
                _ => CliError::NotDone(clean(&refused.error_description)),
            });
        }
        let code = CodeSignIn {
            ticket: ticket.clone().unwrap_or_default(),
            code: typed_code(ctx)?,
        };
        answer = client.sign_in_with_code(&code).await?;
    };
    keep_credential(settings, &url, &credential, ctx).await
}

/// The code of a second factor: typed at a terminal, or the next line of the
/// input. It is good once and for a minute, so what is typed is shown.
fn typed_code(ctx: &Ctx<'_>) -> Result<String, CliError> {
    if std::io::stdin().is_terminal() {
        eprint!("{}", ctx.t("cli.login.code"));
        std::io::stderr().flush()?;
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// Saves the credential this device got in the configuration file (mode
/// 600), in the place of the one it had, which is ended.
async fn keep_credential(
    settings: &Settings,
    url: &str,
    credential: &DeviceCredential,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    let warning = end_saved_credential(settings, ctx.texts).await;
    config::update_file(&settings.path, |table| {
        remember_server(table, url, settings.ca_cert.as_deref());
        for key in ["token", "token_file", "token_cmd"] {
            table.remove(key);
        }
        table.insert("token".into(), credential.access_token.clone().into());
    })?;
    let path = settings.path.display().to_string();
    let role = credential.role.slug();
    let shown = ctx.t(&format!("role.{role}"));
    if ctx.json {
        ctx.json_value(&json!({
            "saved": path,
            "name": credential.name,
            "role": role,
            "session": credential.session,
            "warning": warning,
        }))
    } else {
        let text = ctx.texts.fill(
            "cli.login.device_saved",
            &[
                ("name", &credential.name),
                ("role", &shown),
                ("path", &path),
            ],
        );
        let mut lines = vec![Line::of(format!("● {}", clean(&text)), Role::Good)];
        lines.extend(warning.map(|warning| Line::of(clean(&warning), Role::Bad)));
        ctx.lines(&lines)
    }
}

/// What a waiting device is, as `paapeos devices approve` shows it before
/// asking: its code, kind, name, address and when it asked.
pub(crate) fn describe_asking(
    asking: &paapeos_core::session::DeviceAsking,
    ctx: &Ctx<'_>,
) -> String {
    let unknown = ctx.t("cli.devices.unknown");
    let or_unknown = |text: &str| {
        if text.trim().is_empty() {
            unknown.clone()
        } else {
            clean(text)
        }
    };
    let kind = match asking.kind {
        SessionKind::Device => ctx.t("cli.devices.kind_program"),
        _ => ctx.t("cli.devices.kind_browser"),
    };
    ctx.texts.fill(
        "cli.devices.asking",
        &[
            ("code", &clean(&asking.user_code)),
            ("kind", &kind),
            ("device", &or_unknown(&asking.device)),
            ("from", &or_unknown(&asking.from)),
            ("when", &clean(&asking.requested_at)),
        ],
    )
}

/// An invitation just made: what the text `heading` says of it, its link
/// and its QR code; `name` is whom or what it is for.
pub(crate) fn show_invitation(
    invitation: &DeviceInvitation,
    heading: &str,
    name: &str,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    if ctx.json {
        return ctx.json_value(&json!(invitation));
    }
    let heading = ctx.texts.fill(
        heading,
        &[
            ("id", &clean(&invitation.id)),
            ("name", &clean(name)),
            ("seconds", &invitation.expires_in.to_string()),
        ],
    );
    let qr = crate::qr::terminal(&invitation.url, ctx.paint.color)?;
    ctx.write(&format!("{heading}\n{}\n{qr}", clean(&invitation.url)))
}

/// The sessions not used for seven days, except the one that asks.
fn idle_ids(sessions: &[SessionInfo], now: u64) -> Vec<&str> {
    sessions
        .iter()
        .filter(|session| !session.current)
        .filter(|session| time::unix(&session.last_used_at).is_some_and(|at| left_behind(at, now)))
        .map(|session| session.id.as_str())
        .collect()
}

/// The sessions of one person and device as a row, with each session's id.
fn session_rows(ctx: &Ctx<'_>, groups: &[SessionGroup]) -> Vec<Vec<Cell>> {
    groups
        .iter()
        .filter_map(|group| {
            let lead = group.sessions.first()?;
            let title = group.device_title();
            let mut device = if title.trim().is_empty() {
                ctx.t("sessions.unknown_device")
            } else {
                clean(&title)
            };
            let mut tags = Vec::new();
            if group.current {
                tags.push(ctx.t("sessions.this_device"));
            }
            if group.kind() == SessionKind::Device {
                tags.push(ctx.t("sessions.program"));
            }
            if group.remembered() {
                tags.push(ctx.t("cli.remembered"));
            }
            if group.signed_out() {
                tags.push(ctx.t("out.title"));
            }
            if !tags.is_empty() {
                device = format!("{device} ({})", tags.join(", "));
            }
            if group.len() > 1 {
                let count = ctx.texts.count("sessions.accesses", group.len() as u64);
                device = format!("{device} · {count}");
            }
            // What of their own a program's approver let it read (ADR 52).
            if !lead.reads.is_empty() {
                let what: Vec<String> = lead
                    .reads
                    .iter()
                    .map(|own| ctx.t(&format!("own.{}", own.slug())))
                    .collect();
                let reads = ctx
                    .t("sessions.reads")
                    .replace("{person}", paapeos_core::credentials::holder(&lead.name))
                    .replace("{what}", &what.join(", "));
                device = format!("{device} · {reads}");
            }
            let ids = group
                .sessions
                .iter()
                .map(|session| clean(&session.id))
                .collect::<Vec<_>>()
                .join(", ");
            Some(vec![
                Cell::code(ids),
                Cell::text(device),
                Cell::text(format!(
                    "{} · {}",
                    clean(group.name()),
                    ctx.t(&format!("role.{}", lead.role.slug()))
                )),
                Cell::code(&group.last_used_at),
                Cell::code(&group.expires_at),
            ])
        })
        .collect()
}

/// `paapeos devices list`.
async fn sessions(client: &Client, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    if ctx.json {
        let value = client.get_json("api/v1/sessions").await?;
        return ctx.json_value(&value);
    }
    let list = client.sessions().await?;
    if let Some(notice) = section_notice(ctx, "cli.sessions", &list.sessions) {
        return ctx.blocks(&[notice]);
    }
    let persistent = list.persistent;
    let sessions = list.sessions.ready().cloned().unwrap_or_default();
    let groups = if list.groups.is_empty() {
        group_sessions(&sessions)
    } else {
        list.groups
    };
    let rows = session_rows(ctx, &groups);
    let block = table(
        ctx,
        "cli.sessions",
        &[
            ("cli.col.id", false),
            ("cli.col.device", false),
            ("cli.col.name", false),
            ("cli.col.last_used", false),
            ("cli.col.expires", false),
        ],
        rows,
    );
    let mut blocks = vec![empty_or(ctx, block, groups.is_empty())];
    let idle = idle_ids(&sessions, time::now_unix()).len();
    if idle > 0 {
        blocks.push(Block::Notice {
            title: ctx.t("cli.sessions"),
            tone: Tone::Empty,
            text: ctx
                .texts
                .fill("cli.sessions.idle", &[("count", &idle.to_string())]),
            detail: None,
            code: None,
        });
    }
    if !persistent {
        blocks.push(Block::Notice {
            title: ctx.t("cli.sessions"),
            tone: Tone::Empty,
            text: ctx.t("cli.sessions.memory"),
            detail: None,
            code: None,
        });
    }
    ctx.blocks(&blocks)
}

/// `paapeos devices revoke-idle`.
async fn revoke_idle(client: &Client, yes: bool, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let list = client.sessions().await?;
    if let Some(notice) = section_notice(ctx, "cli.sessions", &list.sessions) {
        return ctx.blocks(&[notice]);
    }
    let sessions = list.sessions.ready().cloned().unwrap_or_default();
    let ids: Vec<String> = idle_ids(&sessions, time::now_unix())
        .into_iter()
        .map(str::to_string)
        .collect();
    if ids.is_empty() {
        if ctx.json {
            return ctx.json_value(&json!({ "revoked": [], "count": 0 }));
        }
        return ctx.lines(&[Line::of(
            ctx.t("cli.sessions.revoke_idle_none"),
            Role::Muted,
        )]);
    }
    let count = ids.len();
    if !yes {
        if !std::io::stdin().is_terminal() {
            return Err(CliError::Usage(ctx.t("cli.sessions.needs_tty")));
        }
        let question = format!(
            "{} {} [y/N] ",
            ctx.texts.count("sessions.revoke_idle_ask", count as u64),
            ctx.t("sessions.revoke_idle_hint")
        );
        if !confirm(&question)? {
            return Err(CliError::Cancelled(ctx.t("cli.cancelled")));
        }
    }
    let mut revoked = Vec::with_capacity(ids.len());
    for id in ids {
        let event = client.revoke_session(id.as_str()).await?;
        if event.outcome != AuditOutcome::Succeeded {
            return Err(CliError::NotDone(format!(
                "the revocation {}: {id}",
                event.outcome.slug()
            )));
        }
        revoked.push(id);
    }
    if ctx.json {
        return ctx.json_value(&json!({ "revoked": revoked, "count": revoked.len() }));
    }
    let done = ctx.texts.fill(
        "cli.sessions.revoke_idle_done",
        &[("count", &revoked.len().to_string())],
    );
    ctx.lines(&[Line::of(done, Role::Good)])
}

/// `paapeos agents new|list|revoke`: credentials of programs (ADR 22).
pub(crate) async fn agents(
    client: &Client,
    command: &crate::args::AgentsCommand,
    ctx: &mut Ctx<'_>,
) -> Result<(), CliError> {
    use crate::args::AgentsCommand;
    match command {
        AgentsCommand::New {
            name,
            kind,
            role,
            expires_in_days,
            reads,
            reason,
        } => {
            let client = client.clone().with_reason(reason.as_deref().unwrap_or(""));
            let request = paapeos_core::credentials::NewCredential {
                name: name.clone(),
                kind: *kind,
                role: *role,
                expires_in_days: *expires_in_days,
                reads: reads.clone(),
            };
            let issued = client.issue_credential(&request).await?;
            if ctx.json {
                return ctx.json_value(&serde_json::to_value(&issued).unwrap_or(Value::Null));
            }
            let info = &issued.credential;
            let text = ctx.texts.fill(
                "cli.agents.issued",
                &[
                    ("name", &info.name),
                    ("kind", info.kind.slug()),
                    ("role", info.role.slug()),
                    ("id", &info.id),
                ],
            );
            ctx.lines(&[Line::of(format!("● {}", clean(&text)), Role::Good)])?;
            ctx.write(&ctx.t("cli.agents.once"))?;
            // The token alone on its line, to copy or pipe.
            ctx.write(&issued.token)
        }
        AgentsCommand::List => {
            let all = client.credentials().await?;
            if ctx.json {
                return ctx.json_value(&json!({ "credentials": all }));
            }
            let never = ctx.t("credentials.never");
            let rows = all
                .iter()
                .map(|info| {
                    vec![
                        Cell::code(&info.id),
                        Cell::text(format!(
                            "{} · {}",
                            info.name,
                            ctx.t(&format!("role.{}", info.role.slug()))
                        )),
                        Cell::text(ctx.t(&format!("kind.{}", info.kind.slug()))),
                        Cell::text(&info.owner),
                        Cell::code(info.expires_at.as_deref().unwrap_or(&never)),
                        Cell::code(info.last_used_at.as_deref().unwrap_or(&never)),
                    ]
                })
                .collect();
            let block = table(
                ctx,
                "cli.agents",
                &[
                    ("cli.col.id", false),
                    ("credentials.name", false),
                    ("credentials.kind", false),
                    ("credentials.owner", false),
                    ("sessions.expires", false),
                    ("settings.last_used", false),
                ],
                rows,
            );
            let block = empty_or(ctx, block, all.is_empty());
            ctx.blocks(&[block])
        }
        AgentsCommand::Revoke { id, reason } => {
            let client = client.clone().with_reason(reason.as_deref().unwrap_or(""));
            let event = client.revoke_credential(id).await?;
            if ctx.json {
                ctx.json_value(&serde_json::to_value(&event).unwrap_or(Value::Null))?;
            } else {
                let text = ctx.texts.fill("cli.agents.revoked", &[("id", id)]);
                let role = if event.outcome == AuditOutcome::Succeeded {
                    Role::Good
                } else {
                    Role::Bad
                };
                ctx.lines(&[Line::of(format!("● {}", clean(&text)), role)])?;
            }
            if event.outcome != AuditOutcome::Succeeded {
                return Err(CliError::NotDone(format!(
                    "the revocation {}",
                    event.outcome.slug()
                )));
            }
            Ok(())
        }
    }
}

/// `paapeos devices revoke <id>`.
async fn revoke_session(client: &Client, id: &str, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let event = client.revoke_session(id).await?;
    if ctx.json {
        ctx.json_value(&serde_json::to_value(&event).unwrap_or(Value::Null))?;
    } else {
        let text = ctx.texts.fill("cli.sessions.revoked", &[("id", id)]);
        let role = if event.outcome == AuditOutcome::Succeeded {
            Role::Good
        } else {
            Role::Bad
        };
        ctx.lines(&[Line::of(format!("● {}", clean(&text)), role)])?;
    }
    if event.outcome != AuditOutcome::Succeeded {
        return Err(CliError::NotDone(format!(
            "the revocation {}",
            event.outcome.slug()
        )));
    }
    Ok(())
}

/// `paapeos logout`: revokes the device credential saved in the file on
/// the server, when the file holds one, then removes the token from the
/// file. The file is cleaned even when the server cannot be reached; the
/// warning says so.
async fn logout(settings: &Settings, ctx: &mut Ctx<'_>) -> Result<(), CliError> {
    let warning = end_saved_credential(settings, ctx.texts).await;
    config::update_file(&settings.path, |table| {
        for key in ["token", "token_file", "token_cmd"] {
            table.remove(key);
        }
    })?;
    let path = settings.path.display().to_string();
    if ctx.json {
        ctx.json_value(&json!({ "removed_from": path, "warning": warning }))
    } else {
        let text = ctx.texts.fill("cli.logout.done", &[("path", &path)]);
        ctx.write(&text)?;
        match warning {
            Some(warning) => ctx.lines(&[Line::of(clean(&warning), Role::Bad)]),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approving_from_the_terminal_shows_what_asks() {
        let texts = Texts::new(crate::Lang::En);
        let mut out = Vec::new();
        let ctx = Ctx {
            texts: &texts,
            paint: Paint { color: false },
            json: false,
            out: &mut out,
        };
        let mut asking = paapeos_core::session::DeviceAsking {
            user_code: "BCDF-GHJK".to_string(),
            kind: SessionKind::Device,
            device: "paapeos 0.13 · linux".to_string(),
            from: "192.0.2.10".to_string(),
            requested_at: "2026-01-02T03:04:05Z".to_string(),
            expires_at: "2026-01-02T03:14:05Z".to_string(),
        };
        let shown = describe_asking(&asking, &ctx);
        for part in [
            "BCDF-GHJK",
            "a program",
            "paapeos 0.13 · linux",
            "192.0.2.10",
            "2026-01-02T03:04:05Z",
        ] {
            assert!(shown.contains(part), "{part} in {shown}");
        }
        asking.kind = SessionKind::Browser;
        asking.device = String::new();
        asking.from = "\u{1b}[2J".to_string();
        let shown = describe_asking(&asking, &ctx);
        assert!(shown.contains("a browser") && shown.contains("unknown"));
        assert!(
            !shown.contains('\u{1b}'),
            "no terminal escapes from the server"
        );
    }

    #[test]
    fn signing_in_shows_the_verification_code_when_the_server_sends_one() {
        let mut asked: paapeos_core::session::DeviceAuthorization = serde_json::from_value(json!({
            "device_code": "secret", "user_code": "BCDF-GHJK",
            "verification_uri": "https://paapeos.example.org/device",
            "verification_uri_complete": "https://paapeos.example.org/device?code=BCDF-GHJK",
            "expires_in": 300, "interval": 5
        }))
        .unwrap();
        let shown =
            |asked: &_, lang| Paint { color: false }.lines(&device_lines(asked, &Texts::new(lang)));
        let older = shown(&asked, crate::Lang::En);
        assert!(
            older.contains("BCDF-GHJK") && !older.contains("Verification"),
            "{older}"
        );
        asked.verification_code = Some("482913".into());
        for (lang, line) in [
            (crate::Lang::En, "Verification code: 482 913"),
            (crate::Lang::Pt, "Código de verificação: 482 913"),
            (crate::Lang::Es, "Código de verificación: 482 913"),
        ] {
            let text = shown(&asked, lang);
            assert!(text.contains(line) && text.contains("BCDF-GHJK"), "{text}");
            assert!(!text.contains("secret"), "{text}");
        }
        asked.verification_code = Some("\u{1b}[2J".into());
        assert!(!shown(&asked, crate::Lang::En).contains('\u{1b}'));
    }

    #[test]
    fn only_a_device_credential_names_a_session() {
        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            device_session(&format!("paapeos_device_{id}_{}", "a".repeat(64))),
            Some(id)
        );
        for not_one in [
            "paapeos_0123456789abcdef0123456789",
            "paapeos_device_short_secret",
            &format!("paapeos_device_{id}_"),
            &format!("paapeos_device_{id}"),
        ] {
            assert_eq!(device_session(not_one), None, "{not_one}");
        }
    }

    #[test]
    fn signing_in_keeps_the_authority_as_an_absolute_path() {
        let mut table = toml::Table::new();
        remember_server(&mut table, "https://paapeos.example.org", None);
        assert!(!table.contains_key("ca_cert"), "none was given");
        remember_server(
            &mut table,
            "https://paapeos.example.org",
            Some(Path::new("ca.pem")),
        );
        let saved = Path::new(table["ca_cert"].as_str().unwrap());
        assert!(saved.is_absolute(), "{}", saved.display());
        assert_eq!(saved, std::env::current_dir().unwrap().join("ca.pem"));
    }

    #[test]
    fn a_service_id_is_one_path_segment() {
        assert_eq!(escape_segment("a/b c"), "a%2Fb%20c");
        assert_eq!(escape_segment("node-1.lab"), "node-1.lab");
    }

    fn session(id: &str, current: bool, last_used_at: &str) -> SessionInfo {
        SessionInfo {
            id: id.into(),
            name: "ana".into(),
            role: paapeos_core::model::Role::Member,
            kind: SessionKind::Browser,
            device: "Chrome · Linux".into(),
            approved_from: None,
            reads: Vec::new(),
            remember: false,
            created_at: "2026-12-01T00:00:00Z".into(),
            last_used_at: last_used_at.into(),
            expires_at: "2027-01-08T00:00:00Z".into(),
            signed_out: false,
            never_approves: false,
            current,
        }
    }

    #[test]
    fn idle_sessions_skip_the_current_one_and_the_recent_ones() {
        let now = time::unix("2026-12-31T10:00:00Z").unwrap();
        let sessions = [
            session("old", false, "2026-12-20T10:00:00Z"),
            session("recent", false, "2026-12-30T10:00:00Z"),
            session("this", true, "2026-12-01T10:00:00Z"),
        ];
        assert_eq!(idle_ids(&sessions, now), vec!["old"]);
    }

    #[test]
    fn sessions_of_one_device_are_one_row_with_each_id() {
        let texts = Texts::new(crate::Lang::En);
        let mut out = Vec::new();
        let ctx = Ctx {
            texts: &texts,
            paint: Paint { color: false },
            json: false,
            out: &mut out,
        };
        let sessions = [
            session("one", true, "2026-12-31T09:00:00Z"),
            session("two", false, "2026-12-30T09:00:00Z"),
        ];
        let groups = group_sessions(&sessions);
        assert_eq!(groups.len(), 1);
        let rows = session_rows(&ctx, &groups);
        assert_eq!(rows.len(), 1);
        let Cell::Code { text } = &rows[0][0] else {
            panic!("an id cell");
        };
        assert!(text.contains("one") && text.contains("two"), "{text}");
    }
}
