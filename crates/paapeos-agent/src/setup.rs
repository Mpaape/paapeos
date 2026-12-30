//! Joining a pool, and building the agent from what was joined: the steps
//! behind `paapeos-agent join` and `paapeos-agent run`. They live in the
//! library so that the binary and the end-to-end tests run the very same
//! code; the binary only adds its command line, its lock and its signals.
//!
//! ```no_run
//! # async fn example() -> anyhow::Result<()> {
//! use paapeos_agent::setup::{self, JoinOptions, RunOptions};
//! use paapeos_agent::AgentPaths;
//! use std::sync::Arc;
//!
//! let paths = AgentPaths::new("/var/lib/paapeos-agent");
//! let joined = setup::join(
//!     &paths,
//!     JoinOptions::new("https://paapeos.example.org", "pe_enrol_..."),
//! )
//! .await?;
//! let agent = setup::agent(&paths, &joined, RunOptions::default()).await?;
//! let (_stop, shutdown) = tokio::sync::watch::channel(false);
//! Arc::new(agent).run(shutdown).await?;
//! # Ok(())
//! # }
//! ```

use crate::exec::{
    find_program, ContainerExecutor, Emulator, Engine, EngineKind, Executor, Executors,
    ProcessExecutor, VmExecutor,
};
use crate::facts::{self, Announce};
use crate::inputs::Inputs;
use crate::secrets::Secrets;
use crate::{identity, Agent, AgentPaths, State};
use anyhow::Context as _;
use paapeos_client::{Client, ClientConfig, ClientError};
use paapeos_core::api::pool::JoinRequest;
use paapeos_core::detect::Eye;
use paapeos_core::model::time::now_unix;
use paapeos_core::pool::{limits, validate_name, UpgradeMode};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// What `join` is given.
#[derive(Clone)]
pub struct JoinOptions {
    /// The server's address, such as `https://paapeos.example.org`.
    pub url: String,
    /// The single-use enrolment token an operator created.
    pub token: String,
    /// The machine's name in the pool; made from the host name when `None`.
    pub name: Option<String>,
    /// Labels the machine announces, as `key=value`; every key goes under
    /// `self.`.
    pub labels: Vec<String>,
    /// The most attempts the machine runs at once (one per processor when
    /// `None`).
    pub max_tasks: Option<u32>,
    /// The group of machines whose scratch space is the same storage.
    pub storage_group: Option<String>,
    /// A certificate authority (PEM) to trust for the server, besides the
    /// usual ones.
    pub ca_pem: Option<String>,
    /// Any text naming the machine's physical identity (hashed), for
    /// systems whose own id is not unique; the system's id when `None`.
    pub identity: Option<String>,
    /// GPUs the agent cannot detect, each as
    /// `id=ID[,name=TEXT][,vendor=TEXT][,memory=SIZE]`
    /// ([`gpu::parse_declared`](crate::gpu::parse_declared)).
    pub gpus: Vec<String>,
    /// Whether the machine is a phone: `[pool.power]` rules it, and only
    /// profiles that allow phones give it work. A machine on Android is one
    /// without saying so.
    pub phone: bool,
    /// Whether virtual machines are offered, where the machine can run
    /// them. A server that does not know them lets no machine join that
    /// offers them.
    pub virtual_machines: bool,
}

impl JoinOptions {
    /// Joining `url` with `token`, with every other option left out.
    #[must_use]
    pub fn new(url: &str, token: &str) -> JoinOptions {
        JoinOptions {
            url: url.to_string(),
            token: token.to_string(),
            name: None,
            labels: Vec::new(),
            max_tasks: None,
            storage_group: None,
            ca_pem: None,
            identity: None,
            gpus: Vec::new(),
            phone: false,
            virtual_machines: true,
        }
    }
}

impl std::fmt::Debug for JoinOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinOptions")
            .field("url", &self.url)
            .field("token", &"[hidden]")
            .field("name", &self.name)
            .field("labels", &self.labels)
            .field("max_tasks", &self.max_tasks)
            .field("storage_group", &self.storage_group)
            .field("ca_pem", &self.ca_pem.as_ref().map(|_| "[set]"))
            .field("identity", &self.identity)
            .field("gpus", &self.gpus)
            .field("phone", &self.phone)
            .field("virtual_machines", &self.virtual_machines)
            .finish()
    }
}

