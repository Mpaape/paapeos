//! `paapeos-agent`: joins this machine to a paapeOS pool and runs the
//! tasks the scheduler places on it. See the crate's README.

use anyhow::{bail, Context as _};
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use paapeos_agent::android::{self, Refused, Termux};
use paapeos_agent::exec::EngineKind;
use paapeos_agent::facts::{self, Announce};
use paapeos_agent::setup::{self, client, JoinOptions, RunOptions};
use paapeos_agent::status::Status;
use paapeos_agent::{identity, AgentError, AgentPaths, State};
use paapeos_core::model::time::{now_unix, rfc3339};
use paapeos_core::pool::Registration;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// The exit code when the server refuses the machine's credential: a
/// service manager should not restart the agent then (it needs a new
/// enrolment), so the example unit lists it in `RestartPreventExitStatus`.
const EXIT_REVOKED: i32 = 3;

/// The command line of the agent.
#[derive(Parser)]
#[command(name = "paapeos-agent", version, about = "paapeOS machine agent")]
struct Cli {
    /// The agent's directory: its state (the machine credential), scratch
    /// directories, secrets and bundles. The system's per-user data
    /// directory when not given.
    #[arg(long, global = true, env = "PAAPEOS_AGENT_DIR")]
    dir: Option<PathBuf>,
    /// What to do.
    #[command(subcommand)]
    command: Command,
}

