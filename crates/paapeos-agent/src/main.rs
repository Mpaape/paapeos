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
use paapeos_core::pool::{InstallSettings, Registration, UpgradeMode};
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
    /// Do the upgrade this machine's agent asked for, as root: what
    /// `paapeos-agent-upgrade.service` runs (Linux with systemd).
    #[command(hide = true)]
    Upgrade(UpgradeArgs),
    /// Install the system's security updates, as root: what
    /// `paapeos-agent-updates.service` runs when this machine's agent asked
    /// (Linux with systemd). It takes no options.
    #[command(hide = true)]
    ApplySecurityUpdates,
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
    /// How far the agent may upgrade itself when the server asks for it:
    /// `patch` within its minor version, `minor` within its major version,
    /// `any` to any newer release; only to releases the project signed.
    /// `off` on a first install; left as it was when not given. Linux with
    /// systemd only.
    #[arg(long, value_enum)]
    upgrades: Option<Limit>,
    /// Where upgrades are downloaded from, one directory per version
    /// (`URL/v1.2.3/`): a mirror of the project's releases, which must
    /// carry the same signature. The project's releases when not given.
    #[arg(long, value_name = "URL", requires = "upgrades")]
    upgrades_from: Option<String>,
    /// Let the server ask for this system's security updates: a helper of
    /// root installs them, and never restarts the machine. `off` takes that
    /// back; left as it was when not given, off on a first install. Linux
    /// with systemd only.
    #[arg(long, value_enum, value_name = "ON", num_args = 0..=1, default_missing_value = "on")]
    security_updates: Option<Switch>,
    /// Print the plan and change nothing.
    #[arg(long)]
    dry_run: bool,
}

/// Whether something is allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum Switch {
    /// It is.
    On,
    /// It is not.
    Off,
}

/// How far an upgrade may go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum Limit {
    /// No upgrades.
    Off,
    /// Newer patches of the minor version it runs.
    Patch,
    /// Newer minor versions and patches of the major version it runs.
    Minor,
    /// Any newer release.
    Any,
}

impl Limit {
    fn mode(self) -> UpgradeMode {
        match self {
            Limit::Off => UpgradeMode::Off,
            Limit::Patch => UpgradeMode::Patch,
            Limit::Minor => UpgradeMode::Minor,
            Limit::Any => UpgradeMode::Any,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Limit::Off => "off",
            Limit::Patch => "patch",
            Limit::Minor => "minor",
            Limit::Any => "any",
        }
    }
}

/// Options of `upgrade`, which root's unit holds.
#[derive(clap::Args)]
struct UpgradeArgs {
    /// How far from the installed version an upgrade may go.
    #[arg(long, value_enum)]
    within: Limit,
    /// Where the release files are; the project's releases when not given.
    #[arg(long, value_name = "URL")]
    from: Option<String>,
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
    /// the usual ones. `--ca-cert`, as the other programs call it, works too.
    #[arg(long, visible_alias = "ca-cert")]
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
    /// Whether to offer virtual machines: when QEMU is found and answers
    /// (`auto`, when not given), or never. A server of 0.14.0 or older
    /// refuses a machine that offers them: `none` is the way in. It is kept
    /// for every `run`.
    #[arg(long, value_enum)]
    virtual_machines: Option<VmChoice>,
}