/// What `run` is given.
#[derive(Debug, Clone)]
pub struct RunOptions {
    /// How long an attempt asked to stop has before it is killed.
    pub grace: Duration,
    /// The container engines to try, in order; empty offers no container
    /// runner.
    pub engines: Vec<EngineKind>,
    /// Whether virtual machines are offered, where the machine has an
    /// emulator that answers and room for one.
    pub virtual_machines: bool,
    /// Where input bundles are looked up before the server is asked for
    /// them; `bundles` in the agent's directory when `None`.
    pub bundles: Option<PathBuf>,
    /// The most output of one attempt kept waiting for the server.
    pub log_buffer_bytes: usize,
    /// What the agent announces as free: measured, unless the machine
    /// shares its host with others that must not count as its load.
    pub load: crate::facts::Load,
    /// How far the owner lets the agent ask for upgrades (ADR 53): what the
    /// installed root helper takes.
    pub upgrades: UpgradeMode,
    /// Where the root helper that installs the system's security updates
    /// writes how it ended (ADR 56), when the machine's administrator
    /// installed it.
    pub security_updates: Option<PathBuf>,
}

impl Default for RunOptions {
    /// Ten seconds of grace, Podman or else Docker, virtual machines where
    /// they can run, the agent's own bundle directory, the default output buffer and no upgrades.
    fn default() -> RunOptions {
        RunOptions {
            grace: Duration::from_secs(10),
            engines: vec![EngineKind::Podman, EngineKind::Docker],
            virtual_machines: true,
            bundles: None,
            log_buffer_bytes: crate::logs::PENDING_DEFAULT_BYTES,
            load: crate::facts::Load::Measured,
            upgrades: UpgradeMode::Off,
            security_updates: None,
        }
    }
}

/// A client of `server`, with `token` when given and `ca_pem` trusted
/// besides the system's roots.
///
/// # Errors
///
/// An invalid address or certificate.
pub fn client(server: &str, token: Option<&str>, ca_pem: Option<&str>) -> anyhow::Result<Client> {
    let mut config = ClientConfig::new(server)?.with_timeout(Duration::from_secs(30));
    if let Some(token) = token {
        config = config.with_token(token);
    }
    if let Some(pem) = ca_pem {
        config = config.extra_ca_pem(pem.as_bytes().to_vec());
    }
    Ok(Client::new(config)?)
}

/// Warns, in the log, when `server` is plain HTTP.
pub fn warn_if_plain(server: &str) {
    if server.trim().to_ascii_lowercase().starts_with("http://") {
        tracing::warn!(
            "the server's address is plain http: whoever controls the network can read this \
             machine's credential and send it work. Use https unless the network is trusted"
        );
    }
}

/// The runners this machine offers: processes always, containers with the
/// first of `engines` that answers, and with `virtual_machines` those too,
/// where an emulator answers and the machine has the memory for the smallest
/// one and as much again for itself. On Android no engine is looked for.
pub async fn executors(
    engines: &[EngineKind],
    virtual_machines: bool,
    grace: Duration,
) -> Executors {
    let engines = if cfg!(target_os = "android") {
        &[]
    } else {
        engines
    };
    let mut executors: Vec<Arc<dyn Executor>> = vec![Arc::new(ProcessExecutor::default())];
    if let Some(engine) = Engine::detect(engines).await {
        tracing::info!(
            engine = engine.kind.command(),
            "containers run with this engine"
        );
        executors.push(Arc::new(ContainerExecutor::new(engine, grace)));
    }
    if virtual_machines && facts::total_memory() >= 2 * limits::VM_MEMORY_MIN_BYTES {
        if let Some(emulator) = Emulator::detect().await {
            tracing::info!(
                emulator = %emulator.program.display(),
                "virtual machines run with this emulator"
            );
            #[cfg(target_os = "linux")]
            if let Err(error) = std::fs::File::options()
                .read(true)
                .write(true)
                .open("/dev/kvm")
            {
                tracing::warn!(
                    "this account cannot use /dev/kvm ({error}): virtual machines run without \
                     the processor's support, many times slower"
                );
            }
            executors.push(Arc::new(VmExecutor::new(emulator)));
        }
    }
    Executors::new(executors)
}

