//! `paapeos-agent`: joins this machine to a paapeOS pool and runs the
//! tasks the scheduler places on it. See the crate's README.

use anyhow::{bail, Context as _};
use clap::{Parser, Subcommand, ValueEnum};
use paapeos_agent::exec::{
    find_program, ContainerExecutor, Engine, EngineKind, Executor, Executors, ProcessExecutor,
};
use paapeos_agent::facts::{self, Announce};
use paapeos_agent::inputs::Inputs;
use paapeos_agent::secrets::Secrets;
use paapeos_agent::status::Status;
use paapeos_agent::{identity, Agent, AgentError, AgentPaths, State};
use paapeos_client::{Client, ClientConfig, ClientError};
use paapeos_core::api::pool::JoinRequest;
use paapeos_core::model::time::{now_unix, rfc3339};
use paapeos_core::pool::{validate_name, Registration};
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
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("error: cannot start: {error}");
            std::process::exit(1);
        }
    };
    let result = runtime.block_on(dispatch(cli));
    // Whatever is still running (a report that cannot be delivered) is
    // abandoned: the server settles it by its lease.
    runtime.shutdown_timeout(Duration::from_secs(1));
    if let Err(error) = result {
        eprintln!("error: {error:#}");
        let code = if error.downcast_ref::<AgentError>().is_some() {
            EXIT_REVOKED
        } else {
            1
        };
        std::process::exit(code);
    }
}

async fn dispatch(cli: Cli) -> anyhow::Result<()> {
    let root = match cli.dir {
        Some(dir) => dir,
        None => AgentPaths::default_root()
            .context("this system has no data directory: give one with --dir")?,
    };
    let paths = AgentPaths::new(root);
    match cli.command {
        Command::Join(args) => join(&paths, args).await,
        Command::Run(args) => run(&paths, args).await,
        Command::Status { json } => status(&paths, json).await,
        Command::Leave { operator_token } => leave(&paths, operator_token).await,
        Command::Facts => {
            let registration = registration_for_facts(&paths).await;
            println!("{}", serde_json::to_string_pretty(&registration)?);
            Ok(())
        }
    }
}

fn client(server: &str, token: Option<&str>, ca_pem: Option<&str>) -> anyhow::Result<Client> {
    let mut config = ClientConfig::new(server)?.with_timeout(Duration::from_secs(30));
    if let Some(token) = token {
        config = config.with_token(token);
    }
    if let Some(pem) = ca_pem {
        config = config.extra_ca_pem(pem.as_bytes().to_vec());
    }
    Ok(Client::new(config)?)
}

fn warn_if_plain(server: &str) {
    if server.trim().to_ascii_lowercase().starts_with("http://") {
        tracing::warn!(
            "the server's address is plain http: whoever controls the network can read this \
             machine's credential and send it work. Use https unless the network is trusted"
        );
    }
}

async fn executors(choice: EngineChoice, grace: Duration) -> Executors {
    let mut executors: Vec<Arc<dyn Executor>> = vec![Arc::new(ProcessExecutor)];
    if let Some(engine) = Engine::detect(choice.kinds()).await {
        tracing::info!(
            engine = engine.kind.command(),
            "containers run with this engine"
        );
        executors.push(Arc::new(ContainerExecutor::new(engine, grace)));
    }
    Executors::new(executors)
}