impl Describe {
    /// The names of the options that were given.
    fn given(&self) -> Vec<&'static str> {
        [
            ("--name", self.name.is_some()),
            ("--label", !self.labels.is_empty()),
            ("--max-tasks", self.max_tasks.is_some()),
            ("--storage-group", self.storage_group.is_some()),
            ("--ca", self.ca.is_some()),
            ("--identity", self.identity.is_some()),
            ("--gpu", !self.gpus.is_empty()),
            ("--phone", self.phone),
            ("--virtual-machines", self.virtual_machines.is_some()),
        ]
        .into_iter()
        .filter_map(|(option, given)| given.then_some(option))
        .collect()
    }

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
        if self.virtual_machines == Some(VmChoice::None) {
            args.push("--virtual-machines".to_string());
            args.push("none".to_string());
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

/// Whether virtual machines are offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum VmChoice {
    /// When QEMU answers and the machine has room for one.
    Auto,
    /// Never.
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
    /// Whether to offer virtual machines: when QEMU is found and answers,
    /// or never. As `join` was told when not given.
    #[arg(long, value_enum)]
    virtual_machines: Option<VmChoice>,
    /// Where input bundles are looked up (`sha256-<digest>.tar`); `bundles`
    /// in the agent's directory when not given. A bundle that is not there
    /// is downloaded from the server.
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
        Command::Upgrade(args) => std::process::exit(upgrade(&args)),
        Command::ApplySecurityUpdates => std::process::exit(apply_security_updates()),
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
        upgrade: Some(paapeos_service::UpgradeUnits {
            path: include_str!("../../../deploy/agent/paapeos-agent-upgrade.path"),
            service: include_str!("../../../deploy/agent/paapeos-agent-upgrade.service"),
        }),
        updates: Some(paapeos_service::UpdateUnits {
            path: include_str!("../../../deploy/agent/paapeos-agent-updates.path"),
            service: include_str!("../../../deploy/agent/paapeos-agent-updates.service"),
        }),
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

/// The address of a mirror, without its last slash, if it may be written
/// into a unit.
fn mirror(option: &str, url: Option<&str>) -> anyhow::Result<Option<String>> {
    let Some(url) = url else { return Ok(None) };
    let checked = InstallSettings {
        releases: Some(url.to_string()),
        ..InstallSettings::default()
    };
    checked
        .validate()
        .map_err(|error| anyhow::anyhow!(error.replace("pool.install.releases", option)))?;
    Ok(Some(url.trim_end_matches('/').to_string()))
}

/// What `install` was told about upgrades, with the arguments of the
/// helper's unit.
fn upgrades(args: &InstallArgs) -> anyhow::Result<paapeos_service::Upgrades> {
    use paapeos_service::Upgrades;
    let from = mirror("--upgrades-from", args.upgrades_from.as_deref())?;
    Ok(match args.upgrades {
        None => Upgrades::Keep,
        Some(Limit::Off) => Upgrades::Off,
        Some(limit) => {
            let mut words = vec!["--within".to_string(), limit.name().to_string()];
            if let Some(from) = from {
                words.extend(["--from".to_string(), from]);
            }
            Upgrades::On(words)
        }
    })
}

/// How far the agent of `paths` may ask for upgrades: what the installed
/// helper takes, if that is the installed agent's directory.
fn installed_limit(paths: &AgentPaths) -> UpgradeMode {
    installed_layout(paths)
        .and_then(|layout| layout.upgrade?.installed())
        .and_then(|args| {
            let mut args = args.into_iter().skip_while(|arg| arg != "--within");
            Limit::from_str(&args.nth(1)?, false).ok()
        })
        .map_or(UpgradeMode::Off, Limit::mode)
}

/// Where the installed agent's files are, if `paths` is its directory.
fn installed_layout(paths: &AgentPaths) -> Option<paapeos_service::Layout> {
    let system = paapeos_service::facts::system().ok()?;
    let layout = paapeos_service::Layout::new(&service_description(), &system, None);
    (layout.data == paths.root()).then_some(layout)
}

/// Where the installed helper writes how the security updates ended, if the
/// owner lets the agent of `paths` ask for them.
fn installed_updates(paths: &AgentPaths) -> Option<PathBuf> {
    installed_layout(paths)?
        .updates
        .filter(paapeos_service::HelperLayout::exists)
        .map(|units| units.state.join(paapeos_agent::maintenance::RESULT))
}

/// The layout of the installed agent, for a helper of root that runs as
/// `command`: refused, with the exit code, unless this is the installed
/// program, run as root under systemd.
fn as_helper(command: &str) -> Result<paapeos_service::Layout, i32> {
    use paapeos_service::cli::EXIT_REFUSED;
    let refuse = |why: String| {
        eprintln!("error: {why}; nothing was changed");
        EXIT_REFUSED
    };
    let description = service_description();
    let system = paapeos_service::facts::system().map_err(refuse)?;
    let layout = paapeos_service::Layout::new(&description, &system, None);
    if system.manager != Some(paapeos_service::Manager::Systemd) {
        return Err(refuse(format!(
            "`{command}` works only with systemd on Linux in this version"
        )));
    }
    let facts = paapeos_service::facts::gather(&description, &system, &layout);
    if !facts.admin {
        eprintln!(
            "error: {}",
            paapeos_service::plan::not_admin(command, system.os)
        );
        return Err(EXIT_REFUSED);
    }
    if !facts.unit_exists || facts.current_exe != facts.installed_exe {
        return Err(refuse(format!(
            "this program is not the agent `paapeos-agent install` put at {} (a package's agent \
             is upgraded from the package's repository)",
            layout.binary.display()
        )));
    }
    Ok(layout)
}

/// `paapeos-agent apply-security-updates`: root's half of the security
/// updates (ADR 56).
fn apply_security_updates() -> i32 {
    use paapeos_agent::maintenance::{run_program, Helper, PackageManager, RESULT};
    use paapeos_service::cli::{EXIT_DONE, EXIT_FAILED, EXIT_REFUSED};
    let layout = match as_helper("paapeos-agent apply-security-updates") {
        Ok(layout) => layout,
        Err(code) => return code,
    };
    let Some(units) = layout.updates.filter(paapeos_service::HelperLayout::exists) else {
        eprintln!(
            "error: this machine does not let paapeOS install its updates (paapeos-agent install \
             --security-updates); nothing was changed"
        );
        return EXIT_REFUSED;
    };
    // A system has one of them; Debian's own database decides where both are.
    let found = |tool| paapeos_service::facts::find_tool(tool).is_some();
    let manager = if found("apk") && !found("dpkg") {
        PackageManager::Apk
    } else {
        PackageManager::Apt
    };
    let helper = Helper {
        request: AgentPaths::new(&layout.data).updates_request(),
        result: units.state.join(RESULT),
        manager,
        run: &run_program,
    };
    match helper.apply() {
        Ok(installed) if installed.is_empty() => {
            println!("No security update waits.");
            EXIT_DONE
        }
        Ok(installed) => {
            println!("Installed: {}.", installed.join(", "));
            EXIT_DONE
        }
        Err(error) => {
            eprintln!("error: {error}");
            EXIT_FAILED
        }
    }
}

/// Runs `program install` with what this helper was given, for
/// [`paapeos_agent::upgrade::Helper`].
fn install_with(program: &std::path::Path, args: &[String]) -> paapeos_agent::upgrade::Installed {
    use paapeos_agent::upgrade::Installed;
    let ended = std::process::Command::new(program)
        .arg("install")
        .args(args)
        .stdin(std::process::Stdio::null())
        .status();
    match ended {
        // It never ran.
        Err(error) => Installed::Refused(format!("cannot run {}: {error}", program.display())),
        Ok(status) if status.success() => Installed::Done,
        Ok(status) if status.code() == Some(paapeos_service::cli::EXIT_REFUSED) => {
            Installed::Refused("its install refused, for the reason above".into())
        }
        Ok(status) => Installed::Failed(status.to_string()),
    }
}

/// `paapeos-agent upgrade`: root's half of an upgrade (ADR 53).
fn upgrade(args: &UpgradeArgs) -> i32 {
    use paapeos_agent::upgrade::{Helper, UpgradeError};
    use paapeos_service::cli::{EXIT_DONE, EXIT_FAILED, EXIT_REFUSED};
    let refuse = |why: String| {
        eprintln!("error: {why}; nothing was changed");
        EXIT_REFUSED
    };
    let layout = match as_helper("paapeos-agent upgrade") {
        Ok(layout) => layout,
        Err(code) => return code,
    };
    let Some(units) = &layout.upgrade else {
        return refuse("this agent has no upgrades of its own".into());
    };
    let from = match mirror("--from", args.from.as_deref()) {
        Ok(from) => from,
        Err(error) => return refuse(format!("{error:#}")),
    };
    let mut keep = vec!["--upgrades".to_string(), args.within.name().to_string()];
    if let Some(from) = &from {
        keep.extend(["--upgrades-from".to_string(), from.clone()]);
    }
    let repository = paapeos_provenance::own_repository();
    let paths = AgentPaths::new(&layout.data);
    let helper = Helper {
        request: paths.upgrade_request(),
        status: paths.status_file(),
        state: units.state.clone(),
        program: layout.binary.clone(),
        installed: env!("CARGO_PKG_VERSION").to_string(),
        within: args.within.mode(),
        source: from
            .unwrap_or_else(|| format!("https://github.com/{repository}/releases/download")),
        repository: repository.to_string(),
        trust: paapeos_provenance::sigstore::Trust::public_good(),
        target: format!("{}-unknown-linux-musl", std::env::consts::ARCH),
        download: Duration::from_secs(480),
        patience: Duration::from_secs(300),
        install: &|program| install_with(program, &keep),
    };
    let result = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime.block_on(helper.run()),
        Err(error) => return refuse(format!("cannot start: {error}")),
    };
    match result {
        Ok(version) => {
            println!("The agent is now {version}, and reaches its server.");
            EXIT_DONE
        }
        Err(error) => {
            eprintln!("error: {error}");
            match error {
                UpgradeError::Refused(_) => EXIT_REFUSED,
                _ => EXIT_FAILED,
            }
        }
    }
}

