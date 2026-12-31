//! The command line, as `clap` reads it.

use crate::pool::parse::{self, LabelChange};
use crate::tui::app::Tab;
use clap::{Args, Parser, Subcommand};
use clap_complete::Shell;
use paapeos_core::credentials::ActorKind;
use paapeos_core::model::Role as CoreRole;
use paapeos_core::model::{Module, WorkloadKind, WorkloadRef};
use paapeos_core::pool::{Arch, Digest, Input, MachineId, Os, TaskId};
use paapeos_core::presentation::i18n::Lang;
use std::ffi::OsString;
use std::path::PathBuf;

/// paapeos: the state of a home lab, from a paapeOS server, in a terminal.
///
/// Every command reads the server's JSON API. `--json` prints exactly what
/// the server sent, for scripts and agents; without it, the same screens as
/// the web interface are drawn as text.
#[derive(Debug, Parser)]
#[command(
    name = "paapeos",
    version,
    propagate_version = true,
    max_term_width = 100
)]
pub struct Cli {
    /// Options every command takes.
    #[command(flatten)]
    pub global: Global,
    /// What to do.
    #[command(subcommand)]
    pub command: Command,
}

impl Cli {
    /// Reads a command line.
    ///
    /// After `settings service`, `--url` and `--token-file` are the
    /// service's. Every command also takes the server's under those names, so
    /// they are read here as `--service-url` and `--service-token-file`:
    /// taken for the server's, the operator's credential would be sent to
    /// the service.
    ///
    /// # Errors
    ///
    /// When it is not a command line of `paapeos`; also for `--help` and
    /// `--version`, as clap does.
    pub fn read<I, T>(args: I) -> Result<Cli, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<OsString> + Clone,
    {
        let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
        let is_service = |read: &Result<Cli, clap::Error>| {
            matches!(
                read,
                Ok(Cli {
                    command: Command::Settings {
                        command: Some(SettingsCommand::Service { .. }),
                        ..
                    },
                    ..
                })
            )
        };
        let mut own = args.clone();
        for arg in own
            .iter_mut()
            .skip_while(|arg| *arg != "settings")
            .skip_while(|arg| *arg != "service")
        {
            let its = arg.to_str().and_then(|text| {
                ["url", "token-file"].iter().find_map(|name| {
                    let rest = text.strip_prefix("--")?.strip_prefix(name)?;
                    (rest.is_empty() || rest.starts_with('='))
                        .then(|| format!("--service-{name}{rest}"))
                })
            });
            if let Some(its) = its {
                *arg = its.into();
            }
        }
        let as_service = Cli::try_parse_from(own);
        if is_service(&as_service) {
            return as_service;
        }
        // Another command, whose words may say `settings` and `service` too.
        // An error in a `settings service` is told as that command's.
        let plain = Cli::try_parse_from(args);
        if is_service(&plain) {
            as_service
        } else {
            plain
        }
    }
}

/// Options every command takes. Each also has an environment variable, and
/// most a key in the configuration file; the command line wins.
#[derive(Debug, Clone, Args)]
pub struct Global {
    /// The server's address, such as `https://paapeos.homelab.example`.
    #[arg(long, global = true, env = "PAAPEOS_URL", value_name = "URL")]
    pub url: Option<String>,
    /// An API token. Prefer `--token-file`, `--token-cmd` or `paapeos login`:
    /// a token on the command line shows in the process list.
    #[arg(
        long,
        global = true,
        env = "PAAPEOS_TOKEN",
        hide_env_values = true,
        value_name = "TOKEN"
    )]
    pub token: Option<String>,
    /// A file whose first line is the API token.
    #[arg(long, global = true, env = "PAAPEOS_TOKEN_FILE", value_name = "PATH")]
    pub token_file: Option<PathBuf>,
    /// A command that prints the API token, such as a password manager's
    /// command line. Run by the system shell.
    #[arg(long, global = true, env = "PAAPEOS_TOKEN_CMD", value_name = "COMMAND")]
    pub token_cmd: Option<String>,
    /// The configuration file [default: config.toml in the user's
    /// configuration directory, under paapeos/].
    #[arg(long, global = true, env = "PAAPEOS_CONFIG", value_name = "PATH")]
    pub config: Option<PathBuf>,
    /// An extra certificate authority (PEM) to trust, such as an internal CA.
    #[arg(long, global = true, env = "PAAPEOS_CA_CERT", value_name = "PATH")]
    pub ca_cert: Option<PathBuf>,
    /// Time limit for each request, in seconds [default: 10].
    #[arg(long, global = true, env = "PAAPEOS_TIMEOUT", value_name = "SECONDS")]
    pub timeout: Option<u64>,
    /// Print the server's JSON instead of text.
    #[arg(long, global = true)]
    pub json: bool,
    /// The language of text and screens: en, es or pt [default: from the
    /// configuration, then LANG, then en].
    #[arg(long, global = true, env = "PAAPEOS_LANG", value_parser = parse_lang, value_name = "LANG")]
    pub lang: Option<Lang>,
    /// No colours. Also when `NO_COLOR` is set, `TERM` is `dumb` or the
    /// output is not a terminal.
    #[arg(long, global = true)]
    pub no_color: bool,
    /// When a command fails, also say what the machine said about it.
    #[arg(long, global = true)]
    pub verbose: bool,
    /// Where reports of failures wait to be sent [default: paapeos/ in the
    /// user's state directory].
    #[arg(long, global = true, env = "PAAPEOS_STATE_DIR", value_name = "PATH")]
    pub state_dir: Option<PathBuf>,
}

fn parse_lang(text: &str) -> Result<Lang, String> {
    Lang::parse(text).ok_or_else(|| format!("{text:?} is not one of en, es, pt"))
}

fn parse_code_tab(text: &str) -> Result<paapeos_core::shell::launcher::CodeTab, String> {
    use paapeos_core::shell::launcher::CodeTab;
    match text.trim().to_ascii_lowercase().as_str() {
        "projects" => Ok(CodeTab::Projects),
        "repositories" => Ok(CodeTab::Repositories),
        _ => Err(format!("{text:?} is not one of projects, repositories")),
    }
}