/// The agent's commands.
#[derive(Subcommand)]
enum Command {
    /// Join a pool with a single-use enrolment token, and keep the
    /// machine's credential.
    Join(JoinArgs),
    /// Work: heartbeats, take attempts, run them, report. Stops on Ctrl-C
    /// or SIGTERM, giving what runs its grace period.
    Run(RunArgs),
    /// Show what this agent joined and what it is doing.
    Status {
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Forget the credential (and, with an operator token, remove the
    /// machine from the pool first).
    Leave {
        /// An operator's API token, to remove the machine on the server.
        #[arg(long, env = "PAAPEOS_TOKEN", hide_env_values = true)]
        operator_token: Option<String>,
    },
    /// Print what this machine would announce to the pool, as JSON.
    Facts,
    /// Install this agent as a service of this system (systemd or `OpenRC`
    /// on Linux, launchd on macOS, a Windows service), join the pool and
    /// start it. Running it again upgrades it. As root or administrator.
    /// On Android, in Termux and without root: join the pool and write the
    /// script Termux:Boot runs when the phone starts.
    Install(InstallArgs),
    /// Remove the service and its binary; the credential and the account
    /// stay unless `--purge` is given. As root or administrator. On Android
    /// remove the script Termux:Boot runs.
    Uninstall {
        /// Also delete the agent's directory (its credential) and its
        /// account.
        #[arg(long)]
        purge: bool,
        /// Print the plan and change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Run as a Windows service (the service control manager starts this).
    #[command(hide = true)]
    Service(RunArgs),
    /// Write the manual pages, one per command, into a directory.
    Man {
        /// The directory; made when it does not exist.
        #[arg(value_name = "DIR")]
        dir: PathBuf,
    },
}

/// Options of `join`.
#[derive(clap::Args)]
struct JoinArgs {
    /// The server's address, such as `https://paapeos.example.org`.
    #[arg(long)]
    url: String,
    /// The enrolment token an operator created (`POST
    /// /api/v1/pool/enrolments`). Prefer the environment variable, which
    /// stays out of the shell's history.
    #[arg(long, env = "PAAPEOS_ENROLMENT_TOKEN", hide_env_values = true)]
    token: String,
    /// How the machine describes itself.
    #[command(flatten)]
    describe: Describe,
}

/// Options of `install`.
#[derive(clap::Args)]
struct InstallArgs {
    /// The server's address, such as `https://paapeos.example.org`; needed
    /// to join, not to upgrade an agent that joined.
    #[arg(long)]
    url: Option<String>,
    /// The enrolment token an operator created; needed to join, not to
    /// upgrade. Prefer the environment variable. It is handed to the join
    /// through the environment, never in an argument, a unit or a file.
    #[arg(long, env = "PAAPEOS_ENROLMENT_TOKEN", hide_env_values = true)]
    token: Option<String>,
    /// How the machine describes itself, as with `join`.
    #[command(flatten)]
    describe: Describe,
    /// Print the plan and change nothing.
    #[arg(long)]
    dry_run: bool,
}

/// How a joining machine describes itself (`join` and `install`).
#[derive(clap::Args)]
struct Describe {
    /// The machine's name in the pool; made from the host name when not
    /// given.
    #[arg(long)]
    name: Option<String>,
    /// A label the machine announces, `key=value`, repeatable. Keys go
    /// under `self.` (`zone=attic` is `self.zone`): only an operator gives
    /// the labels a policy trusts. A tool is announced the same way:
    /// `tool.cargo=1.100` is `self.tool.cargo`.
    #[arg(long = "label", value_name = "KEY=VALUE")]
    labels: Vec<String>,
    /// The most attempts the machine runs at once (one per processor when
    /// not given).
    #[arg(long)]
    max_tasks: Option<u32>,
    /// The group of machines whose scratch space is the same storage.
    #[arg(long)]
    storage_group: Option<String>,
    /// A certificate authority (PEM file) to trust for the server, besides
    /// the usual ones.
    #[arg(long)]
    ca: Option<PathBuf>,
    /// The machine's physical identity, for systems whose own id is not
    /// unique (cloned virtual machines): any text, hashed.
    #[arg(long)]
    identity: Option<String>,
    /// A GPU the agent cannot detect (on Windows and macOS, and any that is
    /// not NVIDIA's on Linux), repeatable:
    /// `id=0,name=TEXT,vendor=TEXT,memory=24GiB`; only `id` is required. A
    /// declared GPU replaces a detected one of the same id.
    #[arg(long = "gpu", value_name = "SPEC")]
    gpus: Vec<String>,
    /// The machine is a phone: the server's `[pool.power]` rules it (no
    /// work while unplugged, hot or low), and only tasks of a profile that
    /// allows phones run on it. On Android it is one without saying so.
    #[arg(long)]
    phone: bool,
}

impl Describe {
    /// The same options as arguments of `join`, for the join an install
    /// runs.
    fn to_args(&self) -> anyhow::Result<Vec<String>> {
        let mut args = Vec::new();
        let mut push = |flag: &str, value: String| {
            args.push(flag.to_string());
            args.push(value);
        };
        if let Some(name) = &self.name {
            push("--name", name.clone());
        }
        for label in &self.labels {
            push("--label", label.clone());
        }
        if let Some(max) = self.max_tasks {
            push("--max-tasks", max.to_string());
        }
        if let Some(group) = &self.storage_group {
            push("--storage-group", group.clone());
        }
        if let Some(ca) = &self.ca {
            let ca = ca
                .canonicalize()
                .with_context(|| format!("cannot read {}", ca.display()))?;
            push("--ca", ca.to_string_lossy().into_owned());
        }
        if let Some(identity) = &self.identity {
            push("--identity", identity.clone());
        }
        for gpu in &self.gpus {
            push("--gpu", gpu.clone());
        }
        if self.phone {
            args.push("--phone".to_string());
        }
        Ok(args)
    }
}

/// Which container engine the agent offers tasks.
#[derive(Clone, Copy, ValueEnum)]
enum EngineChoice {
    /// Podman if it answers, else Docker.
    Auto,
    /// Podman only.
    Podman,
    /// Docker only.
    Docker,
    /// No container runner.
    None,
}

impl EngineChoice {
    fn kinds(self) -> &'static [EngineKind] {
        match self {
            EngineChoice::Auto => &[EngineKind::Podman, EngineKind::Docker],
            EngineChoice::Podman => &[EngineKind::Podman],
            EngineChoice::Docker => &[EngineKind::Docker],
            EngineChoice::None => &[],
        }
    }
}

/// Options of `run`.
#[derive(clap::Args)]
struct RunArgs {
    /// How long an attempt asked to stop (cancelled, or the agent stopping)
    /// has before it is killed.
    #[arg(long, default_value_t = 10)]
    grace_seconds: u64,
    /// The container engine to offer tasks.
    #[arg(long, value_enum, default_value_t = EngineChoice::Auto)]
    container_engine: EngineChoice,
    /// Where input bundles are looked up (`sha256-<digest>.tar`); `bundles`
    /// in the agent's directory when not given.
    #[arg(long)]
    bundles: Option<PathBuf>,
    /// The most output of one attempt kept waiting for the server.
    #[arg(long, default_value_t = paapeos_agent::logs::PENDING_DEFAULT_BYTES)]
    log_buffer_bytes: usize,
}

fn main() {
    // The same stack on every system: Windows gives the first thread one
    // mebibyte, Linux and macOS eight (issue 61).
    let code = paapeos_core::stack::on_program_stack(program).unwrap_or_else(|error| {
        eprintln!("error: cannot start: {error}");
        1
    });
    std::process::exit(code);
}

/// What the program does, on a thread with the program's stack; its exit
/// code.
fn program() -> i32 {
    let cli = Cli::parse();
    // Android has no service manager: there `dispatch` installs.
    let service_manager = !cfg!(target_os = "android");
    let cli = match cli.command {
        Command::Install(args) if service_manager => std::process::exit(install(&args)),
        Command::Uninstall { purge, dry_run } if service_manager => {
            std::process::exit(uninstall(purge, dry_run))
        }
        Command::Service(args) => std::process::exit(service(cli.dir, args)),
        command => Cli {
            dir: cli.dir,
            command,
        },
    };
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    work(cli, Stop::Signals)
}

/// What tells `run` to stop.
enum Stop {
    /// Ctrl-C, SIGTERM, and on Windows the console's own events.
    Signals,
    /// The Windows service control manager.
    #[cfg_attr(not(windows), allow(dead_code))]
    Service(std::sync::mpsc::Receiver<()>),
}

/// Runs a command of the agent and returns its exit code.
fn work(cli: Cli, stop: Stop) -> i32 {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("error: cannot start: {error}");
            return 1;
        }
    };
    let service = matches!(stop, Stop::Service(_));
    let result = runtime.block_on(dispatch(cli, stop));
    // Whatever is still running (a report that cannot be delivered) is
    // abandoned: the server settles it by its lease.
    runtime.shutdown_timeout(Duration::from_secs(1));
    match result {
        Ok(()) => 0,
        Err(error) => {
            if service {
                // A service has no terminal: its log says why it stopped.
                tracing::error!("{error:#}");
            } else {
                eprintln!("error: {error:#}");
            }
            if error.downcast_ref::<AgentError>().is_some() {
                EXIT_REVOKED
            } else if error.downcast_ref::<Refused>().is_some() {
                paapeos_service::cli::EXIT_REFUSED
            } else {
                1
            }
        }
    }
}