/// What the machine of `state` announces: its name, identity, labels,
/// slots and storage group.
#[must_use]
pub fn announce(state: &State) -> Announce {
    Announce {
        name: state.name.clone(),
        identity: state.identity.clone(),
        labels: state.labels.clone(),
        max_tasks: state.max_tasks,
        storage_group: state.storage_group.clone(),
        gpus: state.gpus.clone(),
        phone: state.phone,
    }
}

/// Joins the pool: describes the machine, trades the enrolment token for
/// the machine's own credential and keeps it in the state file of `paths`
/// (mode `0600` on Unix). Joining again from the same directory replaces
/// the credential and keeps the machine's identity.
///
/// # Errors
///
/// An invalid option, a machine that cannot be described, a server that
/// refuses (the reason says why, never which of unknown, used or expired
/// the token was) or cannot be reached, or a state file that cannot be
/// written.
pub async fn join(paths: &AgentPaths, options: JoinOptions) -> anyhow::Result<State> {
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
    let name = options.name.unwrap_or_else(facts::default_name);
    validate_name("name", &name).map_err(|error| anyhow::anyhow!("--name: {error}"))?;
    let labels = facts::parse_labels(&options.labels)
        .map_err(|error| anyhow::anyhow!("--label: {error}"))?;
    if let Some(group) = &options.storage_group {
        validate_name("storage_group", group)
            .map_err(|error| anyhow::anyhow!("--storage-group: {error}"))?;
    }
    let gpus = options
        .gpus
        .iter()
        .map(|spec| crate::gpu::parse_declared(spec))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| anyhow::anyhow!("--gpu: {error}"))?;
    let kept = existing.as_ref().map(|existing| existing.identity.as_str());
    let system = if options.identity.is_none() && kept.is_none() {
        identity::from_system().await
    } else {
        None
    };
    let identity = identity::choose(options.identity.as_deref(), kept, system);
    let announce = Announce {
        name,
        identity: identity.clone(),
        labels: labels.clone(),
        max_tasks: options.max_tasks,
        storage_group: options.storage_group.clone(),
        gpus: gpus.clone(),
        phone: options.phone,
    };
    let defaults = RunOptions::default();
    let executors = executors(&defaults.engines, options.virtual_machines, defaults.grace).await;
    let registration = facts::registration(&announce, executors.runners(), &paths.work_dir());
    registration.validate().map_err(|error| {
        anyhow::anyhow!("this machine cannot be described to the pool: {error}")
    })?;
    let phone = registration.phone;
    warn_if_plain(&options.url);
    let client = client(&options.url, None, options.ca_pem.as_deref())?;
    // Joining again from this directory proves the machine with the
    // credential it holds, sent only to the server that gave it.
    let base = client.base().to_string();
    let previous = existing
        .as_ref()
        .filter(|existing| existing.server == base)
        .map(|existing| existing.credential.clone());
    let joined = client
        .pool_join(&JoinRequest {
            token: options.token,
            registration,
            credential: previous,
        })
        .await
        .map_err(|error| match error {
            ClientError::Refused { refusal, .. } => {
                anyhow::anyhow!(
                    "the server refused to let this machine join: {}",
                    refusal.message
                )
            }
            other if other.untrusted_authority() => anyhow::anyhow!(
                "this machine does not know who signs the certificate of {base}. Download the \
                 server's authority from {base}trust/house.crt, compare its SHA-256 fingerprint \
                 with the one a device already signed in shows (Settings, Certificates), and \
                 join again with --ca <file> ({other})"
            ),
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
        max_tasks: options.max_tasks,
        storage_group: options.storage_group,
        ca_pem: options.ca_pem,
        gpus,
        // As announced: `true` on Android whatever the options say.
        phone,
        virtual_machines: options.virtual_machines,
    };
    state.save(&paths.state_file())?;
    Ok(state)
}