/// Every command.
#[derive(Debug, Clone, Subcommand)]
pub enum Command {
    /// Overall health and what needs attention (the overview).
    #[command(visible_alias = "overview")]
    Status,
    /// Every web app, with whether it answers.
    Apps,
    /// Requests of installed apps that wait for you.
    Requests,
    /// Machines, cluster nodes, workloads and scheduled jobs.
    #[command(name = "machines", alias = "infra")]
    Infra,
    /// Filesystems, pools, disks, claims and replicated volumes.
    Storage,
    /// Firing alerts and health checks.
    Monitoring,
    /// Media libraries, playback, downloads and requests.
    Media,
    /// Repositories on the code hosts, or one tab of them with a filter.
    Code {
        /// The tab to read: `projects` (the default) or `repositories`.
        #[arg(long, value_parser = parse_code_tab, value_name = "TAB")]
        tab: Option<paapeos_core::shell::launcher::CodeTab>,
        /// Only repositories whose name contains this text.
        #[arg(long, value_name = "TEXT")]
        filter: Option<String>,
    },
    /// Models served and published.
    Ml,
    /// Whether the password vault answers. Never secrets.
    Vault,
    /// AI agents and the workloads that run them; with a subcommand, the
    /// credentials of agents and other programs (ADR 22).
    Agents {
        /// What to do with credentials; nothing for the Agents module.
        #[command(subcommand)]
        command: Option<AgentsCommand>,
    },
    /// Every name as each DNS server resolves it, load balancers, ingresses.
    #[command(name = "addresses", alias = "dns")]
    Dns,
    /// Ports and network health checks, bandwidth per interface and speed tests.
    #[command(name = "network", alias = "networking")]
    Networking,
    /// The service map: every registered service and its health.
    #[command(name = "tools", alias = "services")]
    Services,
    /// Machines and devices as the owner declared them.
    Inventory,
    /// Discovered resources and declared or observed connections.
    Topology {
        /// Select a single layer of the lab graph.
        #[arg(long, value_parser = ["physical", "logical", "compute", "applications", "storage"])]
        view: Option<String>,
    },
    /// Kinds of service the server can talk to, with their options.
    Adapters,
    /// The Markdown document for agents: rules, then the live state.
    Context {
        /// Add the declared machines and the route catalog.
        #[arg(long)]
        full: bool,
    },
    /// Only the alerts firing now.
    Alerts,
    /// The audit log, newest first.
    Audit {
        /// How many events, at most.
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Only what this actor did, such as `phone/hermes`.
        #[arg(long)]
        actor: Option<String>,
        /// Only this action, such as `credential.create`.
        #[arg(long)]
        action: Option<String>,
        /// Only targets that contain this text.
        #[arg(long)]
        target: Option<String>,
        /// Only events at or after this RFC 3339 time, such as
        /// `2026-12-17T00:00:00Z`.
        #[arg(long)]
        since: Option<String>,
        /// Only this outcome: succeeded, refused, failed or requested.
        #[arg(long)]
        outcome: Option<String>,
    },
    /// One service's health samples, newest first.
    History {
        /// The service's id, as `paapeos tools` lists it.
        service: String,
        /// How many samples, at most.
        #[arg(long, default_value_t = 30)]
        limit: usize,
    },
    /// Who the server thinks you are.
    Whoami,
    /// List signed-in devices, approve a code or revoke a session.
    #[command(name = "devices", visible_alias = "sessions")]
    Sessions {
        /// What to do with them.
        #[command(subcommand)]
        action: Option<SessionsAction>,
    },
    /// Every route the server answers.
    Routes,
    /// The server's name and version.
    Version,
    /// The JSON Schema of the public JSON types (screens, events,
    /// sections, the error envelope), from the server.
    Schema,
    /// The reference pages, compiled into this program; no server needed.
    /// Without a page, list them.
    Docs {
        /// The page, such as `compatibility` or `app-manifest`.
        slug: Option<String>,
    },
    /// Whether the server is alive (its liveness probe, no token needed).
    Ping,
    /// Rolling restart of a workload. Asks first; operator token only; audited.
    Restart {
        /// `source/scope/kind/name`, such as `cluster/web/service/site`;
        /// `scope/kind/name` when one source can restart workloads.
        #[arg(value_parser = parse_target, value_name = "SOURCE/SCOPE/KIND/NAME")]
        target: Target,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Why a workload is, or is not, running: its instances, their reasons
    /// and its recent events; with `--logs`, its last lines (operator token
    /// only; audited). What the workload wrote is shown as data.
    Workload {
        /// `source/scope/name`, as `paapeos machines` lists it.
        #[arg(value_parser = parse_workload, value_name = "SOURCE/SCOPE/NAME")]
        workload: WorkloadRef,
        /// Also read its last lines.
        #[arg(long)]
        logs: bool,
        /// How many of the last lines (at most 1000; 200 by default).
        #[arg(long, requires = "logs")]
        tail: Option<usize>,
    },
    /// Call one MCP tool, for agents that cannot speak MCP. Without a tool,
    /// list the tools and what they take.
    Call {
        /// The tool's name, such as `infra` or `restart_workload`.
        tool: Option<String>,
        /// Its arguments as a JSON object, such as
        /// '{"namespace":"web","kind":"Deployment","name":"site"}'.
        arguments: Option<String>,
    },
    /// Save the server address and a credential in the configuration file.
    ///
    /// With `--user`, it asks for that user's password, and for the code of
    /// their authenticator app when they use two-step verification. Otherwise,
    /// in a terminal with no token given, this device is approved from another
    /// one where you are signed in: it shows a code and a link, and waits
    /// (`--device` does so anywhere). A token from `--token`,
    /// `PAAPEOS_TOKEN`, `--token-file` or standard input is used as before,
    /// and `--prompt` asks for one. With `--token-cmd`, the command is saved
    /// instead of the token. It is checked against the server before
    /// anything is written.
    Login {
        /// Sign in as this user, with their password: asked for at a hidden
        /// prompt, or the first line of the standard input; the next line is
        /// the code, where one is asked.
        #[arg(long, value_name = "NAME", conflicts_with_all = ["device", "prompt"])]
        user: Option<String>,
        /// Approve this device from another one where you are signed in,
        /// even when a token is given or nobody is at a terminal.
        #[arg(long, conflicts_with = "prompt")]
        device: bool,
        /// Ask for an API token at a hidden prompt.
        #[arg(long)]
        prompt: bool,
    },
    /// Remove the token from the configuration file.
    Logout,
    /// One module's screen, drawn as text (or its blocks with `--json`).
    Ui {
        /// overview, apps, media, code, agents, machines, pool, storage,
        /// addresses, network, security, alerts, ml, vault or tools.
        #[arg(value_parser = parse_module, value_name = "MODULE")]
        module: Module,
    },
    /// The machine pool: machines, their load, joining a new one. Alone,
    /// what the pool does now: its machines and its newest tasks.
    Pool {
        /// What to do with the pool; nothing for the summary.
        #[command(subcommand)]
        command: Option<PoolCommand>,
    },
    /// Tasks of the machine pool: run one, follow it, cancel it.
    Tasks {
        /// What to do with tasks.
        #[command(subcommand)]
        command: TasksCommand,
    },
    /// Installed apps: list, install, update, remove, enable, disable,
    /// their widgets and actions.
    App {
        /// What to do with apps.
        #[command(subcommand)]
        command: AppCommand,
    },
    /// The sections of the navigation; with an id, its screen: what it
    /// shows first (finance...), then the apps placed in it.
    Sections {
        /// A section's id.
        id: Option<String>,
        /// With an id: what a personal section shows, as JSON.
        #[arg(long, requires = "id")]
        data: bool,
    },
    /// The event log: what changed, newest last.
    Events {
        /// Only the events after this sequence number.
        #[arg(long, default_value_t = 0)]
        after: u64,
        /// How many, at most.
        #[arg(long, default_value_t = 100)]
        limit: usize,
        /// Keep printing events as they come.
        #[arg(long, short = 'f')]
        follow: bool,
    },
    /// Open a place a screen leads to (a card or a cell), as a phone or
    /// desktop app would, and draw its screen.
    Open {
        /// The place, as the screen's JSON carries it, such as
        /// `'{"kind": "task", "task": 7}'`.
        target: String,
    },
    /// Run a command a screen carries (a button or a form), as a phone or
    /// desktop app would: the command as JSON, the form's fields by name.
    Command {
        /// The command, as the screen's JSON carries it, such as
        /// `'{"action": "cancel_task", "task": 7}'`.
        command: String,
        /// A field of the form, as NAME=VALUE; repeat for each.
        #[arg(long = "field", value_name = "NAME=VALUE")]
        fields: Vec<String>,
    },
    /// The communications layer: channels, the outbox, and sending.
    Comms {
        /// What to do; nothing to show the channels.
        #[command(subcommand)]
        command: Option<CommsCommand>,
    },
    /// The game libraries: platforms, how many games, the newest ones. With
    /// a filter or a page, the games each library finds and where each is
    /// played.
    #[command(args_conflicts_with_subcommands = true)]
    Games {
        /// The gaming computers instead of the libraries.
        #[command(subcommand)]
        command: Option<GamesCommand>,
        /// Text the libraries search their names for.
        #[arg(long, value_name = "TEXT")]
        search: Option<String>,
        /// One platform, by its short name, such as `snes`.
        #[arg(long, value_name = "SLUG")]
        platform: Option<String>,
        /// Only the favourites of the account the library is read with.
        #[arg(long)]
        favourites: bool,
        /// Only what the library can play in a browser.
        #[arg(long)]
        playable: bool,
        /// How many games to skip.
        #[arg(long, value_name = "GAMES")]
        offset: Option<usize>,
        /// How many games to list, at most 60.
        #[arg(long, value_name = "GAMES")]
        limit: Option<usize>,
    },
    /// Packages and images (ADR 91): the repositories, how much room they
    /// take, what takes it, and the lines a device uses one with.
    Packages {
        /// What to do; nothing to list the repositories.
        #[command(subcommand)]
        command: Option<PackagesCommand>,
    },
    /// How the work on your repositories is going (ADR 37): what waits
    /// for you, then one line per project. Read from the code hosts.
    Projects {
        /// What to do; nothing to list the projects.
        #[command(subcommand)]
        command: Option<ProjectsCommand>,
    },
    /// Your own study decks: what is due, adding cards, and reviewing them
    /// with spaced repetition (SM-2).
    Study {
        /// What to do; nothing to list your decks.
        #[command(subcommand)]
        command: Option<StudyCommand>,
    },
    /// Updates of the lab (ADR 34): what is old or vulnerable, when it is
    /// fixed, and the actions (operators; audited).
    Updates {
        /// What to do; nothing to show where updates stand.
        #[command(subcommand)]
        command: Option<UpdatesCommand>,
    },
    /// The smart home: its state, what needs attention, every device; or
    /// an action on one device (operators; audited).
    Home {
        /// What to do; nothing to show the home.
        #[command(subcommand)]
        command: Option<HomeCommand>,
    },
    /// Your own messages: what is unread, one conversation, marking read
    /// and replying. Nobody else's, whatever their role.
    Messages {
        /// What to do; nothing to list your conversations.
        #[command(subcommand)]
        command: Option<MessagesCommand>,
    },
    /// Your folders and the ones shared with you, read only (ADR 36):
    /// list, find by name, download. Nobody else's, whatever their role.
    Files {
        /// What to do; nothing to list your roots.
        #[command(subcommand)]
        command: Option<FilesCommand>,
    },
    /// The Studio: your photos, images, videos and game builds (ADR 29).
    /// Alone, what each part holds.
    Studio {
        /// Which part; nothing for the Studio's summary.
        #[command(subcommand)]
        command: Option<StudioCommand>,
    },
    /// The network services: a DNS filter in detail, its query log, and
    /// acting on it (operators; asks first).
    Net {
        /// What to do.
        #[command(subcommand)]
        command: NetCommand,
    },
    /// Who may reach each service, and the server's certificates (ADR 33):
    /// one service in detail, declare its reach, apply it (operators).
    /// Alone, what to look at.
    Security {
        /// What to do; nothing for what to look at.
        #[command(subcommand)]
        command: Option<SecurityCommand>,
    },
    /// Trust the server's certificate authority on this machine (Linux,
    /// macOS, Windows): status, install, remove. Installing and removing
    /// need an administrator.
    Trust {
        /// What to do.
        #[command(subcommand)]
        command: TrustCommand,
    },
    /// The settings changed from paapeOS over the configuration file
    /// (ADR 30): see them, change them (operators), go back. Alone, the
    /// values and where each comes from.
    Settings {
        /// What to do; nothing to show the values.
        #[command(subcommand)]
        command: Option<SettingsCommand>,
        /// Expect this settings version from `settings show`; a later
        /// version makes the server refuse the change as a conflict.
        /// Without it, read the current version just before acting.
        #[arg(long, global = true, value_name = "N")]
        version: Option<u64>,
    },
    /// The users of the server (ADR 44, 49): add, rename, set the role,
    /// choose what they see, let their devices in, link their accounts,
    /// remove; and the programs. Alone, the list.
    People {
        /// What to do; nothing to list the people.
        #[command(subcommand)]
        command: Option<PeopleCommand>,
        /// Expect this settings version from `settings show`; a later
        /// version makes the server refuse the change as a conflict.
        /// Without it, read the current version just before acting.
        #[arg(long, global = true, value_name = "N")]
        version: Option<u64>,
    },
    /// The action catalog: every action the server offers, run one, or
    /// follow what became of it. Alone, the list.
    Actions {
        /// What to do; nothing to list the actions.
        #[command(subcommand)]
        command: Option<ActionsCommand>,
    },
    /// Your notifications: the events of the topics you subscribed to.
    Notifications {
        /// What to do; nothing to list them.
        #[command(subcommand)]
        command: Option<NotificationsCommand>,
    },
    /// Reports of failures that wait on this computer: see what each one
    /// holds and send it to your own server. Nothing is sent before you say
    /// so.
    Report {
        /// A line of your own to go with it.
        #[arg(long, value_name = "TEXT")]
        note: Option<String>,
        /// Send without asking.
        #[arg(long)]
        yes: bool,
        /// Throw away what waits instead of sending it.
        #[arg(long, conflicts_with_all = ["yes", "note"])]
        discard: bool,
    },
    /// The interactive terminal interface.
    Tui {
        /// Seconds between refreshes of the open module [default: 15].
        #[arg(long, value_name = "SECONDS")]
        interval: Option<u64>,
        /// Let the mouse select modules and scroll.
        #[arg(long)]
        mouse: bool,
        /// The module to open first, or `pool`.
        #[arg(long, value_parser = parse_tab, value_name = "MODULE")]
        module: Option<Tab>,
    },
    /// Colour themes of the terminal interface, and of the shell when
    /// `paapeos shell` is installed. Alone, list them.
    Theme {
        /// What to do; nothing to list them.
        #[command(subcommand)]
        command: Option<ThemeCommand>,
    },
    /// Your own shell, modern: a prompt, keys, short names and the theme's
    /// colours, as settings. Alone, show them.
    Shell {
        /// What to do; nothing to show the settings.
        #[command(subcommand)]
        command: Option<ShellCommand>,
    },
    /// The television prototype (ADR 38): make the package a Samsung
    /// television installs.
    Tv {
        /// What to do.
        #[command(subcommand)]
        command: TvCommand,
    },
    /// Print a shell completion script.
    Completions {
        /// bash, zsh, fish, powershell or elvish.
        shell: Shell,
    },
    /// Write the manual pages, one per command, into a directory.
    Man {
        /// The directory; made when it does not exist.
        #[arg(value_name = "DIR")]
        dir: PathBuf,
    },
}

/// What `paapeos tv` does.
#[derive(Debug, Clone, Subcommand)]
pub enum TvCommand {
    /// Make the web package (`.wgt`) from the television module's files.
    /// It is not signed: sign it with the television owner's certificates
    /// before installing.
    Pack {
        /// The directory of the page, the manifest and the style sheet; the
        /// module file's own, or `crates/paapeos-tv/app`, when not given.
        #[arg(long, value_name = "DIR")]
        app: Option<PathBuf>,
        /// The module: `paapeos-tv-module-X.Y.Z.zip` of a release, or the
        /// directory wasm-bindgen wrote it into. Without it, the file of this
        /// version is downloaded, after asking, and checked.
        #[arg(long, value_name = "FILE|DIR")]
        module: Option<PathBuf>,
        /// Download the module without asking.
        #[arg(short, long, conflicts_with = "module")]
        yes: bool,
        /// The package to write.
        #[arg(long, value_name = "FILE", default_value = "paapeos-tv.wgt")]
        out: PathBuf,
        /// The paapeOS server the television asks, such as
        /// `https://paapeos.example.org`.
        #[arg(long, value_name = "URL")]
        server: Option<String>,
        /// One PEM root for this Tizen package's HTTPS server. Requires the TLS worker.
        #[arg(long, value_name = "FILE", requires = "server")]
        ca_certificate: Option<PathBuf>,
        /// A media address the diagnosis page asks the player to open.
        #[arg(long, value_name = "URL")]
        probe_media: Option<String>,
        /// The id of another application the diagnosis page tries to open.
        #[arg(long, value_name = "ID")]
        probe_app: Option<String>,
        /// The id of the application this television plays a gaming
        /// computer's stream with.
        #[arg(long, value_name = "ID")]
        stream_app: Option<String>,
        /// The language the application speaks (`en`, `es` or `pt`, also
        /// from `PAAPEOS_LANG`); the television's own when not given.
        #[arg(long = "lang", value_parser = parse_lang, value_name = "LANGUAGE")]
        lang: Option<Lang>,
        /// What the television is called, such as the room it is in: it asks
        /// for approval under this name, else under its model.
        #[arg(long, value_name = "NAME")]
        name: Option<String>,
        /// The package id, ten letters or digits; the manifest's own when
        /// not given.
        #[arg(long, value_name = "ID")]
        package_id: Option<String>,
    },
    /// Sign a web package with the owner's Tizen Studio certificate profile.
    Sign {
        /// The web package to sign.
        #[arg(value_name = "FILE")]
        package: PathBuf,
        /// The certificate profile already registered in Tizen Studio.
        #[arg(long, value_name = "NAME")]
        profile: String,
        /// The path to the Tizen Studio CLI, if it is not on PATH.
        #[arg(long, value_name = "FILE")]
        tizen: Option<PathBuf>,
    },
    /// Install a signed web package on an explicitly selected connected TV.
    Install {
        /// The signed web package to install.
        #[arg(value_name = "FILE")]
        package: PathBuf,
        /// The television's serial number as shown by `sdb devices`.
        #[arg(long, value_name = "SERIAL")]
        serial: String,
        /// The path to the Tizen Studio CLI, if it is not on PATH.
        #[arg(long, value_name = "FILE")]
        tizen: Option<PathBuf>,
    },
    /// Sign and install a web package using an existing `Apps2Samsung` setup.
    Deploy {
        /// The web package to sign and install.
        #[arg(value_name = "FILE")]
        package: PathBuf,
        /// The address of the Samsung television in developer mode.
        #[arg(long, value_name = "IP")]
        tv: std::net::IpAddr,
        /// The path to the `Apps2Samsung` CLI, if it is not on PATH.
        #[arg(long, value_name = "FILE")]
        apps2samsung: Option<PathBuf>,
        /// Use a registered Samsung partner-level distributor certificate.
        #[arg(long)]
        partner: bool,
        /// Use the Samsung certificate signer.
        #[arg(long)]
        samsung_cert: bool,
        /// Launch the application after installation.
        #[arg(long)]
        launch: bool,
    },
    /// Make the Android TV application (`.apk`) from the television
    /// module's files: the same page in a `WebView`, with a leanback
    /// launcher entry. Needs the Android SDK build tools and a JDK.
    /// Signed with the keystore given, or with a generated debug one.
    PackAndroid {
        /// The directory of the page and the style sheet; the module file's
        /// own, or `crates/paapeos-tv/app`, when not given.
        #[arg(long, value_name = "DIR")]
        app: Option<PathBuf>,
        /// The module: `paapeos-tv-module-X.Y.Z.zip` of a release, or the
        /// directory wasm-bindgen wrote it into. Without it, the file of this
        /// version is downloaded, after asking, and checked.
        #[arg(long, value_name = "FILE|DIR")]
        module: Option<PathBuf>,
        /// Download the module without asking.
        #[arg(short, long, conflicts_with = "module")]
        yes: bool,
        /// The directory of the host sources and the manifest template; the
        /// module file's own, or `crates/paapeos-tv/android`, when not given.
        #[arg(long, value_name = "DIR")]
        android: Option<PathBuf>,
        /// The package to write.
        #[arg(long, value_name = "FILE", default_value = "paapeos-tv.apk")]
        out: PathBuf,
        /// The paapeOS server the television asks, such as
        /// `https://paapeos.example.org`.
        #[arg(long, value_name = "URL")]
        server: Option<String>,
        /// A media address the diagnosis page asks the player to open.
        #[arg(long, value_name = "URL")]
        probe_media: Option<String>,
        /// The id of another application the diagnosis page tries to open.
        #[arg(long, value_name = "ID")]
        probe_app: Option<String>,
        /// The id of the application this television plays a gaming
        /// computer's stream with.
        #[arg(long, value_name = "ID")]
        stream_app: Option<String>,
        /// The language the application speaks (`en`, `es` or `pt`, also
        /// from `PAAPEOS_LANG`); the television's own when not given.
        #[arg(long = "lang", value_parser = parse_lang, value_name = "LANGUAGE")]
        lang: Option<Lang>,
        /// What the television is called, such as the room it is in: it asks
        /// for approval under this name, else under its model.
        #[arg(long, value_name = "NAME")]
        name: Option<String>,
        /// The application id, such as `org.paapeos.tv`.
        #[arg(long, value_name = "ID")]
        package_id: Option<String>,
        /// The Android SDK root; `ANDROID_HOME` when not given.
        #[arg(long, value_name = "DIR")]
        sdk: Option<PathBuf>,
        /// The keystore to sign with; a debug one is made when not given.
        /// Its password comes from `PAAPEOS_ANDROID_KEYSTORE_PASSWORD`.
        #[arg(long, value_name = "FILE")]
        keystore: Option<PathBuf>,
        /// The signing key's alias in the keystore.
        #[arg(long, value_name = "ALIAS")]
        key_alias: Option<String>,
        /// Leave the application unsigned, for a key kept elsewhere: nothing
        /// installs it like that.
        #[arg(long, conflicts_with_all = ["keystore", "key_alias"])]
        unsigned: bool,
    },
}

/// What `paapeos theme` does.
#[derive(Debug, Clone, Subcommand)]
pub enum ThemeCommand {
    /// Every theme, with its colours and the one in use.
    #[command(visible_alias = "ls")]
    List,
    /// Use a theme; `paapeos` is the look without one.
    Use {
        /// Its name, as the list shows it.
        name: String,
    },
    /// Add a theme from a repository on GitHub, the address of a
    /// `colors.toml`, or a file. Only colours are read from it.
    Add {
        /// Such as `https://github.com/someone/omarchy-ash-theme`.
        #[arg(value_name = "URL|FILE")]
        source: String,
        /// Its name here [default: from the address].
        #[arg(long)]
        name: Option<String>,
    },
    /// Remove a theme you added.
    Remove {
        /// Its name.
        name: String,
    },
}

/// A shell `paapeos shell` sets up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ShellKind {
    /// bash.
    Bash,
    /// zsh.
    Zsh,
}