/// Why `install` without a token refuses on an agent that joined, whose
/// state is in `state_file`: what only a join reads would change nothing.
fn changes_nothing(args: &InstallArgs, state_file: &std::path::Path) -> Option<String> {
    let mut options = args.describe.given();
    if let Some(url) = &args.url {
        // The address it joined may be said again, as the installers do.
        let base = |url: &str| {
            client(url, None, None)
                .ok()
                .map(|client| client.base().clone())
        };
        let same = |state: &State| base(url).is_some_and(|to| Some(to) == base(&state.server));
        // A state that cannot be read (a dry run without root) says nothing.
        if let Ok(Some(state)) = State::load(state_file) {
            if !same(&state) {
                options.insert(0, "--url");
            }
        }
    }
    let (are, them) = match options.len() {
        0 => return None,
        1 => ("is", "it"),
        _ => ("are", "them"),
    };
    // The server turns away a credential that comes with another identity.
    let edit = format!("change {them} in {}", state_file.display());
    let edit = match (options.contains(&"--identity"), options.len()) {
        (true, 1) => String::new(),
        (true, _) => format!("{edit} (not --identity), or "),
        (false, _) => format!("{edit}, or "),
    };
    Some(format!(
        "{} {are} read only when joining, and this machine has joined already: {edit}join again \
         with --url and a new enrolment token (to only upgrade, leave {them} out)",
        options.join(", ")
    ))
}