/// The variable that hands the enrolment token to `join`.
const ENROLMENT_ENV: &str = "PAAPEOS_ENROLMENT_TOKEN";

/// The agent as a service of the system: the units come from `deploy/`.
fn service_description() -> paapeos_service::Description {
    paapeos_service::Description {
        name: "paapeos-agent",
        summary: "paapeOS machine agent",
        program: "paapeos-agent",
        systemd_unit: include_str!("../../../deploy/agent/paapeos-agent.service"),
        openrc_script: include_str!("../../../deploy/agent/paapeos-agent.openrc"),
        launchd_plist: include_str!("../../../deploy/agent/paapeos-agent.plist"),
        systemd_dynamic_user: false,
        config: None,
        marker: Some("state.toml"),
        stop_timeout: Duration::from_secs(60),
        windows_args: |layout| {
            vec![
                "--dir".into(),
                layout.data.to_string_lossy().into_owned(),
                "service".into(),
                "--grace-seconds".into(),
                "10".into(),
            ]
        },
        by_hand: |layout| {
            format!(
                "{} --dir {} run (after `join` with the same --dir)",
                layout.binary.display(),
                layout.data.display()
            )
        },
    }
}

/// How to look at the installed agent.
fn after_install(layout: &paapeos_service::Layout) -> Vec<String> {
    let sudo = if cfg!(windows) { "" } else { "sudo " };
    vec![format!(
        "See what it does with: {sudo}paapeos-agent --dir \"{}\" status",
        layout.data.display()
    )]
}

/// `paapeos-agent install`.
fn install(args: &InstallArgs) -> i32 {
    use paapeos_service::cli::{self, Action, Request};
    use paapeos_service::{Refusal, Secret, Setup};
    let extra = match args.describe.to_args() {
        Ok(extra) => extra,
        Err(error) => {
            eprintln!("error: {error:#}; nothing was changed");
            return cli::EXIT_REFUSED;
        }
    };
    let description = service_description();
    let setup = |layout: &paapeos_service::Layout,
                 facts: &paapeos_service::Facts|
     -> Result<Option<Setup>, Refusal> {
        match (&args.url, &args.token, facts.marker_exists) {
            (Some(url), Some(_), _) => {
                let mut join = vec![
                    "--dir".to_string(),
                    layout.data.to_string_lossy().into_owned(),
                    "join".into(),
                    "--url".into(),
                    url.clone(),
                ];
                join.extend(extra.iter().cloned());
                Ok(Some(Setup {
                    args: join,
                    secret_env: ENROLMENT_ENV,
                }))
            }
            (None, Some(_), _) => Err(Refusal::Other(
                "give --url with the enrolment token; nothing was changed".into(),
            )),
            (_, None, true) => Ok(None),
            (_, None, false) => Err(Refusal::Other(format!(
                "this machine has not joined a pool ({} has no state.toml): give --url and the \
                 enrolment token in {ENROLMENT_ENV}; nothing was changed",
                layout.data.display()
            ))),
        }
    };
    let secrets: Vec<Secret<'_>> = args
        .token
        .iter()
        .map(|value| Secret {
            env: ENROLMENT_ENV,
            value,
        })
        .collect();
    cli::run(
        &Request {
            command: "paapeos-agent install",
            description: &description,
            config: None,
            dry_run: args.dry_run,
            after: &after_install,
        },
        &Action::Install {
            setup: &setup,
            secrets: &secrets,
        },
    )
}