/// What `paapeos shell` does.
#[derive(Debug, Clone, Subcommand)]
pub enum ShellCommand {
    /// The settings.
    Show,
    /// Turn it on: one block at the end of `.bashrc` or `.zshrc`.
    Install {
        /// The shell [default: yours].
        #[arg(value_enum)]
        shell: Option<ShellKind>,
    },
    /// Turn it off: take that block out, and nothing else.
    Uninstall {
        /// The shell [default: yours].
        #[arg(value_enum)]
        shell: Option<ShellKind>,
    },
    /// Change a setting: `prompt` (paapeos, starship, none), `tools`, `keys`
    /// or `palette` (on, off). New shells follow it.
    Set {
        /// The setting.
        key: String,
        /// Its value.
        value: String,
    },
    /// Give a command a short name; without a command, forget the name.
    Alias {
        /// The short name.
        name: String,
        /// The command, as one argument.
        command: Option<String>,
    },
    /// Print what the shell evaluates when it starts.
    Init {
        /// The shell.
        #[arg(value_enum)]
        shell: ShellKind,
    },
    /// Give the terminal the theme's colours.
    #[command(hide = true)]
    Paint {
        /// Give it its own back.
        #[arg(long)]
        restore: bool,
    },
}

/// What `paapeos agents` does with credentials of programs.
#[derive(Debug, Clone, Subcommand)]
pub enum AgentsCommand {
    /// Issue a credential for a program, with a name of its own in the
    /// audit log; prints its token once. Audited. An operator issues any; anyone
    /// else, at most eight, to an agent or a client of their own.
    New {
        /// The program's name: letters, digits, - _ .
        name: String,
        /// agent, client, machine or app.
        #[arg(long, default_value = "agent", value_parser = parse_kind)]
        kind: ActorKind,
        /// member, viewer or operator; at most your own role.
        #[arg(long, default_value = "viewer", value_parser = parse_person_role)]
        role: CoreRole,
        /// How many days it works; forever when absent.
        #[arg(long, value_name = "DAYS")]
        expires_in_days: Option<u64>,
        /// What it may read of your own things: messages, photos, study,
        /// files, apps (comma separated). Nothing when absent.
        #[arg(long, value_delimiter = ',', value_parser = parse_own)]
        reads: Vec<paapeos_core::people::Own>,
        /// Why, for the audit log.
        #[arg(long)]
        reason: Option<String>,
    },
    /// Every credential of a program: name, kind, role, who issued it,
    /// when it ends. Never a token. Only your own, unless you are an
    /// operator.
    #[command(visible_alias = "ls")]
    List,
    /// Revoke a credential: its next request is refused. Audited.
    Revoke {
        /// The credential's id, as `paapeos agents list` shows it.
        id: String,
        /// Why, for the audit log.
        #[arg(long)]
        reason: Option<String>,
    },
}

fn parse_kind(text: &str) -> Result<ActorKind, String> {
    ActorKind::parse(text)
        .filter(|kind| kind.for_programs())
        .ok_or_else(|| format!("{text:?} is not one of agent, client, machine, app"))
}

fn parse_own(text: &str) -> Result<paapeos_core::people::Own, String> {
    paapeos_core::people::Own::parse(text.trim())
        .ok_or_else(|| format!("{text:?} is not one of messages, photos, study, files, apps"))
}

fn parse_level(text: &str) -> Result<paapeos_core::access::Level, String> {
    paapeos_core::access::Level::parse(text.trim())
        .ok_or_else(|| format!("{text:?} is not one of none, discover, open, read, operate"))
}

fn parse_on_off(text: &str) -> Result<bool, String> {
    match text.trim() {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("{text:?} is not on or off")),
    }
}

fn parse_person_key(text: &str) -> Result<String, String> {
    if (1..=128).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_graphic()) {
        Ok(text.to_string())
    } else {
        Err("a key has 1 to 128 visible ASCII characters".into())
    }
}

fn parse_person_role(text: &str) -> Result<CoreRole, String> {
    match text.trim() {
        "member" => Ok(CoreRole::Member),
        "viewer" => Ok(CoreRole::Viewer),
        "operator" => Ok(CoreRole::Operator),
        _ => Err(format!("{text:?} is not one of member, viewer, operator")),
    }
}