/// The agent of the machine that joined as `state`, working from `paths`:
/// its runners, its registration, its client with the machine's
/// credential, its secrets and its inputs. Run it with
/// [`Agent::run`](crate::Agent::run).
///
/// # Errors
///
/// The directory cannot be created, the machine cannot be described, or
/// the client cannot be built.
pub async fn agent(
    paths: &AgentPaths,
    state: &State,
    options: RunOptions,
) -> anyhow::Result<Agent> {
    paths
        .create()
        .with_context(|| format!("cannot create {}", paths.root().display()))?;
    warn_if_plain(&state.server);
    let executors = executors(&options.engines, options.virtual_machines, options.grace).await;
    let mut registration =
        facts::registration(&announce(state), executors.runners(), &paths.work_dir());
    if let Some(report) = &mut registration.packages {
        report.can_apply = options.security_updates.is_some();
    }
    registration.validate().map_err(|error| {
        anyhow::anyhow!("this machine cannot be described to the pool: {error}")
    })?;
    let path = std::env::var_os("PATH");
    let git = find_program("git", path.as_deref());
    let client = client(
        &state.server,
        Some(&state.credential),
        state.ca_pem.as_deref(),
    )?;
    let inputs = Inputs::new(options.bundles.unwrap_or_else(|| paths.bundles_dir()), git)
        .with_images(paths.images_dir())
        .with_server(client.clone());
    Ok(Agent {
        packages_root: Some(PathBuf::from("/")),
        client,
        server: state.server.clone(),
        machine: state.machine,
        registration,
        executors,
        paths: paths.clone(),
        secrets: Secrets::new(paths.secrets_dir()),
        inputs,
        grace: options.grace,
        log_buffer_bytes: options.log_buffer_bytes,
        hidden: vec![state.credential.clone()],
        load: options.load,
        upgrades: options.upgrades,
        security_updates: options.security_updates,
        // Agents that share one computer in a test measure nothing.
        network: match options.load {
            facts::Load::Measured => eye(&state.server),
            facts::Load::Fixed { .. } => None,
        },
    })
}

/// What the agent of `server` looks at its network with.
fn eye(server: &str) -> Option<Arc<dyn Eye>> {
    let url: reqwest::Url = server.parse().ok()?;
    let (host, port) = (url.host_str()?, url.port_or_known_default()?);
    Some(Arc::new(paapeos_probe::Here::beside(host, port)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_keep_the_token_out_of_debug_output() {
        let options = JoinOptions::new("https://paapeos.example.org", "pe_enrol_secret");
        let shown = format!("{options:?}");
        assert!(!shown.contains("pe_enrol_secret"), "{shown}");
        assert!(shown.contains("[hidden]"));
    }

    #[test]
    fn running_offers_both_engines_by_default() {
        let options = RunOptions::default();
        assert_eq!(options.engines, [EngineKind::Podman, EngineKind::Docker]);
        assert_eq!(options.grace, Duration::from_secs(10));
    }

    #[tokio::test]
    async fn a_machine_that_joins_without_virtual_machines_offers_none_from_then_on() {
        use axum::{routing::post, Json, Router};
        let (tell, mut told) = tokio::sync::mpsc::channel(1);
        let joined = move |Json(request): Json<JoinRequest>| async move {
            tell.send(request.registration).await.unwrap();
            Json(serde_json::json!({
                "machine": 3,
                "name": "desk",
                "credential": "pe_machine_x",
                "timing": {"heartbeat_seconds": 10, "lease_seconds": 60, "poll_seconds": 30},
            }))
        };
        let app = Router::new().route("/api/v1/pool/join", post(joined));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = tempfile::TempDir::with_prefix("paapeos-agent-vms-").unwrap();
        let dir = dir.path().join("d");
        let paths = AgentPaths::new(&dir);
        let mut options = JoinOptions::new(&url, "pe_enrol_x");
        options.virtual_machines = false;
        join(&paths, options).await.unwrap();
        let registration = told.recv().await.unwrap();
        let kinds: Vec<_> = registration.runners.iter().map(|r| r.kind).collect();
        assert!(!kinds.contains(&paapeos_core::pool::RunnerKind::VirtualMachine));
        // What the installed service, which runs plain `run`, reads.
        let state = State::load(&paths.state_file()).unwrap().unwrap();
        assert!(!state.virtual_machines);
    }

    #[tokio::test]
    async fn joining_refuses_a_bad_name_before_calling_the_server() {
        let dir = tempfile::TempDir::with_prefix("paapeos-agent-setup-").unwrap();
        let dir = dir.path().join("d");
        let paths = AgentPaths::new(&dir);
        let mut options = JoinOptions::new("http://192.0.2.1:9", "pe_enrol_x");
        options.name = Some("not a name".into());
        let error = join(&paths, options).await.unwrap_err();
        assert!(error.to_string().starts_with("--name"), "{error}");
    }
}