/// `paapeos-agent uninstall`.
fn uninstall(purge: bool, dry_run: bool) -> i32 {
    use paapeos_service::cli::{self, Action, Request};
    let description = service_description();
    let code = cli::run(
        &Request {
            command: "paapeos-agent uninstall",
            description: &description,
            config: None,
            dry_run,
            after: &|_| Vec::new(),
        },
        &Action::Uninstall { purge },
    );
    if code == cli::EXIT_DONE && !dry_run {
        println!("{STAYS_IN_THE_POOL}");
    }
    code
}

/// What an uninstall leaves on the server.
const STAYS_IN_THE_POOL: &str =
    "The machine stays in the pool until an operator removes it (paapeos pool remove <id>).";

/// `paapeos-agent install` in `termux`: joins with the address and token
/// given, then writes the script that starts `agent` with the phone.
async fn install_in_termux(
    termux: &Termux,
    agent: &std::path::Path,
    paths: &AgentPaths,
    args: InstallArgs,
) -> anyhow::Result<()> {
    let boot = termux.boot_file();
    let joining = match (args.url, args.token) {
        (Some(url), Some(token)) => Some(JoinArgs {
            url,
            token,
            describe: args.describe,
        }),
        (None, Some(_)) => bail!(Refused("give --url with the enrolment token".into())),
        (_, None) if State::load(&paths.state_file())?.is_some() => None,
        (_, None) => bail!(Refused(format!(
            "this machine has not joined a pool ({} does not exist): give --url and the \
             enrolment token in {ENROLMENT_ENV}",
            paths.state_file().display()
        ))),
    };
    if args.dry_run {
        if let Some(joining) = &joining {
            println!(
                "Would join {} and keep the credential in {}.",
                joining.url,
                paths.state_file().display()
            );
        }
        println!("Would write {}:\n", boot.display());
        print!("{}", termux.boot_script(agent, paths));
        return Ok(());
    }
    if let Some(joining) = joining {
        let state = join_pool(paths, joining).await?;
        println!(
            "Joined {} as {} (machine {}).",
            state.server, state.name, state.machine
        );
    }
    termux.install(agent, paths).with_context(|| {
        format!(
            "cannot write {} (the machine joined: run install again without a token)",
            boot.display()
        )
    })?;
    println!(
        "Wrote {0}. Termux:Boot runs it when the phone starts: install that app and open it once.\n\
         Start the agent now, or again after an upgrade, with: sh {0}\n\
         Its log is {1}",
        boot.display(),
        android::log_file(paths).display()
    );
    Ok(())
}

/// `paapeos-agent uninstall` in `termux`.
fn uninstall_in_termux(
    termux: &Termux,
    paths: &AgentPaths,
    purge: bool,
    dry_run: bool,
) -> anyhow::Result<()> {
    let boot = termux.boot_file();
    if dry_run {
        println!("Would remove {}.", boot.display());
        if purge {
            println!(
                "Would delete the credential and everything else the agent keeps in {}.",
                paths.root().display()
            );
        }
        return Ok(());
    }
    // A running agent would write again what is deleted under it.
    let _lock = if purge && paths.root().exists() {
        Some(lock(paths).map_err(|error| Refused(format!("{error}: stop it first")))?)
    } else {
        None
    };
    if termux
        .uninstall()
        .with_context(|| format!("cannot remove {}", boot.display()))?
    {
        println!("Removed {}.", boot.display());
    } else {
        println!("There was no {}.", boot.display());
    }
    if purge {
        android::purge(paths)
            .with_context(|| format!("cannot delete all of {}", paths.root().display()))?;
        println!("Deleted what the agent kept in {}.", paths.root().display());
    } else {
        println!("An agent that runs now goes on until it is stopped.");
    }
    println!("{STAYS_IN_THE_POOL}");
    Ok(())
}