async fn join(paths: &AgentPaths, args: JoinArgs) -> anyhow::Result<()> {
    paths
        .create()
        .with_context(|| format!("cannot create {}", paths.root().display()))?;
    let existing = State::load(&paths.state_file())?;
    if let Some(existing) = &existing {
        tracing::warn!(
            server = %existing.server,
            machine = %existing.machine,
            "this directory had joined a pool already; joining again replaces its credential"
        );
    }
    let name = args.name.unwrap_or_else(facts::default_name);
    validate_name("name", &name).map_err(|error| anyhow::anyhow!("--name: {error}"))?;
    let labels =
        facts::parse_labels(&args.labels).map_err(|error| anyhow::anyhow!("--label: {error}"))?;
    if let Some(group) = &args.storage_group {
        validate_name("storage_group", group)
            .map_err(|error| anyhow::anyhow!("--storage-group: {error}"))?;
    }
    let identity = match (args.identity, existing.as_ref()) {
        (Some(text), _) => identity::derive(&text),
        (None, Some(existing)) => existing.identity.clone(),
        (None, None) => match identity::from_system().await {
            Some(identity) => identity,
            None => identity::generated(),
        },
    };
    let ca_pem = match &args.ca {
        Some(path) => Some(
            std::fs::read_to_string(path)
                .with_context(|| format!("cannot read {}", path.display()))?,
        ),
        None => None,
    };
    let announce = Announce {
        name,
        identity: identity.clone(),
        labels: labels.clone(),
        max_tasks: args.max_tasks,
        storage_group: args.storage_group.clone(),
    };
    let executors = executors(EngineChoice::Auto, Duration::from_secs(10)).await;
    let registration = facts::registration(&announce, executors.runners(), &paths.work_dir());
    registration.validate().map_err(|error| {
        anyhow::anyhow!("this machine cannot be described to the pool: {error}")
    })?;
    warn_if_plain(&args.url);
    let client = client(&args.url, None, ca_pem.as_deref())?;
    let joined = client
        .pool_join(&JoinRequest {
            token: args.token,
            registration,
        })
        .await
        .map_err(|error| match error {
            ClientError::Refused { refusal, .. } => {
                anyhow::anyhow!(
                    "the server refused to let this machine join: {}",
                    refusal.message
                )
            }
            other => anyhow::anyhow!(other),
        })?;
    let state = State {
        server: client.base().to_string(),
        machine: joined.machine,
        name: joined.name.clone(),
        credential: joined.credential,
        identity,
        joined_unix: now_unix(),
        labels,
        max_tasks: args.max_tasks,
        storage_group: args.storage_group,
        ca_pem,
    };
    state.save(&paths.state_file())?;
    println!(
        "Joined {} as {} (machine {}). The credential is in {}.\nStart working with: paapeos-agent run",
        state.server,
        state.name,
        state.machine,
        paths.state_file().display()
    );
    Ok(())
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
    let path = paths.root().join("run.lock");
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

fn announce(state: &State) -> Announce {
    Announce {
        name: state.name.clone(),
        identity: state.identity.clone(),
        labels: state.labels.clone(),
        max_tasks: state.max_tasks,
        storage_group: state.storage_group.clone(),
    }
}

async fn run(paths: &AgentPaths, args: RunArgs) -> anyhow::Result<()> {
    let state = joined(paths)?;
    paths
        .create()
        .with_context(|| format!("cannot create {}", paths.root().display()))?;
    let _lock = lock(paths)?;
    warn_if_plain(&state.server);
    let grace = Duration::from_secs(args.grace_seconds);
    let executors = executors(args.container_engine, grace).await;
    let registration =
        facts::registration(&announce(&state), executors.runners(), &paths.work_dir());
    registration.validate().map_err(|error| {
        anyhow::anyhow!("this machine cannot be described to the pool: {error}")
    })?;
    let path = std::env::var_os("PATH");
    let git = find_program("git", path.as_deref());
    let agent = Arc::new(Agent {
        client: client(
            &state.server,
            Some(&state.credential),
            state.ca_pem.as_deref(),
        )?,
        server: state.server.clone(),
        machine: state.machine,
        registration,
        executors,
        paths: paths.clone(),
        secrets: Secrets::new(paths.secrets_dir()),
        inputs: Inputs::new(args.bundles.unwrap_or_else(|| paths.bundles_dir()), git),
        grace,
        log_buffer_bytes: args.log_buffer_bytes,
        hidden: vec![state.credential.clone()],
    });
    tracing::info!(
        server = %state.server,
        machine = %state.machine,
        name = %state.name,
        runners = ?agent.executors,
        "working"
    );
    let (stop, shutdown) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        signal().await;
        tracing::info!("stopping: what runs gets its grace period");
        let _ = stop.send(true);
        signal().await;
        tracing::warn!("stopping at once");
        std::process::exit(130);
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
        Some(state) => announce(state),
        None => Announce {
            name: facts::default_name(),
            identity: match identity::from_system().await {
                Some(identity) => identity,
                None => identity::generated(),
            },
            labels: Default::default(),
            max_tasks: None,
            storage_group: None,
        },
    };
    let executors = executors(EngineChoice::Auto, Duration::from_secs(10)).await;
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
        ])
        .unwrap();
        let Command::Join(args) = cli.command else {
            panic!("not join");
        };
        assert_eq!(args.labels.len(), 2);
        assert_eq!(cli.dir, Some(PathBuf::from("/tmp/agent")));
    }
}