/// The join that `install` runs, if any: `extra` are the options that
/// describe the machine, `data` the agent's directory and `joined` whether
/// it holds a state already.
fn joining(
    args: &InstallArgs,
    extra: &[String],
    data: &std::path::Path,
    joined: bool,
) -> Result<Option<paapeos_service::Setup>, paapeos_service::Refusal> {
    use paapeos_service::{Refusal, Setup};
    match (&args.url, &args.token, joined) {
        (Some(url), Some(_), _) => {
            let mut join = vec![
                "--dir".to_string(),
                data.to_string_lossy().into_owned(),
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
        (_, None, true) => changes_nothing(args, &AgentPaths::new(data).state_file())
            .map_or(Ok(None), |why| {
                Err(Refusal::Other(format!("{why}; nothing was changed")))
            }),
        (_, None, false) => Err(Refusal::Other(format!(
            "this machine has not joined a pool ({} has no state.toml): give --url and the \
             enrolment token in {ENROLMENT_ENV}; nothing was changed",
            data.display()
        ))),
    }
}

/// `paapeos-agent install`.
fn install(args: &InstallArgs) -> i32 {
    use paapeos_service::cli::{self, Action, Request};
    use paapeos_service::Secret;
    let told = args
        .describe
        .to_args()
        .and_then(|extra| Ok((extra, upgrades(args)?)));
    let (extra, upgrades) = match told {
        Ok(told) => told,
        Err(error) => {
            eprintln!("error: {error:#}; nothing was changed");
            return cli::EXIT_REFUSED;
        }
    };
    let description = service_description();
    let setup = |layout: &paapeos_service::Layout, facts: &paapeos_service::Facts| {
        joining(args, &extra, &layout.data, facts.marker_exists)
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
            upgrades: &upgrades,
            updates: args.security_updates.map(|switch| switch == Switch::On),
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
    if args.upgrades.is_some_and(|limit| limit != Limit::Off) {
        bail!(Refused(
            "--upgrades works only with systemd on Linux in this version: leave it out, and \
             upgrade by replacing this program"
                .into()
        ));
    }
    if args.security_updates == Some(Switch::On) {
        bail!(Refused(
            "--security-updates works only with systemd on Linux in this version: leave it out"
                .into()
        ));
    }
    let joining = match (args.url, args.token) {
        (Some(url), Some(token)) => Some(JoinArgs {
            url,
            token,
            describe: args.describe,
        }),
        (None, Some(_)) => bail!(Refused("give --url with the enrolment token".into())),
        (url, None) if State::load(&paths.state_file())?.is_some() => {
            let told = InstallArgs {
                url,
                token: None,
                ..args
            };
            if let Some(why) = changes_nothing(&told, &paths.state_file()) {
                bail!(Refused(why));
            }
            None
        }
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
        Command::Service(_) | Command::Upgrade(_) | Command::ApplySecurityUpdates => {
            bail!("this command does not run here")
        }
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
            virtual_machines: describe.virtual_machines != Some(VmChoice::None),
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
        virtual_machines: args
            .virtual_machines
            .map_or(state.virtual_machines, |choice| choice == VmChoice::Auto),
        bundles: args.bundles,
        log_buffer_bytes: args.log_buffer_bytes,
        upgrades: installed_limit(paths),
        security_updates: installed_updates(paths),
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
        Some(status) => {
            println!(
                "agent       not running (last seen {})",
                rfc3339(status.updated_unix)
            );
            // Why it stopped, which as a service only its log says.
            if let Some(error) = &status.last_error {
                println!("last error  {error}");
            }
        }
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
    let virtual_machines = state.as_ref().is_none_or(|state| state.virtual_machines);
    let executors = setup::executors(
        EngineChoice::Auto.kinds(),
        virtual_machines,
        Duration::from_secs(10),
    )
    .await;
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
            "--virtual-machines",
            "none",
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
            [
                "--label",
                "zone=attic",
                "--max-tasks",
                "2",
                "--phone",
                "--virtual-machines",
                "none"
            ]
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
            virtual_machines: true,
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
        let args = install_args(&["--upgrades", "patch"]);
        let why = refused(install_in_termux(&termux, agent, &paths, args).await);
        assert!(why.contains("only with systemd"), "{why}");
        assert!(!home.exists(), "nothing was changed");

        paths.create().unwrap();
        state().save(&paths.state_file()).unwrap();
        let args = install_args(&["--dry-run"]);
        install_in_termux(&termux, agent, &paths, args)
            .await
            .unwrap();
        assert!(!termux.boot_file().exists());
        // What only a join reads is not taken in silence.
        for (option, told) in [
            ("--virtual-machines", &["--virtual-machines", "none"][..]),
            ("--virtual-machines", &["--virtual-machines", "auto"]),
            ("--phone", &["--phone"]),
            ("--label", &["--label", "zone=attic"]),
            ("--name", &["--name", "desk"]),
            ("--max-tasks", &["--max-tasks", "2"]),
            ("--storage-group", &["--storage-group", "shelf"]),
            ("--ca", &["--ca", "Cargo.toml"]),
            ("--identity", &["--identity", "one"]),
            ("--gpu", &["--gpu", "id=0"]),
            ("--url", &["--url", "https://other.example.org"]),
        ] {
            let args = install_args(told);
            let why = refused(install_in_termux(&termux, agent, &paths, args).await);
            assert!(why.starts_with(&format!("{option} is read only")), "{why}");
            assert!(why.contains("has joined already"), "{why}");
            let file = paths.state_file().display().to_string();
            assert!(why.contains("join again"), "{why}");
            // Another identity in the state file locks the machine out.
            assert_eq!(why.contains(&file), option != "--identity", "{why}");
        }
        let args = install_args(&["--identity", "one", "--phone"]);
        let why = refused(install_in_termux(&termux, agent, &paths, args).await);
        assert!(why.contains("(not --identity), or join again"), "{why}");
        let args = install_args(&["--phone", "--label", "a=b", "--dry-run"]);
        let why = refused(install_in_termux(&termux, agent, &paths, args).await);
        assert!(why.starts_with("--label, --phone are read only"), "{why}");
        assert!(!termux.boot_file().exists(), "nothing was changed");
        // The address it joined may be said again, as the installers do.
        let args = install_args(&["--url", "https://paapeos.example.org/", "--dry-run"]);
        install_in_termux(&termux, agent, &paths, args)
            .await
            .unwrap();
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
    fn the_service_of_a_joined_agent_takes_no_option_of_a_join_without_a_token() {
        let data = std::path::Path::new("/var/lib/paapeos-agent");
        let plan = |told: &[&str], joined: bool| {
            let args = install_args(told);
            let extra = args.describe.to_args().unwrap();
            joining(&args, &extra, data, joined)
                .map(|setup| setup.map(|setup| setup.args))
                .map_err(|refusal| refusal.to_string())
        };
        assert_eq!(plan(&[], true), Ok(None));
        let why = plan(&["--virtual-machines", "none"], true).unwrap_err();
        assert!(why.starts_with("--virtual-machines is read only"), "{why}");
        // With a token it joins again, and takes them.
        let told = [
            "--url",
            "https://paapeos.example.org",
            "--token",
            "x",
            "--phone",
        ];
        let join = plan(&told, true).unwrap().unwrap();
        assert_eq!(join.last().map(String::as_str), Some("--phone"));
    }

    #[test]
    fn upgrades_are_opt_in_and_a_mirror_is_checked() {
        use paapeos_service::Upgrades;
        let read = |extra: &[&str]| {
            let words = ["paapeos-agent", "install"].iter().chain(extra);
            match Cli::try_parse_from(words).map(|cli| cli.command) {
                Ok(Command::Install(args)) => upgrades(&args).map_err(|error| error.to_string()),
                Ok(_) => panic!("not install"),
                Err(error) => Err(error.to_string()),
            }
        };
        let on = |words: &[&str]| Ok(Upgrades::On(words.iter().map(|w| w.to_string()).collect()));
        assert_eq!(read(&[]), Ok(Upgrades::Keep));
        assert_eq!(read(&["--upgrades", "off"]), Ok(Upgrades::Off));
        assert_eq!(read(&["--upgrades", "patch"]), on(&["--within", "patch"]));
        let from = "https://mirror.example.org/paapeos";
        assert_eq!(
            read(&["--upgrades", "any", "--upgrades-from", &format!("{from}/")]),
            on(&["--within", "any", "--from", from])
        );
        assert!(read(&["--upgrades", "major"]).is_err());
        assert!(read(&["--upgrades-from", from]).is_err());
        let error = read(&["--upgrades", "any", "--upgrades-from", "file:///x"]).unwrap_err();
        assert!(error.starts_with("--upgrades-from must be"), "{error}");
    }

    #[test]
    fn the_units_of_the_upgrade_watch_what_the_agent_writes() {
        let description = service_description();
        let units = description.upgrade.unwrap();
        let request = AgentPaths::new("/var/lib/paapeos-agent").upgrade_request();
        let request = request.to_string_lossy().replace('\\', "/");
        assert!(units.path.contains(&format!("\nPathExists={request}")));
        // The one-shot's own arguments are ones this program takes.
        let line = units
            .service
            .lines()
            .find_map(|line| line.strip_prefix("ExecStart="))
            .unwrap();
        let cli = Cli::try_parse_from(line.split_whitespace()).unwrap();
        assert!(matches!(
            cli.command,
            Command::Upgrade(UpgradeArgs {
                within: Limit::Patch,
                from: None
            })
        ));
    }

    #[test]
    fn security_updates_are_opt_in_and_the_helper_takes_no_input() {
        let read = |extra: &[&str]| {
            let words = ["paapeos-agent", "install"].iter().chain(extra);
            match Cli::try_parse_from(words).map(|cli| cli.command) {
                Ok(Command::Install(args)) => args.security_updates,
                _ => panic!("not install"),
            }
        };
        assert_eq!(read(&[]), None);
        assert_eq!(read(&["--security-updates"]), Some(Switch::On));
        assert_eq!(read(&["--security-updates", "--dry-run"]), Some(Switch::On));
        assert_eq!(read(&["--security-updates", "off"]), Some(Switch::Off));

        let units = service_description().updates.unwrap();
        let request = AgentPaths::new("/var/lib/paapeos-agent").updates_request();
        let request = request.to_string_lossy().replace('\\', "/");
        assert!(units.path.contains(&format!("\nPathExists={request}")));
        let line = units
            .service
            .lines()
            .find_map(|line| line.strip_prefix("ExecStart="))
            .unwrap();
        let words: Vec<&str> = line.split_whitespace().collect();
        let cli = Cli::try_parse_from(&words).unwrap();
        assert!(matches!(cli.command, Command::ApplySecurityUpdates));
        assert!(Cli::try_parse_from(words.iter().chain(&["openssl"])).is_err());
    }

    #[test]
    fn the_installed_units_are_those_of_deploy_with_the_paths_of_each_system() {
        use paapeos_service::{plan, Facts, Layout, Manager, Os, Step, System, Upgrades};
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
                installed_exe: layout.binary.clone(),
                account_exists: true,
                account_tool: None,
                nologin: PathBuf::from("/usr/sbin/nologin"),
                taken_ids: Vec::new(),
                binary_exists: false,
                unit_exists: false,
                upgrade_exists: false,
                updates_exists: false,
                running: false,
                vendor_unit: None,
                data_exists: true,
                config_exists: false,
                marker_exists: true,
                ancestors: Vec::new(),
                invoking_uid: None,
            };
            let plan = plan::install(
                &description,
                &system,
                &layout,
                &facts,
                None,
                &Upgrades::Keep,
                None,
            )
            .unwrap();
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