/// `paapeos-agent service`: what the Windows service control manager
/// starts. The agent logs to `agent.log` in its directory, from the start
/// of this run.
#[cfg(windows)]
fn service(dir: Option<PathBuf>, args: RunArgs) -> i32 {
    use std::sync::{Mutex, OnceLock};
    type ServiceWork = (Option<PathBuf>, RunArgs);
    static WORK: OnceLock<Mutex<Option<ServiceWork>>> = OnceLock::new();
    fn body(stop: std::sync::mpsc::Receiver<()>) -> i32 {
        let taken = WORK
            .get()
            .and_then(|work| work.lock().ok().and_then(|mut work| work.take()));
        let Some((dir, args)) = taken else {
            return 1;
        };
        // The service control manager's thread has one mebibyte of stack:
        // the agent runs on one with the program's stack (issue 61).
        paapeos_core::stack::on_program_stack(|| {
            work(
                Cli {
                    dir,
                    command: Command::Run(args),
                },
                Stop::Service(stop),
            )
        })
        .unwrap_or_else(|error| {
            tracing::error!("cannot start: {error}");
            1
        })
    }
    if let Some(dir) = &dir {
        let _ = std::fs::create_dir_all(dir);
        if let Ok(log) = std::fs::File::create(dir.join("agent.log")) {
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_writer(std::sync::Mutex::new(log))
                .init();
        }
    }
    let hint = Duration::from_secs(args.grace_seconds + 20);
    let _ = WORK.set(Mutex::new(Some((dir, args))));
    match paapeos_service::windows::run("paapeos-agent", hint, body) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("error: {error}");
            1
        }
    }
}

#[cfg(not(windows))]
fn service(_dir: Option<PathBuf>, _args: RunArgs) -> i32 {
    eprintln!(
        "error: `paapeos-agent service` is what the Windows service control manager runs; \
         use `paapeos-agent run` here"
    );
    1
}

async fn dispatch(cli: Cli, stop: Stop) -> anyhow::Result<()> {
    let root = match cli.dir {
        Some(dir) => dir,
        None => AgentPaths::default_root()
            .context("this system has no data directory: give one with --dir")?,
    };
    let paths = AgentPaths::new(root);
    match cli.command {
        Command::Join(args) => join(&paths, args).await,
        Command::Run(args) => run(&paths, args, stop).await,
        Command::Status { json } => status(&paths, json).await,
        Command::Leave { operator_token } => leave(&paths, operator_token).await,
        Command::Facts => {
            let registration = registration_for_facts(&paths).await;
            println!("{}", serde_json::to_string_pretty(&registration)?);
            Ok(())
        }
        Command::Man { dir } => {
            std::fs::create_dir_all(&dir)?;
            Ok(clap_mangen::generate_to(Cli::command(), &dir)?)
        }
        // Only Android comes here with these two: see `program`.
        Command::Install(args) => {
            let agent = std::env::current_exe().context("cannot find this program's file")?;
            install_in_termux(&Termux::current()?, &agent, &paths, args).await
        }
        Command::Uninstall { purge, dry_run } => {
            uninstall_in_termux(&Termux::current()?, &paths, purge, dry_run)
        }
        Command::Service(_) => bail!("this command does not run here"),
    }
}

async fn join(paths: &AgentPaths, args: JoinArgs) -> anyhow::Result<()> {
    let state = join_pool(paths, args).await?;
    println!(
        "Joined {} as {} (machine {}). The credential is in {}.\nStart working with: paapeos-agent run",
        state.server,
        state.name,
        state.machine,
        paths.state_file().display()
    );
    Ok(())
}

/// Joins the pool as the options of the command line say.
async fn join_pool(paths: &AgentPaths, args: JoinArgs) -> anyhow::Result<State> {
    let describe = args.describe;
    let ca_pem = match &describe.ca {
        Some(path) => Some(
            std::fs::read_to_string(path)
                .with_context(|| format!("cannot read {}", path.display()))?,
        ),
        None => None,
    };
    setup::join(
        paths,
        JoinOptions {
            url: args.url,
            token: args.token,
            name: describe.name,
            labels: describe.labels,
            max_tasks: describe.max_tasks,
            storage_group: describe.storage_group,
            ca_pem,
            identity: describe.identity,
            gpus: describe.gpus,
            phone: describe.phone,
        },
    )
    .await
}