/// What `paapeos devices` does.
#[derive(Debug, Clone, Subcommand)]
pub enum SessionsAction {
    /// Issue a single-use link and QR code with your operator token.
    Invite {
        /// Member, viewer or operator.
        #[arg(long, value_parser = parse_person_role)]
        role: CoreRole,
        /// Device label shown under Devices.
        #[arg(long)]
        name: String,
    },
    /// Approve a waiting device using your personal API token. Shows what
    /// asks (kind, name, address, when) and asks first.
    Approve {
        /// Short code shown on the waiting device.
        code: String,
        /// Member, viewer (default, capped at your role) or operator.
        #[arg(long, value_parser = parse_person_role)]
        role: Option<CoreRole>,
        /// Keep the browser signed in after it closes.
        #[arg(long)]
        remember: bool,
        /// Optional program name for the audit log.
        #[arg(long)]
        name: Option<String>,
        /// Do not show the request nor ask first (for programs).
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Every signed-in browser and device the token may see: all of them
    /// for an operator token, the token's own otherwise. Never a secret.
    List,
    /// Sign one browser or device out at its next request; the others stay
    /// signed in. Audited.
    Revoke {
        /// The session's id, as `paapeos devices list` shows it.
        id: String,
    },
    /// Sign out every session not used for seven days, keeping this one.
    /// Asks first. Audited.
    RevokeIdle {
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// What `paapeos pool` does.
#[derive(Debug, Clone, Subcommand)]
pub enum PoolCommand {
    /// Every machine of the pool: whether the server hears from it, its
    /// load, what is free for tasks.
    #[command(visible_alias = "ls")]
    Machines,
    /// One machine in full: runners and the limits they enforce, GPUs,
    /// labels, load.
    Show {
        /// The machine's id, as `paapeos pool machines` lists it.
        id: MachineId,
    },
    /// Create a single-use enrolment token and print the one command that
    /// joins a new machine (operator; audited).
    Enroll {
        /// How long the token is valid, such as 30m or 2h [default: the
        /// server's, one hour].
        #[arg(long, value_parser = parse::seconds, value_name = "DURATION")]
        ttl: Option<u64>,
        /// What it is for, for the audit log.
        #[arg(long)]
        note: Option<String>,
        /// The address the new machine reaches the server at [default: the
        /// one this command uses].
        #[arg(long, value_name = "URL")]
        server: Option<String>,
        /// Make it to enrol this machine again (it lost its credential, or a
        /// cluster node gets an agent): only that machine may use it.
        #[arg(long, value_name = "ID")]
        machine: Option<MachineId>,
        /// For a phone: show a QR code of the page that gives the line to
        /// paste in its terminal app. Give a longer --ttl when the app is
        /// not installed yet.
        #[arg(long)]
        phone: bool,
    },
    /// Drain a machine: it finishes what it runs and takes nothing new
    /// (operator; audited).
    Drain {
        /// The machine's id.
        id: MachineId,
    },
    /// Let a drained machine take work again (operator; audited).
    Resume {
        /// The machine's id.
        id: MachineId,
    },
    /// Set (`KEY=VALUE`) or remove (`KEY-`) a machine's operator labels,
    /// the ones a profile may trust (operator; audited).
    Label {
        /// The machine's id.
        id: MachineId,
        /// `KEY=VALUE` to set, `KEY-` to remove.
        #[arg(required = true, value_parser = parse::label_change, value_name = "KEY=VALUE|KEY-")]
        changes: Vec<LabelChange>,
    },
    /// Remove a machine and revoke its credential; what it ran becomes
    /// uncertain. Asks first (operator; audited).
    Remove {
        /// The machine's id.
        id: MachineId,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// The input bundles the server keeps, the tar archives tasks name
    /// with `--bundle`: without a subcommand, the list of them.
    Bundles {
        /// Add or remove one.
        #[command(subcommand)]
        command: Option<BundleCommand>,
    },
}

/// What `paapeos pool bundles` does.
#[derive(Debug, Clone, Subcommand)]
pub enum BundleCommand {
    /// Send a tar archive, or the image of a virtual machine, to the
    /// server, which keeps it under the SHA-256 of its content; run it again
    /// to go on after an interruption (operator; audited).
    Add {
        /// The tar archive, or the image.
        file: PathBuf,
    },
    /// Remove a bundle that no unfinished task names. Asks first
    /// (operator; audited).
    #[command(visible_alias = "rm")]
    Remove {
        /// The bundle, as `sha256:<64 hex digits>`.
        digest: paapeos_core::pool::Digest,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// What `paapeos app` does.
#[derive(Debug, Clone, Subcommand)]
pub enum AppCommand {
    /// Start a new app in a directory, as a repository of its own: the
    /// program on the app SDK and its manifest, checks, a release with the
    /// app's index and a container file. No server needed.
    New {
        /// The directory to create; it must not exist or be empty.
        dir: PathBuf,
        /// The app's id [default: the directory's name].
        #[arg(long, value_name = "ID")]
        id: Option<String>,
        /// Use the SDK at this path instead of the release of this command
        /// from git.
        #[arg(long, value_name = "PATH")]
        sdk_path: Option<PathBuf>,
        /// Write the program alone: `Cargo.toml`, the manifest,
        /// `src/main.rs` and `.gitignore`.
        #[arg(long)]
        bare: bool,
        /// The repository's licence; `none` writes no licence and names
        /// none.
        #[arg(
            long,
            value_name = "ID",
            default_value = "Apache-2.0",
            value_parser = ["Apache-2.0", "none"],
            ignore_case = true,
            conflicts_with = "bare"
        )]
        license: String,
    },
    /// Check an app's manifest without a server: a directory with
    /// `paapeos-app.toml`, or the file.
    Validate {
        /// The app's directory or its manifest file.
        #[arg(default_value = ".")]
        path: PathBuf,
    },
    /// Ask a running app every route of the protocol and read each answer
    /// as paapeOS would. No action is carried out. No server needed.
    Check {
        /// The app's address, such as `http://127.0.0.1:8080`.
        url: String,
        /// A file with the app's secret [default: `PAAPEOS_APP_SECRET`].
        #[arg(long, value_name = "FILE")]
        secret_file: Option<PathBuf>,
        /// Seconds each call may take.
        #[arg(long, default_value_t = 10, value_name = "SECONDS")]
        timeout: u64,
        /// Read the screens as this person: any key of yours, sent as
        /// paapeOS sends the opaque key of whoever asks. A member unless
        /// `--role` says otherwise.
        #[arg(long, value_name = "KEY", value_parser = parse_person_key)]
        person: Option<String>,
        /// Read the screens as somebody with this role: `viewer`, `member`
        /// or `operator`. Without `--person`, as a program that was not
        /// allowed to open its person's apps.
        #[arg(long, value_name = "ROLE", value_parser = parse_person_role)]
        role: Option<CoreRole>,
        /// Fail when no button of the app is left on any screen.
        #[arg(long)]
        expect_buttons: bool,
    },
    /// Write the index of your own app, to publish beside its manifest
    /// (ADR 59): `index.json` and `app-<id>-<version>.toml`. No server
    /// needed.
    Index {
        /// The app's directory or its manifest file.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// The index's own id, such as `home`.
        #[arg(long, value_name = "ID")]
        id: String,
        /// The index's name, in English.
        #[arg(long, value_name = "NAME")]
        name: String,
        /// The `https` address the files will be served from.
        #[arg(long, value_name = "URL")]
        base: String,
        /// The directory the two files are written into.
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
        /// The index published before, whose other entries are kept.
        #[arg(long, value_name = "FILE")]
        previous: Option<PathBuf>,
    },
    /// Every installed app: version, state, section, health.
    #[command(visible_alias = "ls")]
    List,
    /// One app: its manifest, grants and every version installed.
    Show {
        /// The app's id.
        id: String,
    },
    /// Requests of installed apps that wait for you.
    Requests,
    /// Install an app: one served over HTTP from its address, a link or
    /// native app from its manifest file. Nothing is granted unless named,
    /// or asked about with --grant-all (operator; audited). Prints the app's
    /// secret once.
    Install {
        /// The address of an app served over HTTP.
        #[arg(long, value_name = "URL", conflicts_with = "manifest")]
        endpoint: Option<String>,
        /// The manifest file (paapeos-app.toml) of a link or native app.
        #[arg(long, value_name = "FILE", required_unless_present = "endpoint")]
        manifest: Option<PathBuf>,
        /// What is granted.
        #[command(flatten)]
        grants: GrantArgs,
        /// For a native app: the `[[services]]` id it talks to.
        #[arg(long, value_name = "ID")]
        service: Option<String>,
        /// Install it disabled.
        #[arg(long)]
        disabled: bool,
        /// With --endpoint and --grant-all: grant what the app asks for
        /// without asking.
        #[arg(long, short = 'y', requires = "endpoint", requires = "all")]
        yes: bool,
    },
    /// Update an app to a newer manifest (read again from an app served
    /// over HTTP), or change its grants (operator; audited).
    Update {
        /// The app's id.
        id: String,
        /// The new manifest file of a link or native app.
        #[arg(long, value_name = "FILE")]
        manifest: Option<PathBuf>,
        /// What is granted.
        #[command(flatten)]
        grants: GrantArgs,
        /// Replace the grants with the ones named (none when none is).
        #[arg(long)]
        set_grants: bool,
    },
    /// Remove an app and its manifests. Asks first (operator; audited).
    Remove {
        /// The app's id.
        id: String,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Enable an app (operator; audited).
    Enable {
        /// The app's id.
        id: String,
    },
    /// Disable an app: kept, but never contacted nor shown (operator;
    /// audited).
    Disable {
        /// The app's id.
        id: String,
    },
    /// One widget of an app, drawn from the blocks it sends.
    Screen {
        /// The app's id.
        id: String,
        /// The widget's id, as the manifest declares it; the app's first
        /// place when absent.
        widget: Option<String>,
    },
    /// Run an action of an app that it was granted. Asks first (operator;
    /// audited).
    Run {
        /// The app's id.
        id: String,
        /// The action's id, as the manifest declares it.
        action: String,
        /// A parameter, `NAME=VALUE`; VALUE is read as JSON when it can be
        /// (`5`, `true`, `"5"`), as text otherwise.
        #[arg(long = "param", value_name = "NAME=VALUE")]
        params: Vec<String>,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Ask every app that offers search.
    Search {
        /// What to look for.
        query: String,
    },
}

/// What an operator grants an app. Nothing is granted unless named.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct GrantArgs {
    /// A capability of the core the app may read back (repeat).
    #[arg(long = "grant-read", value_name = "CAPABILITY")]
    pub reads: Vec<String>,
    /// An action of the app an operator may run (repeat).
    #[arg(long = "grant-action", value_name = "ACTION")]
    pub actions: Vec<String>,
    /// Let the app's events become notifications.
    #[arg(long = "grant-notify")]
    pub notify: bool,
    /// Everything the manifest asks for. An app served over HTTP is
    /// installed disabled first, what it asks for is shown, and it is
    /// granted and enabled after a yes.
    #[arg(long = "grant-all")]
    pub all: bool,
}

/// What `paapeos files` does.
#[derive(Debug, Clone, Subcommand)]
pub enum FilesCommand {
    /// Your roots; with a source, one page of one of its folders.
    Ls {
        /// `source` or `source:path/to/folder`, as `paapeos files` lists
        /// the sources; nothing for your roots.
        place: Option<String>,
        /// The first entry of the page.
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    /// Files and folders of your roots whose name contains the text.
    Find {
        /// What the name contains (case ignored).
        query: String,
    },
    /// Download files or a folder, a piece at a time, never held whole.
    #[command(alias = "download")]
    Get {
        /// `source:path/to/file` or `source:path/to/folder` (repeatable).
        #[arg(required = true, value_name = "PLACE")]
        places: Vec<String>,
        /// Where to write it: a file (never overwritten without --force),
        /// or `-` for the standard output. The file's own name in this
        /// folder when absent; a folder for several places or a folder.
        #[arg(short, long)]
        output: Option<std::path::PathBuf>,
        /// Overwrite the output file when it exists.
        #[arg(long)]
        force: bool,
        /// Only from this byte on.
        #[arg(long, value_name = "BYTES")]
        offset: Option<u64>,
        /// Only this many bytes.
        #[arg(long, value_name = "BYTES")]
        length: Option<u64>,
        /// Download the places as one zip file.
        #[arg(long)]
        zip: bool,
    },
    /// Send a file, in parts: it goes on by itself after the connection
    /// falls, and with --resume after the command was stopped.
    Put {
        /// The file on this computer.
        file: std::path::PathBuf,
        /// `source:path/to/file`, or `source:folder/` to keep its name.
        to: String,
        /// What to do when the name is taken.
        #[arg(long, value_enum, default_value_t = Taken::Refuse)]
        if_exists: Taken,
        /// Go on with the upload of this place that stopped half way.
        #[arg(long)]
        resume: bool,
    },
    /// Your uploads to a source that did not end.
    Uploads {
        /// The source.
        source: String,
        /// Drop this one, by its id.
        #[arg(long, value_name = "ID")]
        cancel: Option<String>,
    },
    /// Make a folder, whose parent is there.
    Mkdir {
        /// `source:path/to/new-folder`.
        place: String,
    },
    /// Give a file or a folder another name.
    Rename {
        /// `source:path/to/it`.
        place: String,
        /// Its new name.
        name: String,
        /// What to do when the name is taken.
        #[arg(long, value_enum, default_value_t = Taken::Refuse)]
        if_exists: Taken,
    },
    /// Move a file or a folder into another folder, of any source.
    Mv {
        /// `source:path/to/it`.
        place: String,
        /// The folder it goes into: `source` or `source:folder`.
        to: String,
        /// What to do when the name is taken.
        #[arg(long, value_enum, default_value_t = Taken::Refuse)]
        if_exists: Taken,
    },
    /// Copy a file, or a folder with all it holds, into another folder, of
    /// any source.
    Cp {
        /// `source:path/to/it`.
        place: String,
        /// The folder it goes into: `source` or `source:folder`.
        to: String,
        /// What to do when the name is taken.
        #[arg(long, value_enum, default_value_t = Taken::Refuse)]
        if_exists: Taken,
    },
    /// Stop a copy that goes on, by the operation it printed.
    Stop {
        /// The operation.
        operation: String,
    },
    /// Send a file or a folder to the trash of its source, where it stays
    /// for 30 days.
    Rm {
        /// `source:path/to/it`.
        place: String,
        /// Do not ask.
        #[arg(long)]
        yes: bool,
    },
    /// What the trash of a source holds, the newest first.
    Trash {
        /// The source.
        source: String,
        /// The first entry of the page.
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    /// Take something back from the trash to where it was.
    Restore {
        /// The source.
        source: String,
        /// Its id, as `paapeos files trash` lists it.
        id: String,
        /// What to do when the name is taken.
        #[arg(long, value_enum, default_value_t = Taken::Refuse)]
        if_exists: Taken,
    },
    /// Erase what is in the trash for good: one thing, or all of it.
    Erase {
        /// The source.
        source: String,
        /// Its id; everything in the trash of the source when absent.
        id: Option<String>,
        /// Do not ask.
        #[arg(long)]
        yes: bool,
    },
    /// What you last did with your files through paapeOS.
    Recent {
        /// How many, at most.
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Save a small picture of a picture, made by the server.
    Thumb {
        /// `source:path/to/picture`.
        place: String,
        /// Where to write it; never over a file that is there.
        #[arg(short, long)]
        output: std::path::PathBuf,
        /// About how many pixels its longest side has.
        #[arg(long, default_value_t = 320)]
        size: u32,
    },
}

/// What a name that is taken does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Taken {
    /// Nothing is done, and the command says so.
    Refuse,
    /// The new one takes the next free name.
    KeepBoth,
    /// What is there goes to the trash.
    Replace,
}

/// What `paapeos messages` does.
#[derive(Debug, Clone, Subcommand)]
pub enum MessagesCommand {
    /// The newest messages of one conversation.
    Show {
        /// The inbox's id, as `paapeos messages` lists it.
        inbox: String,
        /// The conversation's id.
        conversation: String,
    },
    /// Mark a conversation read, up to a message or its newest.
    Read {
        /// The inbox's id.
        inbox: String,
        /// The conversation's id.
        conversation: String,
        /// The newest message read.
        #[arg(long)]
        message: Option<String>,
    },
    /// Reply in a conversation, as you. Refused in an encrypted one.
    Reply {
        /// The inbox's id.
        inbox: String,
        /// The conversation's id.
        conversation: String,
        /// What to send.
        #[arg(long, required_unless_present = "text_file")]
        text: Option<String>,
        /// A file holding what to send.
        #[arg(long, conflicts_with = "text")]
        text_file: Option<std::path::PathBuf>,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// What `paapeos games` does besides the libraries.
#[derive(Debug, Clone, Copy, Subcommand)]
pub enum GamesCommand {
    /// The games of the gaming computers, and where each would be played
    /// now. Play one with `paapeos actions run gaming_play game=NAME`, and
    /// `computer=ID` to choose the computer.
    Play,
    /// The computers that stream games: off, free or busy, and the apps on
    /// each. Wake one with `paapeos actions run gaming_wake computer=ID`, and
    /// give one back with `paapeos actions run gaming_release computer=ID`.
    Computers,
    /// The televisions you may send a game to. Send one with
    /// `paapeos actions run games_send source=ID television=ID`, and
    /// `game=N` of a library or `app=N` of a computer.
    Televisions,
}

/// What `paapeos packages` does.
#[derive(Debug, Clone, Subcommand)]
pub enum PackagesCommand {
    /// Every repository, as it was last read, and what takes most room.
    List,
    /// One repository and what it holds, or one thing of it with its versions.
    Show {
        /// The repository, by its id.
        repository: String,
        /// One thing of it, as `kind:name`, such as `image:lab/site`.
        package: Option<String>,
    },
    /// The exact lines a device uses a repository with, for each system.
    Use {
        /// The repository, by its id.
        repository: String,
        /// The thing the lines name, as `kind:name`.
        package: Option<String>,
    },
}

/// What `paapeos projects` does.
#[derive(Debug, Clone, Subcommand)]
pub enum ProjectsCommand {
    /// What waits for you, and one line per project.
    List,
    /// One project in detail: its roadmap, what is in progress and to do,
    /// its pull requests with their checks, its releases.
    Show {
        /// The project, `service/owner/name`, as the list names it.
        project: String,
    },
}

/// What `paapeos updates` does.
#[derive(Debug, Clone, Subcommand)]
pub enum UpdatesCommand {
    /// Every item, what it could become, its vulnerabilities and when.
    List,
    /// One item in detail: what changes, what it fixes, its history.
    Show {
        /// The item, `kind:source/scope/name[/part]`.
        item: String,
    },
    /// The runs, newest first.
    Runs {
        /// Only this item's.
        #[arg(long)]
        item: Option<String>,
    },
    /// The programs the server keeps for the network's devices.
    Programs,
    /// Keep a program of an index for the network's devices: the server
    /// downloads it, checks it and offers it to them.
    Keep {
        /// The index's id, such as `paapeos` for the project's.
        index: String,
        /// The program's key in it, such as `android`.
        key: String,
    },
    /// Stop keeping a program, and remove its files from the server.
    Forget {
        /// The program's key.
        key: String,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Look for updates and vulnerabilities now.
    Scan,
    /// Update one item now; it is checked after and put back when worse.
    Apply {
        /// The item.
        item: String,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Hold one item for some days (0 lifts it).
    Postpone {
        /// The item.
        item: String,
        /// How many days.
        #[arg(long, default_value_t = 7)]
        days: u64,
    },
    /// Never offer the version an item is offered now again.
    Skip {
        /// The item.
        item: String,
    },
    /// Keep an item at what it runs.
    Pin {
        /// The item.
        item: String,
    },
    /// Let a pinned item move again.
    Unpin {
        /// The item.
        item: String,
    },
    /// Put back the version an item ran before its last update.
    Restore {
        /// The item.
        item: String,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Automatic updates of an item: on, off, or as the rules say.
    Auto {
        /// The item.
        item: String,
        /// on, off or rules.
        #[arg(value_parser = ["on", "off", "rules"])]
        mode: String,
    },
    /// Choose the monthly window and the quiet nights (UTC).
    Schedule {
        /// Week of the month, 1 to 4, or 5 for the last.
        #[arg(long)]
        week: Option<u8>,
        /// The day: mon, tue, wed, thu, fri, sat or sun.
        #[arg(long)]
        weekday: Option<String>,
        /// When the window starts, HH:MM.
        #[arg(long)]
        start: Option<String>,
        /// How many hours it lasts.
        #[arg(long)]
        hours: Option<u8>,
        /// When the quiet nights start, HH:MM.
        #[arg(long)]
        night_start: Option<String>,
        /// When they end, HH:MM.
        #[arg(long)]
        night_end: Option<String>,
    },
    /// Let updates be applied again after a failure stopped them.
    Resume,
    /// Add or remove somebody else's index of apps and programs;
    /// `paapeos updates` lists them, with what each offers.
    Index {
        /// What to do.
        #[command(subcommand)]
        command: UpdatesIndexCommand,
    },
    /// Install an app an index lists. An index that is not signed is
    /// trusted only for its address and the sums it gives.
    Install {
        /// The index's id.
        index: String,
        /// The app's key in it.
        key: String,
        /// The address the app runs at, for one served over HTTP.
        #[arg(long)]
        endpoint: Option<String>,
        /// The service it talks to, for a native app.
        #[arg(long)]
        service: Option<String>,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// What `paapeos updates index` does.
#[derive(Debug, Clone, Subcommand)]
pub enum UpdatesIndexCommand {
    /// Read an index now, and keep looking at it.
    Add {
        /// Where its `index.json` is: https, or http to the server's own
        /// machine.
        address: String,
    },
    /// Stop looking at one added before; what came from it stays.
    Remove {
        /// The index's id.
        id: String,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// What `paapeos study` does.
#[derive(Debug, Clone, Subcommand)]
pub enum StudyCommand {
    /// Make a deck.
    New {
        /// Its name.
        name: String,
    },
    /// Add a card to a deck.
    Add {
        /// The deck's id, as `paapeos study` lists it.
        deck: u64,
        /// What is asked.
        #[arg(long)]
        front: String,
        /// The answer.
        #[arg(long)]
        back: String,
    },
    /// Every card of a deck, with its answer.
    Cards {
        /// The deck's id.
        deck: u64,
    },
    /// The cards of a deck due now, questions only.
    Due {
        /// The deck's id.
        deck: u64,
    },
    /// Review the cards of a deck due now, in the terminal: the question,
    /// Enter for the answer, then how well you remembered it (1 to 4).
    Review {
        /// The deck's id.
        deck: u64,
    },
    /// Answer one card without the terminal dialog.
    Answer {
        /// The card's id.
        card: u64,
        /// `again` (1), `hard` (2), `good` (3) or `easy` (4).
        grade: String,
    },
    /// Change a card's question and answer, keeping its review schedule.
    #[command(visible_alias = "edit-card")]
    UpdateCard {
        /// The card's id.
        card: u64,
        /// What is asked.
        #[arg(long)]
        front: String,
        /// The answer.
        #[arg(long)]
        back: String,
    },
    /// Remove a deck and its cards. Asks first.
    DeleteDeck {
        /// The deck's id.
        deck: u64,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Remove a card. Asks first.
    DeleteCard {
        /// The card's id.
        card: u64,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// What `paapeos home` does.
#[derive(Debug, Clone, Subcommand)]
pub enum HomeCommand {
    /// Act on one device: on, off, dim (a value from 1 to 100),
    /// `set_temperature` (a value) or `run_scene`. What opens the home asks for
    /// a confirmation first.
    Act {
        /// The device's id, such as `light.kitchen`.
        device: String,
        /// `on`, `off`, `dim`, `set_temperature` or `run_scene`.
        action: String,
        /// The brightness or the temperature.
        value: Option<f64>,
        /// Confirm without asking, for what opens the home.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// What `paapeos studio` does.
#[derive(Debug, Clone, Subcommand)]
pub enum StudioCommand {
    /// Your own photo libraries: how many, the newest, the albums. Only
    /// yours: nobody else's photos are ever shown, operators included.
    Photos {
        /// Search your photos instead.
        #[arg(long, value_name = "TEXT")]
        search: Option<String>,
    },
    /// Save the thumbnail of one of your own photos to a file.
    Thumbnail {
        /// The library's service id, as `paapeos studio photos --json` names it.
        service: String,
        /// The photo's id.
        id: String,
        /// Where to write the image.
        #[arg(long, short = 'o', value_name = "FILE")]
        out: PathBuf,
    },
    /// The image generators: their workflows, models and jobs.
    Images,
    /// Run one of the operator's workflows. Operator token only; audited
    /// (without the prompt). paapeOS adds no content filter.
    Generate {
        /// The workflow's id, as `paapeos studio images` lists it.
        workflow: String,
        /// What to make.
        #[arg(long)]
        prompt: String,
        /// What to avoid.
        #[arg(long)]
        negative: Option<String>,
        /// A seed, to make the same image again.
        #[arg(long)]
        seed: Option<u64>,
        /// The width, in pixels (a multiple of 8).
        #[arg(long)]
        width: Option<u32>,
        /// The height, in pixels (a multiple of 8).
        #[arg(long)]
        height: Option<u32>,
        /// How many steps.
        #[arg(long)]
        steps: Option<u32>,
        /// A model the generator lists.
        #[arg(long)]
        model: Option<String>,
    },
    /// Video jobs: the presets, and the newest jobs with their progress
    /// and results.
    Videos,
    /// Apply a preset to a source: a task of the machine pool, placed by
    /// the scheduler. Operator token only; audited. Follow it with
    /// `paapeos tasks logs`; save its result with `paapeos tasks artifacts`.
    Video {
        /// The preset's id, as `paapeos studio videos` lists it.
        preset: String,
        /// The source's bundle: its SHA-256. The agent finds it as
        /// `sha256-<digest>.tar` in its bundle directory, or downloads it
        /// from the server.
        #[arg(long, value_name = "SHA256")]
        bundle: String,
        /// The file in the bundle.
        #[arg(long, value_name = "PATH")]
        file: String,
        /// For a cut: where it starts, in seconds (`61.5`).
        #[arg(long, value_name = "SECONDS")]
        start: Option<f64>,
        /// For a cut: where it ends, in seconds.
        #[arg(long, value_name = "SECONDS")]
        end: Option<f64>,
        /// For a thumbnail: the moment, in seconds.
        #[arg(long, value_name = "SECONDS")]
        at: Option<f64>,
    },
    /// Game projects and their newest builds: who started them, how they
    /// stand, what they left.
    Games,
    /// Build a project at a commit with one of its exports: a task of the
    /// machine pool. Operator token only; audited. Its log with
    /// `paapeos tasks logs`, its build with `paapeos tasks artifacts`.
    Build {
        /// The project's id, as `paapeos studio games --json` lists it.
        project: String,
        /// The export, as the project lists it (`Linux`).
        #[arg(long)]
        export: String,
        /// The commit, by its full id (`git rev-parse HEAD`).
        #[arg(long)]
        commit: String,
    },
    /// One image job; with `--out`, save one of its images.
    Image {
        /// The generator's service id.
        service: String,
        /// The job's id.
        job: String,
        /// Which image of the job, from 0.
        #[arg(long, default_value_t = 0)]
        index: u32,
        /// Where to write the image.
        #[arg(long, short = 'o', value_name = "FILE")]
        out: Option<PathBuf>,
    },
}

/// What `paapeos settings` does. Pass `--version N` from the screen or
/// `settings show` being changed to refuse a concurrent update; without it,
/// the current version is read just before the action for convenience.
#[derive(Debug, Clone, Subcommand)]
#[command(disable_version_flag = true)]
pub enum SettingsCommand {
    /// Every value that can be changed here, where it comes from (default,
    /// file, here), and the file's value.
    Show,
    /// One part's screen: services, network, certificates, people, comms,
    /// interface, reports or history; with an item, a service by id or a route by
    /// number.
    Open {
        /// The part.
        part: String,
        /// A service's id, or a route's number.
        item: Option<String>,
    },
    /// The versions saved, newest first.
    History,
    /// Add a service, or change one: only the fields given change.
    Service {
        /// The service's id.
        id: String,
        /// Its adapter (`paaped --adapters`); required for a new one.
        #[arg(long)]
        adapter: Option<String>,
        /// The name people read.
        #[arg(long)]
        name: Option<String>,
        /// Where it answers. After `service`, `--url` says the same.
        #[arg(long, value_name = "URL")]
        service_url: Option<String>,
        /// The file holding its credential; give it again when its address
        /// changes, or "" to send none. After `service`, `--token-file` says
        /// the same.
        #[arg(long, value_name = "PATH")]
        service_token_file: Option<String>,
        /// Where it runs, in your words.
        #[arg(long)]
        runs_on: Option<String>,
        /// List it among the apps, in this group.
        #[arg(long)]
        category: Option<String>,
        /// Where it stands in the launcher: everyday, system, tools or hidden;
        /// "" leaves it to its kind.
        #[arg(long)]
        place: Option<String>,
        /// The path asked to learn whether it answers.
        #[arg(long)]
        health_path: Option<String>,
        /// An option of the adapter, `KEY=VALUE` (VALUE as JSON, or text).
        #[arg(long = "option", value_name = "KEY=VALUE")]
        options: Vec<String>,
        /// Of a new service, the person who alone may use it; you, when not
        /// given. `paapeos people access` lets others.
        #[arg(long, value_name = "NAME")]
        private_to: Option<String>,
        /// Try it: check everything and ask the service, change nothing.
        #[arg(long)]
        test: bool,
    },
    /// Leave a service out.
    Disable {
        /// The service's id.
        id: String,
    },
    /// Take a disabled service back.
    Enable {
        /// The service's id.
        id: String,
    },
    /// Remove a service added here.
    Remove {
        /// The service's id.
        id: String,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Replace the DNS servers or the names compared, or say whether the
    /// network measures itself.
    Network {
        /// A DNS server, as `NAME ADDRESS`; repeat for each.
        #[arg(long = "resolver", value_name = "NAME ADDRESS")]
        resolvers: Vec<String>,
        /// A name to resolve; repeat for each.
        #[arg(long = "name", value_name = "NAME")]
        names: Vec<String>,
        /// Whether the network measures itself, for the map: on or off.
        #[arg(long, value_name = "on|off")]
        measure: Option<String>,
    },
    /// What every interface starts from.
    Interface {
        /// The default language: en, es or pt.
        #[arg(long = "default-lang")]
        default_lang: Option<String>,
        /// The default theme: auto or a built-in theme.
        #[arg(long)]
        theme: Option<String>,
        /// The visual shell: on or off.
        #[arg(long, value_name = "on|off")]
        shell: Option<String>,
        /// A section's place, `ID=ORDER`.
        #[arg(long = "order", value_name = "ID=ORDER")]
        orders: Vec<String>,
        /// Hide a section from the navigation.
        #[arg(long = "hide", value_name = "ID")]
        hide: Vec<String>,
        /// Show a hidden section again.
        #[arg(long = "show", value_name = "ID")]
        show: Vec<String>,
    },
    /// Back to the file's value for one key, such as `services.films`.
    Reset {
        /// The key.
        key: String,
    },
    /// Go back to the settings of an earlier version (saved as a new one).
    Restore {
        /// The version.
        #[arg(value_name = "VERSION")]
        to: u64,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// What `paapeos people` does (ADR 44). Pass `--version N` from the screen
/// or `settings show` being changed to refuse a concurrent update; without
/// it, the current version is read just before the action. Each change is
/// audited and undone from `paapeos settings restore`.
#[derive(Debug, Clone, Subcommand)]
#[command(disable_version_flag = true)]
pub enum PeopleCommand {
    /// Everyone: name, role, devices, where they come from; and the
    /// programs.
    #[command(visible_alias = "ls")]
    List,
    /// One person: what they see, their devices, their accounts.
    Show {
        /// Their name.
        name: String,
    },
    /// Add a person. They hold no token: invite their device next.
    Add {
        /// Their name, what they are known by everywhere: letters, digits,
        /// - _ . It never changes.
        name: String,
        /// member, viewer or operator.
        #[arg(long, value_parser = parse_person_role)]
        role: CoreRole,
        /// The name people read.
        #[arg(long)]
        display: Option<String>,
        /// The address of an account of theirs at the identity provider;
        /// give it again for each one.
        #[arg(long = "account", value_name = "ADDRESS")]
        accounts: Vec<String>,
        /// Check everything, change nothing.
        #[arg(long)]
        test: bool,
    },
    /// Change the name people read (their name stays).
    Rename {
        /// Their name.
        name: String,
        /// The new display name; "" forgets it.
        display: String,
    },
    /// Change a person's role; their devices sign in again.
    Role {
        /// Their name.
        name: String,
        /// member, viewer or operator.
        #[arg(value_parser = parse_person_role)]
        role: CoreRole,
    },
    /// Exactly the sections, among those that name their readers, a person
    /// reads; none to take every one away.
    Sees {
        /// Their name.
        name: String,
        /// Section ids.
        sections: Vec<String>,
    },
    /// Exactly the addresses of a person's accounts at the identity
    /// provider; none to take every one away. Signing in there with one the
    /// provider verified is signing in as them.
    Accounts {
        /// Their name.
        name: String,
        /// The addresses, such as ana@example.com.
        addresses: Vec<String>,
        /// Instead, forget which account at the provider this address of
        /// theirs is: the next sign-in with it links it anew.
        #[arg(long, value_name = "ADDRESS", conflicts_with = "addresses")]
        unlink: Option<String>,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y', requires = "unlink")]
        yes: bool,
    },
    /// Remove a person: their devices end, their accounts are unlinked.
    Remove {
        /// Their name.
        name: String,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Let a device in for a person, with your own personal token as proof:
    /// it signs in as them, with their role. With CODE, the device that
    /// shows it; without, prints a single-use link and QR code for theirs.
    Invite {
        /// Their name.
        name: String,
        /// The short code the new device shows, such as BCDF-GHJK.
        code: Option<String>,
        /// Keep a browser signed in across restarts (a link always does).
        #[arg(long, requires = "code")]
        remember: bool,
        /// Do not show what asks and ask before letting it in.
        #[arg(long, short = 'y', requires = "code")]
        yes: bool,
    },
    /// Sign one of a person's devices out, by its session id
    /// (`paapeos people show NAME --json` lists them).
    SignOut {
        /// The session's id.
        session: String,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Give a user made in Settings what the configuration file gives their
    /// name, which by itself gives them nothing (`paapeos people show NAME`
    /// lists it).
    FromFile {
        /// Their name.
        name: String,
        /// Only what the file says there, such as `services.photos` or
        /// `access.services.films`; all of it when not given.
        key: Option<String>,
        /// Check everything, change nothing.
        #[arg(long)]
        test: bool,
    },
    /// Link a person to an account of a service: theirs alone, or shared.
    Link {
        /// Their name.
        name: String,
        /// The service's id: an inbox, a photo library, a folder.
        service: String,
        /// owner (options.person) or reader (options.readers).
        #[arg(long = "as", value_name = "owner|reader", default_value = "owner")]
        how: String,
        /// Unlink instead.
        #[arg(long)]
        unlink: bool,
    },
    /// What a person may use: alone, the list; with one service, app or
    /// link, change it (ADR 49). paapeOS shows or hides the entry; the
    /// service itself decides who gets in at its own address.
    Access {
        /// Their name; or give --household for all users.
        #[arg(required_unless_present = "household", conflicts_with = "household")]
        name: Option<String>,
        /// Everyone who signs in as a person, instead of one person.
        #[arg(long, requires = "may")]
        household: bool,
        /// The service's id.
        #[arg(long, value_name = "ID", group = "thing")]
        service: Option<String>,
        /// The installed app's id.
        #[arg(long, value_name = "ID", group = "thing")]
        app: Option<String>,
        /// The link's name, or its slug.
        #[arg(long, value_name = "SLUG", group = "thing")]
        link: Option<String>,
        /// none (takes it away), discover, open, read or operate.
        #[arg(long, value_name = "LEVEL", value_parser = parse_level, requires = "thing")]
        may: Option<paapeos_core::access::Level>,
        /// Of a service, only this capability, such as media; repeat it for
        /// more, "all" for every one. Without it, those they have stay.
        #[arg(long, value_name = "CAPABILITY", requires = "may")]
        only: Vec<String>,
        /// Whether agents and apps acting for anyone granted it get it too.
        #[arg(long, value_name = "on|off", value_parser = parse_on_off, requires = "thing")]
        agents: Option<bool>,
        /// Check everything, change nothing.
        #[arg(long, requires = "thing")]
        test: bool,
    },
    /// The programs: list (alone), new, revoke.
    Programs {
        /// What to do; nothing to list them.
        #[command(subcommand)]
        command: Option<AgentsCommand>,
    },
}

/// What `paapeos security` does.
#[derive(Debug, Clone, Subcommand)]
pub enum SecurityCommand {
    /// One service: declared and seen reach, its routes, each finding with
    /// its correction.
    Show {
        /// The service's id.
        id: String,
    },
    /// Declare how far a service may be reached: house, vpn or internet.
    /// Opening beyond the local network needs a reason and sign-in in front of it.
    Declare {
        /// The service's id.
        id: String,
        /// house, vpn or internet.
        reach: String,
        /// Why; required to open beyond the local network.
        #[arg(long, default_value = "")]
        reason: String,
        /// The opening ends after this many days.
        #[arg(long)]
        days: Option<u64>,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Apply a service's reach to the cluster: shows the exact change, asks,
    /// writes it, checks, and undoes it by itself when something stops
    /// answering.
    Apply {
        /// The service's id.
        id: String,
        /// The reach to apply; the declared one when absent.
        #[arg(long)]
        reach: Option<String>,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// What `paapeos trust` does.
#[derive(Debug, Clone, Subcommand)]
pub enum TrustCommand {
    /// The server's authority, its fingerprint, and whether this machine
    /// trusts it.
    Status,
    /// Install the server's authority into this machine's store.
    Install {
        /// Print every step, and do nothing.
        #[arg(long)]
        dry_run: bool,
        /// The fingerprint you read on a device you trust; without it you
        /// are asked to compare.
        #[arg(long)]
        fingerprint: Option<String>,
        /// Do not ask first (needs --fingerprint).
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Remove the server's authority from this machine's store.
    Remove {
        /// Print every step, and do nothing.
        #[arg(long)]
        dry_run: bool,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// What `paapeos net` does.
#[derive(Debug, Clone, Subcommand)]
pub enum NetCommand {
    /// One DNS filter in detail: state, top blocked names, local records,
    /// allow and block lists, DHCP leases.
    Filter {
        /// The filter's service id.
        id: String,
    },
    /// What each device asked a filter for (operators; only when the
    /// server allows it in its configuration).
    Queries {
        /// The filter's service id.
        id: String,
        /// How many, at most (200).
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Stop blocking for a while; it comes back by itself (operators).
    Pause {
        /// The filter's service id.
        source: String,
        /// For how long, in minutes (1 to 1440).
        minutes: u32,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Block again now (operators).
    Resume {
        /// The filter's service id.
        source: String,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Answer a name with an address of the lab (operators).
    AddRecord {
        /// The filter's service id.
        source: String,
        /// The name, such as nas.home.example.org.
        name: String,
        /// The IP address it answers.
        address: String,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Stop answering a local record (operators).
    RemoveRecord {
        /// The filter's service id.
        source: String,
        /// The name.
        name: String,
        /// The IP address it answers.
        address: String,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Never block a name (operators).
    Allow {
        /// The filter's service id.
        source: String,
        /// The name.
        name: String,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Always block a name (operators).
    Block {
        /// The filter's service id.
        source: String,
        /// The name.
        name: String,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// One firewall, read only: what is open to the outside, then its
    /// certificates, rules and port forwards.
    Firewall {
        /// The service id.
        id: String,
    },
    /// One way into the lab from outside: its devices and whether it can
    /// work from outside, with why not.
    Access {
        /// The service id.
        id: String,
    },
    /// Let a device in (operators; only when the server allows it). Prints
    /// its configuration, with its key, once: paapeOS keeps no copy.
    Enrol {
        /// The way in's service id.
        source: String,
        /// The device's name: letters, digits, - and _.
        device: String,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Take a device out: it cannot come in any more (operators).
    Revoke {
        /// The way in's service id.
        source: String,
        /// The device's peer id, as `paapeos net access` lists it.
        peer: String,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Take a name off the allow and block lists (operators).
    Unlist {
        /// The filter's service id.
        source: String,
        /// The name.
        name: String,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

impl NetCommand {
    /// Whether the person said not to ask first.
    #[must_use]
    pub fn yes(&self) -> bool {
        match self {
            NetCommand::Filter { .. }
            | NetCommand::Queries { .. }
            | NetCommand::Access { .. }
            | NetCommand::Firewall { .. } => false,
            NetCommand::Enrol { yes, .. } | NetCommand::Revoke { yes, .. } => *yes,
            NetCommand::Pause { yes, .. }
            | NetCommand::Resume { yes, .. }
            | NetCommand::AddRecord { yes, .. }
            | NetCommand::RemoveRecord { yes, .. }
            | NetCommand::Allow { yes, .. }
            | NetCommand::Block { yes, .. }
            | NetCommand::Unlist { yes, .. } => *yes,
        }
    }
}

/// What `paapeos comms` does.
#[derive(Debug, Clone, Subcommand)]
pub enum CommsCommand {
    /// The channels, with what their attempts did.
    Channels,
    /// The outbox, newest first.
    Outbox {
        /// Only deliveries in this state: pending, batched, sending,
        /// delivered, uncertain, dead or merged.
        #[arg(long)]
        state: Option<String>,
        /// Only deliveries with a lower number (the next page).
        #[arg(long)]
        before: Option<u64>,
        /// How many, at most.
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Send a message, routed by the routes of the server (operators).
    Send {
        /// Who gets it: a user's name, or an e-mail address.
        #[arg(long)]
        to: String,
        /// alert, notice, transactional or digest.
        #[arg(long, default_value = "notice")]
        kind: String,
        /// low, normal, high or urgent.
        #[arg(long, default_value = "normal")]
        priority: String,
        /// One line.
        #[arg(long)]
        subject: String,
        /// The body, in plain text.
        #[arg(long, required_unless_present = "text_file")]
        text: Option<String>,
        /// A file holding the body, in plain text.
        #[arg(long, conflicts_with = "text")]
        text_file: Option<std::path::PathBuf>,
        /// A file holding the body in HTML, for the channels that show it.
        #[arg(long)]
        html_file: Option<std::path::PathBuf>,
        /// Do not send a second message with this key while the first is
        /// kept.
        #[arg(long)]
        dedup_key: Option<String>,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Send a test message through one channel (operators).
    Test {
        /// The channel's name.
        channel: String,
        /// Who gets it: a user's name, or an e-mail address; you when absent.
        #[arg(long)]
        to: Option<String>,
    },
    /// Send again a delivery that is dead or uncertain (operators).
    Retry {
        /// The delivery's number.
        id: u64,
        /// Do not ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Which messages go to which channel (ADR 30). Alone, the routes.
    Routes {
        /// What to do; nothing to list the routes.
        #[command(subcommand)]
        command: Option<RoutesCommand>,
        /// Expect this settings version from `settings show`; a later
        /// version makes the server refuse the change as a conflict.
        /// Without it, read the current version just before acting.
        #[arg(long, global = true, value_name = "N")]
        version: Option<u64>,
    },
}

/// What `paapeos comms routes` does.
#[derive(Debug, Clone, Subcommand)]
#[command(disable_version_flag = true)]
pub enum RoutesCommand {
    /// Add a route, or replace one whole.
    Set {
        /// The route to replace, counted from 1; left out, one is added.
        #[arg(long)]
        index: Option<u64>,
        /// A kind it takes (alert, notice, transactional or digest);
        /// repeat for more, none for every kind.
        #[arg(long = "kind", value_name = "KIND")]
        kinds: Vec<String>,
        /// The lowest priority it takes: low, normal, high or urgent; low
        /// when left out.
        #[arg(long)]
        min_priority: Option<String>,
        /// A channel of the configuration it sends to; repeat for more.
        #[arg(long = "channel", value_name = "CHANNEL", required = true)]
        channels: Vec<String>,
        /// Collect into the next digest instead of sending at once.
        #[arg(long)]
        digest: bool,
        /// Check everything, change nothing.
        #[arg(long)]
        test: bool,
    },
    /// Remove a route; the others keep their order.
    Remove {
        /// The route, counted from 1.
        index: u64,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// What `paapeos notifications` does.
#[derive(Debug, Clone, Subcommand)]
pub enum NotificationsCommand {
    /// Your notifications, newest first.
    #[command(visible_alias = "ls")]
    List {
        /// Only the unread ones.
        #[arg(long)]
        unread: bool,
    },
    /// Mark one notification read, or every one.
    Read {
        /// The notification's id; every one when absent.
        id: Option<u64>,
    },
    /// It was not me: end the access a device approval let in. Asks first.
    NotMe {
        /// The approval's id, as the access notice gives it.
        id: String,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Remove your notifications of one group, or every one.
    Clear {
        /// The group, as the place of notifications names it: `asking`,
        /// `access`, `account`, `upkeep`, `services`, `network`, `tasks`,
        /// `media`, `messages`, `app_news`, `apps`, `actions` or `other`.
        /// Every one when absent.
        group: Option<String>,
    },
    /// The topics you subscribed to.
    Subscriptions,
    /// Subscribe to exactly these topics: health, actions, apps, tasks, media,
    /// attention, `app:<id>` or `mine:<id>`. None to subscribe to nothing.
    Subscribe {
        /// The topics.
        topics: Vec<String>,
    },
}

/// What `paapeos actions` does.
#[derive(Debug, Clone, Subcommand)]
pub enum ActionsCommand {
    /// Every action the server offers now, with what it takes.
    #[command(visible_alias = "ls")]
    List,
    /// Run an action. Asks first when it has a confirmation question.
    Run {
        /// The action's id, such as `restart_workload` or
        /// `app.finance.mark_paid`.
        id: String,
        /// Its arguments, as `NAME=VALUE`, typed as the catalog says.
        #[arg(value_name = "NAME=VALUE")]
        values: Vec<String>,
        /// A photograph or a file for one of its arguments, sent to the app
        /// before the action runs.
        #[arg(long, value_name = "NAME=PATH", conflicts_with = "dry_run")]
        file: Vec<String>,
        /// Its arguments as one JSON object; `NAME=VALUE` adds to it.
        #[arg(long, value_name = "JSON")]
        arguments: Option<String>,
        /// Only check, and say what would happen; nothing changes.
        #[arg(long)]
        dry_run: bool,
        /// Run it once whatever the number of times this is sent.
        #[arg(long, value_name = "KEY")]
        idempotency_key: Option<String>,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
        /// Wait until the operation ends (a restart: every replica ready).
        #[arg(long)]
        wait: bool,
    },
    /// Where one of your operations stands.
    Operation {
        /// The operation's id (`op-...`).
        id: String,
        /// Wait until it ends.
        #[arg(long)]
        wait: bool,
    },
}

/// What `paapeos tasks` does.
#[derive(Debug, Clone, Subcommand)]
pub enum TasksCommand {
    /// Tasks, newest first.
    #[command(visible_alias = "ls")]
    List {
        /// Only tasks that have not ended.
        #[arg(long)]
        active: bool,
        /// How many, at most.
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Only tasks older than this id (the next page).
        #[arg(long, value_name = "ID")]
        before: Option<TaskId>,
    },
    /// Submit a task: it says what it needs, the scheduler picks the
    /// machine (operator; audited).
    Run(Box<RunArgs>),
    /// One task: what it runs and needs, its attempts, and why the
    /// scheduler placed it where it did, or why it waits.
    Show {
        /// The task's id.
        id: TaskId,
    },
    /// A task's output, redacted on a best-effort basis.
    Logs {
        /// The task's id.
        id: TaskId,
        /// Keep printing until the task ends.
        #[arg(long, short = 'f')]
        follow: bool,
    },
    /// The files a task's attempts left (ADR 29); with a name, save one.
    Artifacts {
        /// The task's id.
        id: TaskId,
        /// One file, as `generation/name` (`1/game.x86_64`), to save.
        #[arg(value_name = "GENERATION/NAME")]
        file: Option<String>,
        /// Where to write it [default: its own name, here].
        #[arg(long, short = 'o', value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Cancel a task. One that runs stops when its machine confirms. Asks
    /// first (operator; audited).
    Cancel {
        /// The task's id.
        id: TaskId,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Run again a task whose last attempt is uncertain, knowing it may run
    /// twice. Asks first (operator; audited).
    Retry {
        /// The task's id.
        id: TaskId,
        /// Do not ask for confirmation.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// What `paapeos tasks run` submits. Nothing names a machine: the task
/// says what it needs and the scheduler chooses.
#[derive(Debug, Clone, Args)]
#[allow(clippy::struct_excessive_bools)]
pub struct RunArgs {
    /// The operator's profile it runs under (`[pool.profiles.<name>]`),
    /// which says what may run and how big.
    #[arg(long, env = "PAAPEOS_PROFILE")]
    pub profile: String,
    /// Its name [default: from the program or the image].
    #[arg(long)]
    pub name: Option<String>,
    /// What kind of work it is, for grouping.
    #[arg(long, default_value = "task")]
    pub kind: String,
    /// Processors it needs, such as 2, 0.5 or 1500m [default: 1].
    #[arg(long, value_parser = parse::cpu_millis, value_name = "CPUS")]
    pub cpu: Option<u64>,
    /// Memory it needs, such as 512M or 4G [default: 512M].
    #[arg(long, value_parser = parse::bytes, value_name = "SIZE")]
    pub memory: Option<u64>,
    /// Scratch disk it needs [default: none].
    #[arg(long, value_parser = parse::bytes, value_name = "SIZE")]
    pub disk: Option<u64>,
    /// The longest it may run, such as 90s, 30m or 2h [default: 1h]. The
    /// time limit of each request is `--timeout` before `tasks`.
    #[arg(id = "task_timeout", long = "timeout", value_parser = parse::seconds, value_name = "DURATION")]
    pub timeout: Option<u64>,
    /// Holds the id of the global `--timeout`, so that clap does not add that
    /// flag to this command, where the name is the task's.
    #[arg(id = "timeout", long = "request-timeout", hide = true)]
    pub request_timeout: Option<u64>,
    /// The architecture it must run on: amd64, arm64, arm, x86, riscv64...
    #[arg(long)]
    pub arch: Option<Arch>,
    /// The system it must run on: linux, macos, windows, freebsd or
    /// android.
    #[arg(long)]
    pub os: Option<Os>,
    /// How many GPUs it needs; each is reserved by device id.
    #[arg(long, value_name = "COUNT")]
    pub gpu: Option<u32>,
    /// Who must make the GPUs, such as nvidia.
    #[arg(long, requires = "gpu", value_name = "VENDOR")]
    pub gpu_vendor: Option<String>,
    /// The least memory each GPU must have.
    #[arg(long, requires = "gpu", value_parser = parse::bytes, value_name = "SIZE")]
    pub gpu_memory: Option<u64>,
    /// A label the machine must have, KEY=VALUE; repeatable.
    #[arg(long = "label", value_parser = parse::key_value, value_name = "KEY=VALUE")]
    pub labels: Vec<(String, String)>,
    /// A label it would rather have (data locality, say): only a
    /// tie-break; repeatable.
    #[arg(long = "prefer", value_parser = parse::key_value, value_name = "KEY=VALUE")]
    pub preferred: Vec<(String, String)>,
    /// A runner it accepts: process, container, cluster or vm; repeatable
    /// [default: any that can run it].
    #[arg(long = "runner", value_enum)]
    pub runners: Vec<RunnerArg>,
    /// Run it only where every limit it asks for is enforced; it waits,
    /// with the reason, while no machine can.
    #[arg(long)]
    pub isolated: bool,
    /// It must not use the network.
    #[arg(long)]
    pub no_network: bool,
    /// Run a container of this image instead of a process; what follows
    /// `--` is then the program and its arguments, instead of the image's.
    #[arg(long)]
    pub image: Option<String>,
    /// Run what follows `--` in a virtual machine started from this image, a
    /// file named by its content, sha256:HEX.
    #[arg(long, value_name = "DIGEST", conflicts_with = "image")]
    pub vm_image: Option<Digest>,
    /// An environment variable, NAME=VALUE; repeatable.
    #[arg(long = "env", value_parser = parse::key_value, value_name = "NAME=VALUE")]
    pub env: Vec<(String, String)>,
    /// An environment variable whose value is taken from this command's
    /// own environment and kept out of every read and log; repeatable.
    #[arg(long = "sensitive-env", value_name = "NAME")]
    pub sensitive_env: Vec<String>,
    /// An environment variable the machine fills from one of its own
    /// secrets, NAME=SECRET; the value never travels; repeatable.
    #[arg(long = "secret", value_parser = parse::key_value, value_name = "NAME=SECRET")]
    pub secrets: Vec<(String, String)>,
    /// Where the process starts, inside its scratch directory.
    #[arg(long, value_name = "PATH")]
    pub workdir: Option<String>,
    /// An input bundle by its content, sha256:HEX[#PATH]; repeatable.
    #[arg(long = "bundle", value_parser = parse::bundle, value_name = "DIGEST[#PATH]")]
    pub bundles: Vec<Input>,
    /// A directory of this computer as an input, DIR[#PATH]: packed as a
    /// bundle, links kept as links, and sent if the server does not have
    /// it; repeatable.
    #[arg(long = "input-dir", value_parser = parse::input_dir, value_name = "DIR[#PATH]")]
    pub input_dirs: Vec<(String, Option<String>)>,
    /// A git input at a full commit id, URL#COMMIT[#PATH]; repeatable.
    #[arg(long = "git", value_parser = parse::git, value_name = "URL#COMMIT[#PATH]")]
    pub git: Vec<Input>,
    /// May it run again after a failed or uncertain attempt?
    #[arg(long, value_enum, default_value_t = RetryArg::Never)]
    pub retry: RetryArg,
    /// How many attempts it may get in all.
    #[arg(long, value_name = "N")]
    pub max_attempts: Option<u32>,
    /// How soon it should run.
    #[arg(long, value_enum, default_value_t = PriorityArg::Normal)]
    pub priority: PriorityArg,
    /// Submitting again with the same key gives back the same task.
    #[arg(long, value_name = "KEY")]
    pub idempotency_key: Option<String>,
    /// Print its output until it ends; exit 0 only if it succeeded.
    #[arg(long, short = 'f')]
    pub follow: bool,
    /// The program and its arguments, after `--`.
    #[arg(last = true, value_name = "COMMAND")]
    pub command: Vec<String>,
}

/// A runner a task accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum RunnerArg {
    /// A process of the machine's system.
    Process,
    /// A container, with the machine's container engine.
    Container,
    /// A container on a node of a cluster.
    Cluster,
    /// A virtual machine of its own, on the machine.
    Vm,
}

/// Whether a task may run again on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum RetryArg {
    /// Never: an uncertain attempt waits for an operator.
    Never,
    /// Running it twice does no harm.
    Idempotent,
}

/// How soon a task should run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum PriorityArg {
    /// Someone is waiting for it.
    Interactive,
    /// The default.
    Normal,
    /// It can wait.
    Batch,
}

/// Reads a tab of the terminal interface: a module's name, or `pool`.
///
/// # Errors
///
/// A sentence listing them when the name is not one.
pub fn parse_tab(text: &str) -> Result<Tab, String> {
    let lower = text.to_ascii_lowercase();
    let slug = match lower.as_str() {
        "machines" | "infra" => "infra",
        "addresses" | "dns" => "network",
        "network" | "networking" => "networking",
        "tools" | "services" => "services",
        "alerts" | "monitoring" => "monitoring",
        other => other,
    };
    Tab::from_slug(slug).ok_or_else(|| {
        let all: Vec<&str> = Tab::all().into_iter().map(Tab::slug).collect();
        format!("{text:?} is not a module: {}", all.join(", "))
    })
}

/// A workload to restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Its kind.
    pub kind: WorkloadKind,
    /// Its source, scope and name; the source is empty when the target did
    /// not name one.
    pub workload: WorkloadRef,
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if !self.workload.source.is_empty() {
            write!(f, "{}/", self.workload.source)?;
        }
        write!(
            f,
            "{}/{}/{}",
            self.workload.scope,
            self.kind.as_str(),
            self.workload.name
        )
    }
}

/// Reads `source/scope/kind/name`, or `scope/kind/name` when one source
/// can restart workloads. The kind is neutral (`service`) or the older
/// name (`deployment`).
///
/// # Errors
///
/// A sentence for people when the text has not three or four parts, a part
/// is empty, or the kind is not a workload kind.
pub fn parse_target(text: &str) -> Result<Target, String> {
    let parts: Vec<&str> = text.split('/').collect();
    let (source, scope, kind, name) = match parts.as_slice() {
        [scope, kind, name] => ("", *scope, *kind, *name),
        [source, scope, kind, name] if !source.is_empty() => (*source, *scope, *kind, *name),
        _ => {
            return Err(format!(
                "{text:?}: expected source/scope/kind/name, such as cluster/web/service/site"
            ))
        }
    };
    if scope.is_empty() || name.is_empty() {
        return Err(format!("{text:?}: the scope and the name cannot be empty"));
    }
    let kind = kind.parse::<WorkloadKind>().map_err(|e| e.to_string())?;
    Ok(Target {
        kind,
        workload: WorkloadRef::new(source, scope, name),
    })
}

/// Reads `source/scope/name`.
///
/// # Errors
///
/// A sentence for people when the text is not three valid parts.
pub fn parse_workload(text: &str) -> Result<WorkloadRef, String> {
    text.parse::<WorkloadRef>()
        .ok()
        .filter(WorkloadRef::is_valid)
        .ok_or_else(|| format!("{text:?}: expected source/scope/name, such as cluster/web/site"))
}

/// Reads a module's name: the name the web and the command share, or an old
/// word the command keeps as a hidden alias.
///
/// # Errors
///
/// A sentence listing the modules when the name is not one.
pub fn parse_module(text: &str) -> Result<Module, String> {
    let lower = text.to_ascii_lowercase();
    let named = match lower.as_str() {
        "machines" | "infra" => Some(Module::Infra),
        "addresses" | "dns" => Some(Module::Network),
        "network" | "networking" => Some(Module::Networking),
        "alerts" | "monitoring" => Some(Module::Monitoring),
        "tools" | "services" => Some(Module::Services),
        _ => None,
    };
    named.or_else(|| Module::from_slug(&lower)).ok_or_else(|| {
        let all: Vec<&str> = Module::ALL.iter().map(|m| m.slug()).collect();
        format!("{text:?} is not a module: {}", all.join(", "))
    })
}

impl Command {
    /// The module whose screen and JSON this command shows, if any.
    #[must_use]
    pub fn module(&self) -> Option<Module> {
        Some(match self {
            Command::Status => Module::Overview,
            Command::Apps => Module::Apps,
            Command::Infra => Module::Infra,
            Command::Storage => Module::Storage,
            Command::Monitoring => Module::Monitoring,
            Command::Media => Module::Media,
            Command::Code { .. } => Module::Code,
            Command::Ml => Module::Ml,
            Command::Vault => Module::Vault,
            Command::Agents { command: None } => Module::Agents,
            Command::Security { command: None } => Module::Security,
            Command::Dns => Module::Network,
            Command::Networking => Module::Networking,
            Command::Services => Module::Services,
            _ => return None,
        })
    }
}

/// The command that shows a module, as typed on the command line.
#[must_use]
pub fn module_command(module: Module) -> &'static str {
    match module {
        Module::Overview => "status",
        Module::Infra => "machines",
        Module::Network => "addresses",
        Module::Networking => "network",
        Module::Services => "tools",
        other => other.slug(),
    }
}

/// The JSON API path of a module's data.
#[must_use]
pub fn module_api_path(module: Module) -> String {
    format!("api/v1/{}", module.slug())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(std::iter::once("paapeos").chain(args.iter().copied())).unwrap()
    }

    #[test]
    fn the_command_line_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn global_options_go_anywhere() {
        let cli = parse(&[
            "infra",
            "--json",
            "--lang",
            "pt-BR",
            "--url",
            "https://x.example",
        ]);
        assert!(cli.global.json);
        assert_eq!(cli.global.lang, Some(Lang::Pt));
        assert_eq!(cli.global.url.as_deref(), Some("https://x.example"));
        assert!(matches!(cli.command, Command::Infra));
        assert!(Cli::try_parse_from(["paapeos", "infra", "--lang", "de"]).is_err());
    }

    /// Its `--lang` is every command's too: both have to read one value.
    #[test]
    fn a_television_package_takes_a_language_and_a_name() {
        for pack in ["pack", "pack-android"] {
            let cli = parse(&[
                "tv",
                pack,
                "--module",
                "dist",
                "--lang",
                "pt-BR",
                "--name",
                "Living room",
            ]);
            let Command::Tv {
                command:
                    TvCommand::Pack { lang, name, .. } | TvCommand::PackAndroid { lang, name, .. },
            } = cli.command
            else {
                panic!("not tv {pack}");
            };
            assert_eq!((lang, cli.global.lang), (Some(Lang::Pt), Some(Lang::Pt)));
            assert_eq!(name.as_deref(), Some("Living room"));
        }
    }

    #[test]
    fn the_tasks_time_limit_is_not_the_requests() {
        let read = |before: &[&str], after: &[&str]| {
            let run = ["tasks", "run", "--profile", "builds"];
            let line = [&["paapeos"], before, &run, after].concat();
            let cli = Cli::read(line).unwrap();
            let Command::Tasks {
                command: TasksCommand::Run(run),
            } = cli.command
            else {
                panic!("not tasks run");
            };
            (cli.global.timeout, run.timeout, run.command)
        };
        let (request, task, _) = read(&[], &["--timeout", "2h", "--", "make"]);
        assert_eq!((request, task), (None, Some(7200)));
        let (request, task, _) = read(&["--timeout", "30"], &["--", "make"]);
        assert_eq!((request, task), (Some(30), None));
        let (request, task, _) = read(&["--timeout", "30"], &["--timeout=2h", "--", "make"]);
        assert_eq!((request, task), (Some(30), Some(7200)));
        // What follows `--` is the program's.
        let (request, task, command) = read(&[], &["--", "curl", "--timeout", "5"]);
        assert_eq!((request, task), (None, None));
        assert_eq!(command, ["curl", "--timeout", "5"]);
    }

    #[test]
    fn the_address_of_a_service_is_never_the_servers() {
        let read = |args: &[&str]| {
            let cli = Cli::read(std::iter::once("paapeos").chain(args.iter().copied())).unwrap();
            let Command::Settings {
                command:
                    Some(SettingsCommand::Service {
                        service_url,
                        service_token_file,
                        ..
                    }),
                version,
            } = cli.command
            else {
                panic!("not settings service");
            };
            (cli.global, service_url, service_token_file, version)
        };
        // As the reference documents it, with the server in the configuration.
        let (server, url, file, _) = read(&[
            "settings",
            "service",
            "films",
            "--url",
            "http://192.0.2.21:32400",
            "--token-file=/srv/paapeos/films.token",
            "--json",
        ]);
        assert_eq!((server.url, server.token_file), (None, None));
        assert!(server.json);
        assert_eq!(url.as_deref(), Some("http://192.0.2.21:32400"));
        assert_eq!(file.as_deref(), Some("/srv/paapeos/films.token"));
        // Both named: each keeps its own.
        let (server, url, file, version) = read(&[
            "--url",
            "https://paapeos.homelab.example",
            "--token-file",
            "/home/ana/operator.token",
            "settings",
            "--version",
            "7",
            "service",
            "wiki",
            "--url",
            "https://wiki.example.org",
        ]);
        assert_eq!(
            server.url.as_deref(),
            Some("https://paapeos.homelab.example")
        );
        assert_eq!(
            server.token_file,
            Some(PathBuf::from("/home/ana/operator.token"))
        );
        assert_eq!(url.as_deref(), Some("https://wiki.example.org"));
        assert_eq!(file, None);
        assert_eq!(version, Some(7));
        // Only the server named: the service is not given its address, nor
        // the file of the operator's credential.
        let (server, url, file, _) = read(&[
            "--url",
            "https://paapeos.homelab.example",
            "--token-file",
            "/home/ana/operator.token",
            "settings",
            "service",
            "wiki",
            "--name",
            "Wiki",
        ]);
        assert!(server.url.is_some() && server.token_file.is_some());
        assert_eq!((url, file), (None, None));
        // "" sends no credential, as its help says.
        let (_, _, file, _) = read(&["settings", "service", "wiki", "--token-file", ""]);
        assert_eq!(file.as_deref(), Some(""));
        // Every other command reads its line as before.
        let line = ["paapeos", "infra", "--url", "https://x.example"];
        let cli = Cli::read(line).unwrap();
        assert_eq!(cli.global.url.as_deref(), Some("https://x.example"));
        assert!(Cli::read(["paapeos", "settings", "service"]).is_err());
        let line =
            "paapeos tasks run --profile small --url https://x.example -- settings service --url y";
        let cli = Cli::read(line.split(' ')).unwrap();
        assert_eq!(cli.global.url.as_deref(), Some("https://x.example"));
    }

    #[test]
    fn restart_reads_namespace_kind_and_name() {
        let cli = parse(&["restart", "web/Deployment/site", "--yes"]);
        let Command::Restart { target, yes } = cli.command else {
            panic!("not restart");
        };
        assert!(yes);
        assert_eq!(target.kind, WorkloadKind::Service);
        assert_eq!(target.to_string(), "web/service/site");
        let named = parse_target("lab/web/per_machine/agent").unwrap();
        assert_eq!(named.workload, WorkloadRef::new("lab", "web", "agent"));
        assert_eq!(named.to_string(), "lab/web/per_machine/agent");
        assert!(parse_target("/web/service/site").is_err());
        assert_eq!(
            parse_workload("lab/web/site").unwrap(),
            WorkloadRef::new("lab", "web", "site")
        );
        assert!(parse_workload("lab/../site").is_err());
        assert!(parse_workload("web/site").is_err());
        assert!(parse_target("web/site").is_err());
        assert!(parse_target("web/pod/site").is_err());
        assert!(parse_target("/deployment/site").is_err());
        assert!(parse_target("a/b/c/d").is_err());
    }

    #[test]
    fn modules_and_their_commands() {
        assert_eq!(parse_module("ML"), Ok(Module::Ml));
        assert!(parse_module("nope").unwrap_err().contains("overview"));
        let cli = parse(&["network"]);
        assert_eq!(cli.command.module(), Some(Module::Networking));
        assert_eq!(module_command(Module::Network), "addresses");
        assert_eq!(module_command(Module::Overview), "status");
        // The old words still work as hidden aliases.
        for (old, module) in [
            ("infra", Module::Infra),
            ("dns", Module::Network),
            ("networking", Module::Networking),
            ("services", Module::Services),
        ] {
            assert_eq!(parse(&[old]).command.module(), Some(module));
        }
        assert_eq!(parse_module("machines"), Ok(Module::Infra));
        assert_eq!(parse_module("addresses"), Ok(Module::Network));
        assert_eq!(parse_module("network"), Ok(Module::Networking));
        assert_eq!(parse_module("tools"), Ok(Module::Services));
        assert_eq!(parse_module("alerts"), Ok(Module::Monitoring));
        for (old, module) in [
            ("infra", Module::Infra),
            ("dns", Module::Network),
            ("networking", Module::Networking),
            ("services", Module::Services),
        ] {
            assert_eq!(parse_module(old), Ok(module));
        }
        for module in Module::ALL {
            let cli = parse(&[module_command(module)]);
            if module.slug() == "pool" {
                // The pool has commands of its own; alone, `paapeos pool`
                // draws its summary from the pool's JSON.
                assert!(matches!(cli.command, Command::Pool { command: None }));
                continue;
            }
            assert_eq!(cli.command.module(), Some(module));
        }
    }

    #[test]
    fn call_takes_an_optional_tool_and_arguments() {
        let cli = parse(&["call"]);
        assert!(matches!(cli.command, Command::Call { tool: None, .. }));
        let cli = parse(&["call", "restart_workload", "{\"a\":1}"]);
        let Command::Call { tool, arguments } = cli.command else {
            panic!("not call");
        };
        assert_eq!(tool.as_deref(), Some("restart_workload"));
        assert_eq!(arguments.as_deref(), Some("{\"a\":1}"));
    }

    #[test]
    fn device_invite_requires_a_human_role_and_a_name() {
        for name in ["devices", "sessions"] {
            assert!(Cli::try_parse_from([
                "paapeos", name, "invite", "--name", "Pocket", "--role", "operator"
            ])
            .is_ok());
            assert!(
                Cli::try_parse_from(["paapeos", name, "invite", "--role", "operator"]).is_err()
            );
            assert!(Cli::try_parse_from([
                "paapeos", name, "invite", "--name", "Pocket", "--role", "machine"
            ])
            .is_err());
        }
    }

    #[test]
    fn device_api_approval_and_sessions_alias() {
        for command in ["devices", "sessions"] {
            assert!(Cli::try_parse_from(["paapeos", command, "approve", "BCDF-GHJK"]).is_ok());
            assert!(Cli::try_parse_from([
                "paapeos",
                command,
                "approve",
                "BCDF-GHJK",
                "--role",
                "operator",
                "--remember"
            ])
            .is_ok());
            assert!(Cli::try_parse_from([
                "paapeos",
                command,
                "approve",
                "BCDF-GHJK",
                "--role",
                "machine"
            ])
            .is_err());
            assert!(Cli::try_parse_from(["paapeos", command, "list"]).is_ok());
            assert!(Cli::try_parse_from(["paapeos", command, "revoke", "abcd"]).is_ok());
        }
    }

    #[test]
    fn sessions_list_and_revoke_one() {
        assert!(matches!(
            parse(&["sessions", "list"]).command,
            Command::Sessions {
                action: Some(SessionsAction::List)
            }
        ));
        match parse(&["sessions", "revoke", "0123abcd"]).command {
            Command::Sessions {
                action: Some(SessionsAction::Revoke { id }),
            } => assert_eq!(id, "0123abcd"),
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(
            parse(&["sessions", "revoke-idle"]).command,
            Command::Sessions {
                action: Some(SessionsAction::RevokeIdle { yes: false })
            }
        ));
        assert!(matches!(
            parse(&["sessions", "revoke-idle", "--yes"]).command,
            Command::Sessions {
                action: Some(SessionsAction::RevokeIdle { yes: true })
            }
        ));
        assert!(Cli::try_parse_from(["paapeos", "sessions", "revoke"]).is_err());
    }

    #[test]
    fn code_and_files_and_notifications_take_the_new_options() {
        let Command::Code { tab, filter } =
            parse(&["code", "--tab", "repositories", "--filter", "notes"]).command
        else {
            panic!("not code");
        };
        assert_eq!(
            tab,
            Some(paapeos_core::shell::launcher::CodeTab::Repositories)
        );
        assert_eq!(filter.as_deref(), Some("notes"));
        assert!(Cli::try_parse_from(["paapeos", "code", "--tab", "other"]).is_err());
        assert!(matches!(
            parse(&["files", "get", "ana:docs", "--zip", "-o", "docs.zip"]).command,
            Command::Files {
                command: Some(FilesCommand::Get { zip: true, .. })
            }
        ));
        assert!(matches!(
            parse(&["notifications", "not-me", "appr-1", "--yes"]).command,
            Command::Notifications {
                command: Some(NotificationsCommand::NotMe { yes: true, .. })
            }
        ));
    }

    #[test]
    fn login_approves_this_device_or_asks_for_a_token() {
        assert!(matches!(
            parse(&["login"]).command,
            Command::Login {
                user: None,
                device: false,
                prompt: false
            }
        ));
        assert!(matches!(
            parse(&["login", "--device"]).command,
            Command::Login { device: true, .. }
        ));
        assert!(matches!(
            parse(&["login", "--prompt"]).command,
            Command::Login { prompt: true, .. }
        ));
        assert!(Cli::try_parse_from(["paapeos", "login", "--device", "--prompt"]).is_err());
        assert!(matches!(
            parse(&["login", "--user", "ana"]).command,
            Command::Login { user: Some(user), .. } if user == "ana"
        ));
        assert!(Cli::try_parse_from(["paapeos", "login", "--user", "ana", "--device"]).is_err());
    }

    #[test]
    fn pool_commands_read_ids_durations_and_labels() {
        let cli = parse(&["pool"]);
        assert!(matches!(cli.command, Command::Pool { command: None }));
        let cli = parse(&["pool", "ls"]);
        assert!(matches!(
            cli.command,
            Command::Pool {
                command: Some(PoolCommand::Machines)
            }
        ));
        let cli = parse(&["pool", "enroll", "--ttl", "30m", "--note", "attic"]);
        let Command::Pool {
            command:
                Some(PoolCommand::Enroll {
                    ttl,
                    note,
                    server,
                    machine,
                    phone: false,
                }),
        } = cli.command
        else {
            panic!("not enroll");
        };
        assert_eq!(
            (ttl, note.as_deref(), server, machine),
            (Some(1800), Some("attic"), None, None)
        );
        let cli = parse(&["pool", "enroll", "--machine", "3"]);
        let Command::Pool {
            command: Some(PoolCommand::Enroll { machine, .. }),
        } = cli.command
        else {
            panic!("not enroll");
        };
        assert_eq!(machine, Some(MachineId(3)));
        let cli = parse(&["pool", "label", "3", "zone=attic", "old-"]);
        let Command::Pool {
            command: Some(PoolCommand::Label { id, changes }),
        } = cli.command
        else {
            panic!("not label");
        };
        assert_eq!(id, MachineId(3));
        assert_eq!(
            changes,
            [
                LabelChange::Set("zone".into(), "attic".into()),
                LabelChange::Remove("old".into())
            ]
        );
        assert!(Cli::try_parse_from(["paapeos", "pool", "label", "3"]).is_err());
        assert!(Cli::try_parse_from(["paapeos", "pool", "drain", "builder"]).is_err());
        let cli = parse(&["pool", "remove", "3", "-y"]);
        assert!(matches!(
            cli.command,
            Command::Pool {
                command: Some(PoolCommand::Remove { yes: true, .. })
            }
        ));
    }

    #[test]
    fn tasks_commands_and_the_command_after_the_dashes() {
        let cli = parse(&["tasks", "ls", "--active", "--before", "40"]);
        let Command::Tasks {
            command:
                TasksCommand::List {
                    active,
                    limit,
                    before,
                },
        } = cli.command
        else {
            panic!("not list");
        };
        assert!(active);
        assert_eq!((limit, before), (50, Some(TaskId(40))));
        let cli = parse(&[
            "tasks",
            "run",
            "--profile",
            "builds",
            "--cpu",
            "2",
            "--memory",
            "4G",
            "--label",
            "trust=builds",
            "--",
            "make",
            "--jobs",
            "4",
        ]);
        let Command::Tasks {
            command: TasksCommand::Run(args),
        } = cli.command
        else {
            panic!("not run");
        };
        assert_eq!(args.profile, "builds");
        assert_eq!(args.cpu, Some(2000));
        assert_eq!(args.memory, Some(4 << 30));
        assert_eq!(args.labels, [("trust".to_string(), "builds".to_string())]);
        assert_eq!(args.command, ["make", "--jobs", "4"]);
        assert_eq!(args.retry, RetryArg::Never);
        assert!(!args.follow);
        let cli = parse(&["tasks", "logs", "7", "-f"]);
        assert!(matches!(
            cli.command,
            Command::Tasks {
                command: TasksCommand::Logs {
                    id: TaskId(7),
                    follow: true
                }
            }
        ));
        for wrong in [
            &[
                "tasks",
                "run",
                "--profile",
                "p",
                "--gpu-vendor",
                "nvidia",
                "--",
                "x",
            ][..],
            &["tasks", "run", "--profile", "p", "--cpu", "lots", "--", "x"],
            &[
                "tasks",
                "run",
                "--profile",
                "p",
                "--arch",
                "pdp11",
                "--",
                "x",
            ],
            &["tasks", "cancel", "seven"],
        ] {
            assert!(
                Cli::try_parse_from(std::iter::once("paapeos").chain(wrong.iter().copied()))
                    .is_err(),
                "{wrong:?}"
            );
        }
    }

    #[test]
    fn the_interface_opens_on_a_module_or_the_pool() {
        assert_eq!(parse_tab("pool"), Ok(Tab::Pool));
        assert_eq!(parse_tab("Infra"), Ok(Tab::Module(Module::Infra)));
        for (name, module) in [
            ("machines", Module::Infra),
            ("addresses", Module::Network),
            ("network", Module::Networking),
            ("alerts", Module::Monitoring),
            ("tools", Module::Services),
        ] {
            assert_eq!(parse_tab(name), Ok(Tab::Module(module)), "{name}");
        }
        assert!(parse_tab("nope").unwrap_err().contains("pool"));
        let cli = parse(&["tui", "--module", "pool"]);
        assert!(matches!(
            cli.command,
            Command::Tui {
                module: Some(Tab::Pool),
                ..
            }
        ));
    }

    #[test]
    fn completions_name_every_shell() {
        for shell in ["bash", "zsh", "fish", "powershell"] {
            assert!(Cli::try_parse_from(["paapeos", "completions", shell]).is_ok());
        }
    }
}