fn joined(paths: &AgentPaths) -> anyhow::Result<State> {
    State::load(&paths.state_file())?.with_context(|| {
        format!(
            "this agent has not joined a pool ({} does not exist): run `paapeos-agent join` first",
            paths.state_file().display()
        )
    })
}

/// The lock that keeps two `run`s from sharing one directory (they would
/// take each other's session, and kill each other's work).
fn lock(paths: &AgentPaths) -> anyhow::Result<std::fs::File> {
    let path = paths.lock_file();
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    if file.try_lock().is_err() {
        bail!(
            "another `paapeos-agent run` already works from {}",
            paths.root().display()
        );
    }
    Ok(file)
}

async fn run(paths: &AgentPaths, args: RunArgs, stop_source: Stop) -> anyhow::Result<()> {
    let state = joined(paths)?;
    paths
        .create()
        .with_context(|| format!("cannot create {}", paths.root().display()))?;
    let _lock = lock(paths)?;
    let options = RunOptions {
        grace: Duration::from_secs(args.grace_seconds),
        engines: args.container_engine.kinds().to_vec(),
        bundles: args.bundles,
        log_buffer_bytes: args.log_buffer_bytes,
        // A real machine announces what it measures.
        ..RunOptions::default()
    };
    let agent = Arc::new(setup::agent(paths, &state, options).await?);
    tracing::info!(
        server = %state.server,
        machine = %state.machine,
        name = %state.name,
        runners = ?agent.executors,
        "working"
    );
    let (stop, shutdown) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        match stop_source {
            Stop::Signals => {
                signal().await;
                tracing::info!("stopping: what runs gets its grace period");
                let _ = stop.send(true);
                signal().await;
                tracing::warn!("stopping at once");
                std::process::exit(130);
            }
            Stop::Service(asked) => {
                let _ = tokio::task::spawn_blocking(move || asked.recv()).await;
                tracing::info!("the service is stopping: what runs gets its grace period");
                let _ = stop.send(true);
            }
        }
    });
    agent.run(shutdown).await?;
    tracing::info!("stopped");
    Ok(())
}

/// Waits for Ctrl-C, SIGTERM on Unix, or on Windows Ctrl-Break, the
/// console closing or the system shutting down.
async fn signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(windows)]
    {
        use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_shutdown};
        match (ctrl_break(), ctrl_close(), ctrl_shutdown()) {
            (Ok(mut brk), Ok(mut close), Ok(mut shutdown)) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = brk.recv() => {}
                    _ = close.recv() => {}
                    _ = shutdown.recv() => {}
                }
            }
            _ => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

async fn status(paths: &AgentPaths, json: bool) -> anyhow::Result<()> {
    let state = joined(paths)?;
    let status = Status::load(&paths.status_file());
    let reachable = match client(&state.server, None, state.ca_pem.as_deref()) {
        Ok(client) => client.health().await.map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    // A status not written for three default heartbeats is from an agent
    // that stopped.
    let fresh = status
        .as_ref()
        .is_some_and(|status| now_unix().saturating_sub(status.updated_unix) <= 30);
    if json {
        let value = serde_json::json!({
            "server": state.server,
            "machine": state.machine,
            "name": state.name,
            "joined_at": rfc3339(state.joined_unix),
            "labels": state.labels,
            "state_file": paths.state_file(),
            "server_reachable": reachable.is_ok(),
            "running": fresh,
            "status": status,
        });
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    println!("server      {}", state.server);
    println!("machine     {} ({})", state.name, state.machine);
    println!("joined      {}", rfc3339(state.joined_unix));
    println!("state file  {}", paths.state_file().display());
    if !state.labels.is_empty() {
        let labels: Vec<String> = state
            .labels
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        println!("labels      {}", labels.join(", "));
    }
    match &reachable {
        Ok(_) => println!("server      answers"),
        Err(error) => println!("server      does not answer: {error}"),
    }
    match status {
        Some(status) if fresh => {
            println!(
                "agent       running (pid {}), {}",
                status.pid,
                if status.connected {
                    "connected"
                } else {
                    "not connected"
                }
            );
            if let Some(incarnation) = status.incarnation {
                println!("session     incarnation {incarnation}");
            }
            if let Some(last) = status.last_heartbeat_unix {
                println!("heartbeat   {}", rfc3339(last));
            }
            if let Some(error) = &status.last_error {
                println!("last error  {error}");
            }
            let runners: Vec<String> = status.runners.iter().map(ToString::to_string).collect();
            println!("runners     {}", runners.join(", "));
            for attempt in &status.attempts {
                println!(
                    "attempt     {} {} ({:?})",
                    attempt.attempt.key(),
                    attempt.name,
                    attempt.phase
                );
            }
        }
        Some(status) => println!(
            "agent       not running (last seen {})",
            rfc3339(status.updated_unix)
        ),
        None => println!("agent       has not run yet"),
    }
    Ok(())
}

async fn leave(paths: &AgentPaths, operator_token: Option<String>) -> anyhow::Result<()> {
    let state = joined(paths)?;
    // A running agent would keep working with a credential it no longer has
    // on disk: it stops first.
    let _lock = lock(paths).context("stop the agent before it leaves the pool")?;
    if let Some(token) = operator_token {
        let operator = client(&state.server, Some(&token), state.ca_pem.as_deref())?;
        let removed = operator
            .remove_machine(state.machine)
            .await
            .context("the server did not remove the machine; the credential is kept")?;
        println!(
            "Removed machine {} from the pool ({} attempts settled).",
            removed.machine,
            removed.attempts.len()
        );
    }
    State::remove(&paths.state_file())?;
    let _ = std::fs::remove_file(paths.status_file());
    let _ = std::fs::remove_dir_all(paths.work_dir());
    println!("Left: this machine's credential is deleted.");
    println!(
        "An operator removes machine {} on the server (DELETE /api/v1/pool/machines/{}) unless \
         it was removed above.",
        state.machine, state.machine
    );
    Ok(())
}

/// What `facts` prints: the registration of the joined machine, or of a
/// machine about to join.
async fn registration_for_facts(paths: &AgentPaths) -> Registration {
    let state = State::load(&paths.state_file()).ok().flatten();
    let announce = match &state {
        Some(state) => setup::announce(state),
        None => Announce {
            name: facts::default_name(),
            identity: match identity::from_system().await {
                Some(identity) => identity,
                None => identity::generated(),
            },
            labels: Default::default(),
            max_tasks: None,
            storage_group: None,
            gpus: Vec::new(),
            phone: false,
        },
    };
    let executors = setup::executors(EngineChoice::Auto.kinds(), Duration::from_secs(10)).await;
    facts::registration(&announce, executors.runners(), &paths.work_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_is_consistent() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }

    #[test]
    fn join_takes_labels_and_the_token_from_the_environment() {
        let cli = Cli::try_parse_from([
            "paapeos-agent",
            "--dir",
            "/tmp/agent",
            "join",
            "--url",
            "https://paapeos.example.org",
            "--token",
            "pe_enrol_x",
            "--label",
            "zone=attic",
            "--label",
            "tool.cargo=1.100",
            "--gpu",
            "id=0,name=Example GPU,vendor=amd,memory=16GiB",
        ])
        .unwrap();
        let Command::Join(args) = cli.command else {
            panic!("not join");
        };
        assert_eq!(args.describe.labels.len(), 2);
        assert_eq!(
            args.describe.gpus,
            ["id=0,name=Example GPU,vendor=amd,memory=16GiB"]
        );
        assert_eq!(cli.dir, Some(PathBuf::from("/tmp/agent")));
    }

    #[test]
    fn install_takes_the_options_of_join_and_hands_them_on() {
        let cli = Cli::try_parse_from([
            "paapeos-agent",
            "install",
            "--url",
            "https://paapeos.example.org",
            "--label",
            "zone=attic",
            "--max-tasks",
            "2",
            "--phone",
            "--dry-run",
        ])
        .unwrap();
        let Command::Install(args) = cli.command else {
            panic!("not install");
        };
        assert!(args.dry_run);
        assert_eq!(args.url.as_deref(), Some("https://paapeos.example.org"));
        assert_eq!(
            args.describe.to_args().unwrap(),
            ["--label", "zone=attic", "--max-tasks", "2", "--phone"]
        );
        // The token never becomes an argument of the join.
        let cli =
            Cli::try_parse_from(["paapeos-agent", "install", "--token", "pe_enrol_x"]).unwrap();
        let Command::Install(args) = cli.command else {
            panic!("not install");
        };
        assert!(!args
            .describe
            .to_args()
            .unwrap()
            .iter()
            .any(|a| a.contains("pe_enrol_x")));
    }

    fn install_args(args: &[&str]) -> InstallArgs {
        let command = ["paapeos-agent", "install"].iter().chain(args);
        match Cli::try_parse_from(command).unwrap().command {
            Command::Install(args) => args,
            _ => panic!("not install"),
        }
    }

    /// What joining would leave, so that no server is needed.
    fn state() -> State {
        State {
            server: "https://paapeos.example.org".into(),
            machine: paapeos_core::pool::MachineId(3),
            name: "phone".into(),
            credential: "pe_machine_x".into(),
            identity: identity::choose(None, None, None),
            joined_unix: 1,
            labels: Default::default(),
            max_tasks: None,
            storage_group: None,
            ca_pem: None,
            gpus: Vec::new(),
            phone: true,
        }
    }

    #[tokio::test]
    async fn in_termux_an_agent_that_joined_is_installed_and_removed_without_root() {
        let home = std::env::temp_dir().join(format!("paapeos-termux-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let termux = Termux::new(&home, "/usr");
        let paths = AgentPaths::new(home.join("agent"));
        let agent = std::path::Path::new("/opt/paapeos-agent");
        let refused = |result: anyhow::Result<()>| {
            let error = result.unwrap_err();
            assert!(error.downcast_ref::<Refused>().is_some(), "{error:#}");
            error.to_string()
        };

        // Not joined, and nothing to join with.
        let args = install_args(&["--url", "https://paapeos.example.org"]);
        let why = refused(install_in_termux(&termux, agent, &paths, args).await);
        assert!(why.contains(ENROLMENT_ENV), "{why}");
        let args = install_args(&["--token", "pe_enrol_x"]);
        refused(install_in_termux(&termux, agent, &paths, args).await);
        assert!(!home.exists(), "nothing was changed");

        paths.create().unwrap();
        state().save(&paths.state_file()).unwrap();
        let args = install_args(&["--dry-run"]);
        install_in_termux(&termux, agent, &paths, args)
            .await
            .unwrap();
        assert!(!termux.boot_file().exists());
        install_in_termux(&termux, agent, &paths, install_args(&[]))
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(termux.boot_file()).unwrap(),
            termux.boot_script(agent, &paths)
        );

        // The credential goes only with --purge, and never under a running
        // agent.
        uninstall_in_termux(&termux, &paths, true, true).unwrap();
        assert!(termux.boot_file().exists() && paths.state_file().exists());
        let running = lock(&paths).unwrap();
        refused(uninstall_in_termux(&termux, &paths, true, false));
        assert!(termux.boot_file().exists() && paths.state_file().exists());
        uninstall_in_termux(&termux, &paths, false, false).unwrap();
        assert!(!termux.boot_file().exists() && paths.state_file().exists());
        drop(running);
        // Windows does not delete a file that is held open, as the lock is:
        // Termux is never there.
        if cfg!(unix) {
            uninstall_in_termux(&termux, &paths, true, false).unwrap();
            assert!(!paths.root().exists());
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_installed_units_are_those_of_deploy_with_the_paths_of_each_system() {
        use paapeos_service::{plan, Facts, Layout, Manager, Os, Step, System};
        let description = service_description();
        for (os, manager) in [
            (Os::Linux, Manager::Systemd),
            (Os::Linux, Manager::OpenRc),
            (Os::MacOs, Manager::Launchd),
        ] {
            let system = System {
                os,
                manager: Some(manager),
                root: PathBuf::from("/"),
                program_files: PathBuf::new(),
                program_data: PathBuf::new(),
            };
            let layout = Layout::new(&description, &system, None);
            let facts = Facts {
                admin: true,
                current_exe: PathBuf::from("/tmp/paapeos-agent"),
                account_exists: true,
                account_tool: None,
                nologin: PathBuf::from("/usr/sbin/nologin"),
                taken_ids: Vec::new(),
                binary_exists: false,
                unit_exists: false,
                running: false,
                vendor_unit: None,
                data_exists: true,
                config_exists: false,
                marker_exists: true,
                ancestors: Vec::new(),
                invoking_uid: None,
            };
            let plan = plan::install(&description, &system, &layout, &facts, None).unwrap();
            let unit = plan
                .steps
                .iter()
                .find_map(|step| match step {
                    Step::File { contents, .. } => Some(contents.clone()),
                    _ => None,
                })
                .unwrap();
            let expected = match manager {
                Manager::Systemd => description.systemd_unit,
                Manager::OpenRc => description.openrc_script,
                _ => description.launchd_plist,
            };
            assert_eq!(unit, expected, "{manager:?}: the file of deploy/, as it is");
            // The unit names the paths the installer makes.
            assert!(
                unit.contains(&*layout.binary.to_string_lossy()),
                "{manager:?}"
            );
            assert!(
                unit.contains(&*layout.data.to_string_lossy()),
                "{manager:?}"
            );
            if let Some(account) = &layout.account {
                assert!(unit.contains(account.as_str()), "{manager:?}");
            }
        }
    }
}
