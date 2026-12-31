//! What the end-to-end tests of the machine pool share.
//!
//! - [`Lab`]: the real `paaped` binary, started as a process on a free
//!   loopback port with the pool on, sign-in by token and its state in a
//!   redb file, and killed (`SIGKILL` on Unix) or restarted on demand.
//! - [`RealAgent`]: the real agent, `paapeos-agent`'s own library code
//!   (`setup::join`, `setup::agent`, `Agent::run`), joining with a
//!   single-use enrolment token and running tasks as processes.
//! - [`Scripted`]: a machine that speaks the protocol one call at a time,
//!   with its own credential, for the races and crash points a real agent
//!   passes too quickly to stop at.
//! - [`house`]: the people of a house and what they ask the server.
//! - [`Proxy`]: a TCP relay between an agent and the server that can be
//!   cut and healed: a network partition.
//! - [`task_program`]: what tasks run. It is this test binary itself, run by
//!   the agent with the filter of an ignored test, so the same task runs on
//!   every system without a shell: it records each start in a file, ticks
//!   while it runs, sleeps, prints and exits as its environment says.

#![allow(dead_code)]

pub mod house;
pub mod test_dir;

use paapeos_agent::facts::Load;
use paapeos_agent::setup::{self, JoinOptions, RunOptions};
use paapeos_agent::{AgentError, AgentPaths, State};
use paapeos_client::{Client, ClientConfig, ClientError};
use paapeos_core::api::pool::{
    CreateEnrolment, Dispatch, HeartbeatRequest, HeartbeatResponse, JoinRequest, LogPiece,
    LogsRequest, LogsResponse, MachineView, PoolRefusalKind, ReportRequest, ReportResponse,
    SessionRequest, StartRequest, StartResponse, TaskDetail, WorkRequest,
};
use paapeos_core::model::AuditEvent;
use paapeos_core::pool::{
    Arch, AttemptRef, EnvVar, LogStream, MachineId, Os, Outcome, ProcessSpec, Registration,
    RunnerKind, Sample, TaskId, TaskRequest, TaskSpec, TaskState,
};
use std::future::Future;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// The operator's API token (its hash goes in the configuration).
pub const OPERATOR_TOKEN: &str = "pe_test_operator_0123456789abcdef0123456789abcdef";
/// A viewer's API token.
pub const VIEWER_TOKEN: &str = "pe_test_viewer_0123456789abcdef0123456789abcdef";
/// The free processor time every real agent of these tests announces: two
/// processors, whatever else the computer is doing.
pub const LAB_CPU_FREE_MILLIS: u64 = 2000;
/// The free memory every real agent of these tests announces: 2 GiB.
pub const LAB_MEMORY_FREE_BYTES: u64 = 2 << 30;
/// The profile every task of these tests runs under.
pub const PROFILE: &str = "e2e";
/// The name of the ignored test that is the tasks' program.
pub const PROGRAM_TEST: &str = "task_program";

/// The pool's clocks in these tests: short, and still within the rules
/// (a lease of at least two heartbeats, a poll shorter than a lease).
#[derive(Debug, Clone, Copy)]
pub struct Clocks {
    /// `heartbeat_seconds`.
    pub heartbeat: u64,
    /// `lease_seconds`.
    pub lease: u64,
    /// `lease_margin_seconds`.
    pub margin: u64,
    /// `stale_after_seconds`.
    pub stale: u64,
    /// `offline_after_seconds`.
    pub offline: u64,
    /// `reserve_timeout_seconds`.
    pub reserve: u64,
    /// `dispatch_timeout_seconds`.
    pub dispatch: u64,
    /// `poll_seconds`.
    pub poll: u64,
    /// `aging_seconds`.
    pub aging: u64,
    /// `hold_after_seconds`.
    pub hold_after: u64,
}

impl Default for Clocks {
    fn default() -> Clocks {
        Clocks {
            heartbeat: 1,
            lease: 4,
            margin: 2,
            stale: 3,
            offline: 6,
            reserve: 8,
            dispatch: 8,
            poll: 2,
            aging: 600,
            hold_after: 900,
        }
    }
}

/// `extra` for a server that does not take the project's Android client from
/// its releases by itself, unless `extra` says something of it.
fn keeping_no_client(extra: &str) -> String {
    if extra.contains("keep_clients") {
        return extra.to_string();
    }
    let section = "[updates]\n";
    let off = format!("{section}keep_clients = false\n");
    if extra.contains(section) {
        extra.replacen(section, &off, 1)
    } else {
        format!("{extra}\n{off}")
    }
}

/// How a [`Lab`] is configured.
#[derive(Debug, Clone, Default)]
pub struct LabOptions {
    /// The pool's clocks.
    pub clocks: Clocks,
    /// More TOML appended to the configuration (more profiles, say).
    pub extra: String,
    /// Give `[server] public_url` the lab's own address.
    pub public_url: bool,
    /// More keys of `[server]`.
    pub server: String,
    /// Where it listens, when not on a free port of the loopback interface:
    /// for a program in a container.
    pub listen: Option<std::net::SocketAddr>,
    /// Keep a day of history, with the health of every service sampled as
    /// often as the server allows: every ten seconds.
    pub history: bool,
    /// Single sign-on: an `[auth.oidc]` section. The lab then has its own
    /// address as `public_url`, which the provider comes back to.
    pub oidc: Option<String>,
}

/// A directory removed when dropped.
#[derive(Debug)]
pub struct TempDir(test_dir::TestDir);

impl TempDir {
    /// A new, empty directory under the system's temporary directory.
    pub fn new(tag: &str) -> TempDir {
        TempDir(test_dir::TestDir::new(&format!("paapeos-e2e-{tag}-")))
    }

    /// Its path.
    pub fn path(&self) -> &Path {
        self.0.path()
    }
}

/// A TOML string holding `text`, quoted and escaped.
pub fn toml_string(text: &str) -> String {
    toml::Value::String(text.to_string()).to_string()
}

/// A free port on the loopback interface, never handed out twice.
///
/// The server binds it only later, so a port the system picked could be
/// given to another test in between, and one lab would then talk to
/// another's server, which takes the same tokens. These are counted up
/// instead, below the ranges systems pick ports from.
pub fn free_port() -> u16 {
    const FIRST: u32 = 20_000;
    const COUNT: u32 = 10_000;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let start = std::process::id().wrapping_mul(97) % COUNT;
    for _ in 0..COUNT {
        let next = u32::try_from(NEXT.fetch_add(1, Ordering::Relaxed)).unwrap();
        let port = u16::try_from(FIRST + (start + next) % COUNT).unwrap();
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
    panic!("no free port");
}

/// The test-only container engine, built with the examples of this crate
/// (`cargo test` builds them).
///
/// # Panics
///
/// When it was not built: run `cargo build -p paaped --examples`.
pub fn fake_engine() -> PathBuf {
    // Examples are built beside the binaries, under `examples/`.
    let server = PathBuf::from(env!("CARGO_BIN_EXE_paaped"));
    let name = format!("fake_container_engine{}", std::env::consts::EXE_SUFFIX);
    let program = server.parent().unwrap().join("examples").join(name);
    assert!(
        program.is_file(),
        "{} is missing: build it with cargo build -p paaped --examples",
        program.display()
    );
    program
}

/// The program tasks run: this test binary.
pub fn program_path() -> String {
    std::env::current_exe().unwrap().display().to_string()
}

/// A real paapeOS server with the pool on.
pub struct Lab {
    /// Everything the lab writes: configuration, state, logs, marks.
    pub dir: TempDir,
    port: u16,
    config: PathBuf,
    server: Option<Child>,
    starts: u32,
    /// A client with the operator's token.
    pub operator: Client,
    /// A client with a viewer's token.
    pub viewer: Client,
    /// The clocks it was configured with.
    pub clocks: Clocks,
}

impl Lab {
    /// Starts a server with the default clocks.
    pub async fn start(tag: &str) -> Lab {
        Lab::start_with(tag, LabOptions::default()).await
    }

    /// Starts a server configured by `options`.
    pub async fn start_with(tag: &str, options: LabOptions) -> Lab {
        let dir = TempDir::new(tag);
        let listen = options
            .listen
            .unwrap_or_else(|| ([127, 0, 0, 1], free_port()).into());
        let port = listen.port();
        let config = dir.path().join("config.toml");
        let c = options.clocks;
        let text = format!(
            r#"[server]
listen = "{listen}"
{public_url}
{server}

[auth]
mode = "{mode}"

[[auth.tokens]]
name = "operator"
role = "operator"
sha256 = "{operator}"

[[auth.tokens]]
name = "viewer"
role = "viewer"
sha256 = "{viewer}"

{oidc}

[state]
path = {state}
{history}

[pool]
enabled = true

[pool.timing]
heartbeat_seconds = {heartbeat}
lease_seconds = {lease}
lease_margin_seconds = {margin}
stale_after_seconds = {stale}
offline_after_seconds = {offline}
reserve_timeout_seconds = {reserve}
dispatch_timeout_seconds = {dispatch}
poll_seconds = {poll}
aging_seconds = {aging}
hold_after_seconds = {hold_after}

[pool.profiles.{PROFILE}]
commands = [{program}]
max_gpus = 4
max_disk_bytes = 1099511627776

{extra}
"#,
            mode = if options.oidc.is_some() {
                "oidc"
            } else {
                "token"
            },
            public_url = if options.public_url || options.oidc.is_some() {
                format!("public_url = \"http://127.0.0.1:{port}\"")
            } else {
                String::new()
            },
            server = options.server,
            history = if options.history {
                "history_days = 1\nsample_seconds = 10"
            } else {
                "history_days = 0"
            },
            operator = paapeos_web::auth::hash_token(OPERATOR_TOKEN),
            viewer = paapeos_web::auth::hash_token(VIEWER_TOKEN),
            oidc = options.oidc.unwrap_or_default(),
            state = toml_string(&dir.path().join("state.redb").display().to_string()),
            heartbeat = c.heartbeat,
            lease = c.lease,
            margin = c.margin,
            stale = c.stale,
            offline = c.offline,
            reserve = c.reserve,
            dispatch = c.dispatch,
            poll = c.poll,
            aging = c.aging,
            hold_after = c.hold_after,
            program = toml_string(&program_path()),
            extra = keeping_no_client(&options.extra),
        );
        std::fs::write(&config, text).unwrap();
        let url = format!("http://127.0.0.1:{port}");
        let client = |token: &str| {
            Client::new(
                ClientConfig::new(&url)
                    .unwrap()
                    .with_token(token)
                    .with_timeout(Duration::from_secs(30)),
            )
            .unwrap()
        };
        let mut lab = Lab {
            operator: client(OPERATOR_TOKEN),
            viewer: client(VIEWER_TOKEN),
            dir,
            port,
            config,
            server: None,
            starts: 0,
            clocks: c,
        };
        lab.boot().await;
        lab
    }

    /// The server's address.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The server's port.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Starts the server process and waits until it answers.
    async fn boot(&mut self) {
        self.boot_with(&[]).await;
    }

    /// Starts the server process with more arguments, and waits until it
    /// answers.
    pub async fn boot_with(&mut self, arguments: &[&str]) {
        assert!(self.server.is_none(), "the server already runs");
        self.starts += 1;
        let log =
            std::fs::File::create(self.dir.path().join(format!("paaped-{}.log", self.starts)))
                .unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_paaped"))
            .arg("--config")
            .arg(&self.config)
            .args(arguments)
            .env("RUST_LOG", "info")
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .expect("paaped starts");
        self.server = Some(child);
        let health = Client::new(ClientConfig::new(&self.url()).unwrap()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if health.health().await.is_ok() {
                return;
            }
            if let Some(status) = self
                .server
                .as_mut()
                .and_then(|c| c.try_wait().ok().flatten())
            {
                panic!("paaped exited with {status}:\n{}", self.server_log());
            }
            assert!(
                Instant::now() < deadline,
                "paaped did not answer in 30 s:\n{}",
                self.server_log()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Kills the server at once, as a crash would (`SIGKILL` on Unix):
    /// nothing is flushed, nothing is said goodbye to.
    pub async fn kill(&mut self) {
        if let Some(mut child) = self.server.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Starts the server again on the same port, configuration and state
    /// file.
    pub async fn restart(&mut self) {
        self.kill().await;
        self.boot().await;
    }

    /// Changes the text of the configuration file, for the next start.
    pub fn configure(&self, change: impl FnOnce(String) -> String) {
        let text = std::fs::read_to_string(&self.config).unwrap();
        std::fs::write(&self.config, change(text)).unwrap();
    }

    /// What every start of the server wrote to its log, for a failing
    /// assertion.
    pub fn server_log(&self) -> String {
        (1..=self.starts)
            .map(|start| {
                let path = self.dir.path().join(format!("paaped-{start}.log"));
                format!(
                    "---- paaped start {start} ----\n{}",
                    std::fs::read_to_string(path).unwrap_or_default()
                )
            })
            .collect()
    }

    /// A new single-use enrolment token.
    pub async fn enrolment(&self) -> String {
        self.operator
            .create_enrolment(&CreateEnrolment {
                ttl_seconds: None,
                note: Some("end-to-end test".into()),
                machine: None,
            })
            .await
            .unwrap()
            .token
    }

    /// A single-use enrolment token made to enrol `machine` again.
    pub async fn enrolment_for(&self, machine: MachineId) -> String {
        self.operator
            .create_enrolment(&CreateEnrolment {
                ttl_seconds: None,
                note: Some("end-to-end test, again".into()),
                machine: Some(machine),
            })
            .await
            .unwrap()
            .token
    }

    /// Runs the agent's `join` from `dir` as machine `name`, with the
    /// physical identity `name` always gets, and a new token.
    pub async fn agent_join(&self, dir: &Path, name: &str) -> anyhow::Result<State> {
        let mut options = JoinOptions::new(&self.url(), &self.enrolment().await);
        options.name = Some(name.to_string());
        options.identity = Some(format!("end-to-end test machine {name} {}", self.port()));
        setup::join(&AgentPaths::new(dir), options).await
    }

    /// Submits `request` as the operator; its id.
    pub async fn submit(&self, request: &TaskRequest) -> TaskId {
        self.operator.submit_task(request).await.unwrap().task.id
    }

    /// One task, as a viewer reads it.
    pub async fn task(&self, id: TaskId) -> TaskDetail {
        self.viewer.task(id).await.unwrap()
    }

    /// Waits until task `id` is in `state`, and returns it.
    pub async fn until_state(&self, id: TaskId, state: TaskState, within: Duration) -> TaskDetail {
        self.until_task(id, &format!("task {id} {state}"), within, |detail| {
            detail.task.state == state
        })
        .await
    }

    /// Waits until task `id` passes `test`.
    pub async fn until_task(
        &self,
        id: TaskId,
        what: &str,
        within: Duration,
        test: impl Fn(&TaskDetail) -> bool,
    ) -> TaskDetail {
        let mut last = None;
        let deadline = Instant::now() + within;
        loop {
            if let Ok(detail) = self.viewer.task(id).await {
                if test(&detail) {
                    return detail;
                }
                last = Some(detail);
            }
            if Instant::now() > deadline {
                panic!(
                    "waited {within:?} for {what}; the task is {last:#?}\n{}",
                    self.server_log()
                );
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// One machine, as a viewer reads it.
    pub async fn machine(&self, id: MachineId) -> MachineView {
        self.viewer.pool_machine(id).await.unwrap()
    }

    /// Waits until machine `id` passes `test`.
    pub async fn until_machine(
        &self,
        id: MachineId,
        what: &str,
        within: Duration,
        test: impl Fn(&MachineView) -> bool,
    ) -> MachineView {
        let deadline = Instant::now() + within;
        let mut last = None;
        loop {
            if let Ok(view) = self.viewer.pool_machine(id).await {
                if test(&view) {
                    return view;
                }
                last = Some(view);
            }
            if Instant::now() > deadline {
                panic!(
                    "waited {within:?} for machine {id} {what}; it is {last:#?}\n{}",
                    self.server_log()
                );
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// The audit log, newest first.
    pub async fn audit(&self) -> Vec<AuditEvent> {
        match self.operator.audit(1000).await.unwrap() {
            paapeos_core::section::Section::Ready(events) => events,
            other => panic!("the audit log is not ready: {other:?}"),
        }
    }

    /// Every line of output task `id` kept, in order.
    pub async fn output(&self, id: TaskId) -> String {
        let mut text = String::new();
        let mut cursor = None;
        loop {
            let logs = self.viewer.task_logs(id, cursor).await.unwrap();
            for chunk in &logs.chunks {
                text.push_str(&chunk.chunk.text);
            }
            match logs.next {
                Some(next) if !logs.chunks.is_empty() => cursor = Some(next),
                _ => return text,
            }
        }
    }

    /// A file of the lab's directory, to be a task's mark.
    pub fn mark(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        if let Some(mut child) = self.server.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

// ---------------------------------------------------------------- tasks

/// What a task's program does, through its environment.
#[derive(Debug, Clone, Default)]
pub struct Program {
    /// A file to which every start appends `start <task> <generation>`, and
    /// every normal end `end <task> <generation>`.
    pub mark: Option<PathBuf>,
    /// A file to which a `.` is appended every 100 ms while it runs.
    pub ticks: Option<PathBuf>,
    /// How long it runs, in milliseconds.
    pub sleep_ms: u64,
    /// When set, only the first attempt sleeps; the others end at once.
    pub sleep_first_only: bool,
    /// Printed on standard output.
    pub print: Option<String>,
    /// A value marked sensitive, printed on standard output as
    /// `secret: <value>`; what the server keeps must hide it.
    pub secret: Option<String>,
    /// A file of the scratch directory whose content is printed.
    pub read: Option<String>,
    /// Files to write in the scratch directory, by relative path, each of
    /// this many bytes of a known pattern ([`pattern`]): what a task leaves
    /// as artifacts.
    pub write: Vec<(String, usize)>,
    /// Its exit code.
    pub exit: i32,
}

/// The content of a file of `size` bytes a task writes: a pattern that
/// changes with every byte, so a piece out of place shows.
pub fn pattern(size: usize) -> Vec<u8> {
    (0..size).map(|index| (index % 251) as u8).collect()
}

impl Program {
    /// The environment that asks for this.
    fn env(&self) -> Vec<EnvVar> {
        let mut env = vec![EnvVar::plain("E2E_ROLE", "task")];
        let mut put = |name: &str, value: String| env.push(EnvVar::plain(name, &value));
        if let Some(mark) = &self.mark {
            put("E2E_MARK", mark.display().to_string());
        }
        if let Some(ticks) = &self.ticks {
            put("E2E_TICKS", ticks.display().to_string());
        }
        put("E2E_SLEEP_MS", self.sleep_ms.to_string());
        if self.sleep_first_only {
            put("E2E_SLEEP_FIRST_ONLY", "1".into());
        }
        if let Some(print) = &self.print {
            put("E2E_PRINT", print.clone());
        }
        if let Some(read) = &self.read {
            put("E2E_READ", read.clone());
        }
        if !self.write.is_empty() {
            let files: Vec<String> = self
                .write
                .iter()
                .map(|(path, size)| format!("{path}={size}"))
                .collect();
            put("E2E_WRITE", files.join(","));
        }
        put("E2E_EXIT", self.exit.to_string());
        if let Some(secret) = &self.secret {
            env.push(EnvVar::sensitive("E2E_SECRET", secret));
        }
        env
    }

    /// A task named `name` that runs this program under the test profile,
    /// asking for little (a hundredth of a processor, 16 MiB), with a
    /// two-minute limit.
    pub fn task(&self, name: &str) -> TaskRequest {
        let mut spec = ProcessSpec::new(&program_path());
        spec.args = vec![
            PROGRAM_TEST.into(),
            "--exact".into(),
            "--ignored".into(),
            "--nocapture".into(),
            "--test-threads=1".into(),
            "--quiet".into(),
        ];
        spec.env = self.env();
        let mut request = TaskRequest::new(name, "e2e", PROFILE, TaskSpec::Process(spec));
        request.requirements.cpu_millis = 10;
        request.requirements.memory_bytes = 16 << 20;
        request.requirements.timeout_seconds = 120;
        request
    }
}

/// The body of the ignored test that tasks run: does what its environment
/// says, and nothing when it is not run by a task.
pub fn task_program() {
    if std::env::var("E2E_ROLE").as_deref() != Ok("task") {
        return;
    }
    let var = |name: &str| std::env::var(name).ok();
    let task = var("PAAPEOS_TASK").unwrap_or_default();
    let generation = var("PAAPEOS_ATTEMPT").unwrap_or_default();
    let append = |path: &Option<String>, text: &str| {
        if let Some(path) = path {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .unwrap();
            file.write_all(text.as_bytes()).unwrap();
            file.sync_all().unwrap();
        }
    };
    let mark = var("E2E_MARK");
    let ticks = var("E2E_TICKS");
    append(&mark, &format!("start {task} {generation}\n"));
    if let Some(text) = var("E2E_PRINT") {
        println!("{text}");
    }
    if let Some(secret) = var("E2E_SECRET") {
        println!("secret: {secret}");
    }
    if let Some(file) = var("E2E_READ") {
        let scratch = PathBuf::from(var("PAAPEOS_SCRATCH").unwrap_or_default());
        let content = std::fs::read_to_string(scratch.join(&file)).unwrap_or_else(|error| {
            eprintln!("cannot read {file}: {error}");
            std::process::exit(2)
        });
        println!("read {file}: {content}");
    }
    if let Some(files) = var("E2E_WRITE") {
        let scratch = PathBuf::from(var("PAAPEOS_SCRATCH").unwrap_or_default());
        for file in files.split(',') {
            let (path, size) = file.split_once('=').unwrap();
            let path = scratch.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, pattern(size.parse().unwrap())).unwrap();
        }
    }
    let mut sleep_ms: u64 = var("E2E_SLEEP_MS")
        .and_then(|ms| ms.parse().ok())
        .unwrap_or(0);
    if var("E2E_SLEEP_FIRST_ONLY").is_some() && generation != "1" {
        sleep_ms = 0;
    }
    let until = Instant::now() + Duration::from_millis(sleep_ms);
    while Instant::now() < until {
        append(&ticks, ".");
        std::thread::sleep(Duration::from_millis(100));
    }
    append(&mark, &format!("end {task} {generation}\n"));
    println!("done {task} {generation}");
    let code: i32 = var("E2E_EXIT")
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    std::process::exit(code);
}

/// The lines of a mark file.
pub fn marks(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// How many starts a mark file holds.
pub fn starts(path: &Path) -> usize {
    marks(path)
        .iter()
        .filter(|line| line.starts_with("start "))
        .count()
}

/// The size of a ticks file: grows while the task runs.
pub fn ticks(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |meta| meta.len())
}

/// Waits until `probe` gives something, polling every 100 ms.
///
/// # Panics
///
/// With `what` when `within` passes first.
pub async fn eventually<T, F, Fut>(what: &str, within: Duration, mut probe: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let deadline = Instant::now() + within;
    loop {
        if let Some(value) = probe().await {
            return value;
        }
        assert!(Instant::now() < deadline, "waited {within:?} for {what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

// --------------------------------------------------------------- agents

/// A real agent, joined and working.
pub struct RealAgent {
    /// Its directory.
    pub paths: AgentPaths,
    /// What it joined as.
    pub state: State,
    stop: watch::Sender<bool>,
    run: JoinHandle<Result<(), AgentError>>,
    _dir: Arc<TempDir>,
}

/// How the real agents of these tests run.
///
/// Every machine of these tests is the same computer, shared with every
/// other test running at the time: what the others use is not this machine's
/// load. Measured, a busy computer reads as a full machine, and the scheduler
/// rightly holds a task until a test's time limit passes (A1 and the Studio's
/// jobs failed so on loaded machines). A test of placement by load scripts
/// its samples instead.
fn lab_run_options() -> RunOptions {
    RunOptions {
        grace: Duration::from_secs(2),
        engines: Vec::new(),
        virtual_machines: false,
        load: Load::Fixed {
            cpu_free_millis: LAB_CPU_FREE_MILLIS,
            memory_free_bytes: LAB_MEMORY_FREE_BYTES,
        },
        ..RunOptions::default()
    }
}

impl RealAgent {
    /// Joins the pool of `lab` through `url` (the server's, or a proxy's)
    /// as `name`, with a physical identity of its own, then starts working.
    /// `join` adjusts the options of `join` (labels, slots, storage group).
    pub async fn join(
        lab: &Lab,
        url: &str,
        name: &str,
        join: impl FnOnce(&mut JoinOptions),
    ) -> RealAgent {
        let dir = Arc::new(TempDir::new(&format!("agent-{name}")));
        let paths = AgentPaths::new(dir.path());
        let mut options = JoinOptions::new(url, &lab.enrolment().await);
        options.name = Some(name.to_string());
        options.identity = Some(format!("end-to-end test machine {name} {}", lab.port()));
        join(&mut options);
        let state = setup::join(&paths, options).await.expect("the agent joins");
        RealAgent::run(dir, paths, state, |_| {}).await
    }

    /// Like [`RealAgent::join`], and `registration` adjusts what the
    /// machine announces (what it offers), before it starts working.
    pub async fn join_offering(
        lab: &Lab,
        url: &str,
        name: &str,
        registration: impl FnOnce(&mut Registration),
    ) -> RealAgent {
        let dir = Arc::new(TempDir::new(&format!("agent-{name}")));
        let paths = AgentPaths::new(dir.path());
        let mut options = JoinOptions::new(url, &lab.enrolment().await);
        options.name = Some(name.to_string());
        options.identity = Some(format!("end-to-end test machine {name} {}", lab.port()));
        let state = setup::join(&paths, options).await.expect("the agent joins");
        RealAgent::run(dir, paths, state, registration).await
    }

    /// Like [`RealAgent::join`], with a container runner whose engine is
    /// the test-only fake engine (`examples/fake_container_engine.rs`),
    /// which does to the scratch directory what the Studio's images would.
    pub async fn join_with_fake_engine(lab: &Lab, name: &str) -> RealAgent {
        let engine = paapeos_agent::exec::Engine {
            kind: paapeos_agent::exec::EngineKind::Docker,
            program: fake_engine(),
            platform: None,
        };
        let executors = paapeos_agent::exec::Executors::new(vec![
            Arc::new(paapeos_agent::exec::ProcessExecutor::default()),
            Arc::new(paapeos_agent::exec::ContainerExecutor::new(
                engine,
                Duration::from_secs(2),
            )),
        ]);
        RealAgent::join_as(lab, name, |agent| {
            agent.registration.runners = executors.runners();
            agent.executors = executors;
        })
        .await
    }

    /// Like [`RealAgent::join`], and `adjust` changes the agent before it
    /// starts working.
    pub async fn join_as(
        lab: &Lab,
        name: &str,
        adjust: impl FnOnce(&mut paapeos_agent::Agent),
    ) -> RealAgent {
        let dir = Arc::new(TempDir::new(&format!("agent-{name}")));
        let paths = AgentPaths::new(dir.path());
        let mut options = JoinOptions::new(&lab.url(), &lab.enrolment().await);
        options.name = Some(name.to_string());
        options.identity = Some(format!("end-to-end test machine {name} {}", lab.port()));
        let state = setup::join(&paths, options).await.expect("the agent joins");
        let mut agent = setup::agent(&paths, &state, lab_run_options())
            .await
            .expect("the agent is built");
        adjust(&mut agent);
        let (stop, shutdown) = watch::channel(false);
        let run = tokio::spawn(Arc::new(agent).run(shutdown));
        RealAgent {
            paths,
            state,
            stop,
            run,
            _dir: dir,
        }
    }

    async fn run(
        dir: Arc<TempDir>,
        paths: AgentPaths,
        state: State,
        registration: impl FnOnce(&mut Registration),
    ) -> RealAgent {
        let mut agent = setup::agent(&paths, &state, lab_run_options())
            .await
            .expect("the agent is built");
        registration(&mut agent.registration);
        let (stop, shutdown) = watch::channel(false);
        let run = tokio::spawn(Arc::new(agent).run(shutdown));
        RealAgent {
            paths,
            state,
            stop,
            run,
            _dir: dir,
        }
    }

    /// The machine's id.
    pub fn machine(&self) -> MachineId {
        self.state.machine
    }

    /// The directory where it looks up input bundles.
    pub fn bundles(&self) -> PathBuf {
        self.paths.bundles_dir()
    }

    /// Stops it as `SIGTERM` would: what runs gets its grace period.
    pub async fn stop(self) -> Result<(), AgentError> {
        let _ = self.stop.send(true);
        self.run.await.expect("the agent's loop does not panic")
    }

    /// Stops it and starts it again from the same directory, as a service
    /// manager would: a new session, a new incarnation.
    pub async fn restart(self) -> RealAgent {
        let RealAgent {
            paths,
            state,
            stop,
            run,
            _dir,
        } = self;
        let _ = stop.send(true);
        run.await
            .expect("the agent's loop does not panic")
            .expect("the agent stops cleanly");
        RealAgent::run(_dir, paths, state, |_| {}).await
    }

    /// Whether its loop ended (refused credential, say).
    pub fn finished(&self) -> bool {
        self.run.is_finished()
    }
}

/// A machine that speaks the protocol one call at a time.
#[derive(Clone)]
pub struct Scripted {
    /// Its client, with the machine's credential.
    pub client: Client,
    /// Its id.
    pub machine: MachineId,
    /// Its credential.
    pub credential: String,
    /// What it announces.
    pub registration: Registration,
    incarnation: Arc<AtomicU64>,
    seq: Arc<AtomicU64>,
    held: Arc<Mutex<Vec<AttemptRef>>>,
    free: Arc<Mutex<Sample>>,
}

/// A registration of a machine with 4 processors, 8 GiB and 100 GiB of
/// scratch disk, that runs processes and enforces every limit.
pub fn registration(name: &str) -> Registration {
    let mut registration = Registration::new(
        name,
        &format!("scripted-identity-{name}-0000"),
        Arch::Amd64,
        Os::Linux,
        4,
        8 << 30,
        vec![RunnerKind::Process],
    );
    registration.disk_bytes = 100 << 30;
    registration.runners[0].enforces = paapeos_core::pool::Enforcement::all();
    registration
}

impl Scripted {
    /// Joins `lab` as `registration` with a new enrolment token and opens a
    /// session.
    pub async fn join(lab: &Lab, registration: Registration) -> Scripted {
        let token = lab.enrolment().await;
        Scripted::join_with(lab, registration, token, None)
            .await
            .unwrap()
    }

    /// Joins `lab` as `registration` with `token`, proving a machine
    /// already in the pool with its `credential` when given, and opens a
    /// session; the server's refusal otherwise.
    pub async fn join_with(
        lab: &Lab,
        registration: Registration,
        token: String,
        credential: Option<String>,
    ) -> Result<Scripted, ClientError> {
        let anonymous = Client::new(ClientConfig::new(&lab.url()).unwrap()).unwrap();
        let joined = anonymous
            .pool_join(&JoinRequest {
                token,
                registration: registration.clone(),
                credential,
            })
            .await?;
        let client = Client::new(
            ClientConfig::new(&lab.url())
                .unwrap()
                .with_token(&joined.credential),
        )
        .unwrap();
        let scripted = Scripted {
            client,
            machine: joined.machine,
            credential: joined.credential,
            registration,
            incarnation: Arc::new(AtomicU64::new(0)),
            seq: Arc::new(AtomicU64::new(0)),
            held: Arc::new(Mutex::new(Vec::new())),
            free: Arc::new(Mutex::new(Sample {
                cpu_free_millis: 4000,
                memory_free_bytes: 8 << 30,
                disk_free_bytes: 100 << 30,
                ..Sample::default()
            })),
        };
        scripted.session().await.unwrap();
        Ok(scripted)
    }

    /// Opens a new session: a new incarnation.
    pub async fn session(&self) -> Result<u64, ClientError> {
        let opened = self
            .client
            .pool_session(&SessionRequest {
                registration: self.registration.clone(),
            })
            .await?;
        self.incarnation.store(opened.incarnation, Ordering::SeqCst);
        Ok(opened.incarnation)
    }

    /// The incarnation of its session.
    pub fn incarnation(&self) -> u64 {
        self.incarnation.load(Ordering::SeqCst)
    }

    /// Uses `incarnation` in its next calls, as an older start would.
    pub fn pretend_incarnation(&self, incarnation: u64) {
        self.incarnation.store(incarnation, Ordering::SeqCst);
    }

    /// Sets what its samples say is free.
    pub fn set_free(&self, cpu_millis: u64, memory_bytes: u64, disk_bytes: u64) {
        let mut free = self.free.lock().unwrap();
        free.cpu_free_millis = cpu_millis;
        free.memory_free_bytes = memory_bytes;
        free.disk_free_bytes = disk_bytes;
    }

    /// Sets what its samples say of its battery and heat.
    pub fn set_power(&self, power: Option<paapeos_core::pool::Power>) {
        self.free.lock().unwrap().power = power;
    }

    /// Sends a heartbeat with the next sample number.
    pub async fn beat(&self) -> Result<HeartbeatResponse, ClientError> {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.beat_with_seq(seq).await
    }

    /// Sends a heartbeat that carries a package report.
    pub async fn beat_with_packages(
        &self,
        packages: paapeos_core::updates::packages::PackageReport,
    ) -> Result<HeartbeatResponse, ClientError> {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.send_beat(seq, Some(packages)).await
    }

    /// Sends a heartbeat whose sample has number `seq`.
    pub async fn beat_with_seq(&self, seq: u64) -> Result<HeartbeatResponse, ClientError> {
        self.send_beat(seq, None).await
    }

    async fn send_beat(
        &self,
        seq: u64,
        packages: Option<paapeos_core::updates::packages::PackageReport>,
    ) -> Result<HeartbeatResponse, ClientError> {
        let mut sample = self.free.lock().unwrap().clone();
        sample.seq = seq;
        let held = self.held.lock().unwrap().clone();
        self.client
            .pool_heartbeat(&HeartbeatRequest {
                incarnation: self.incarnation(),
                sample,
                held,
                packages,
                maintenance: None,
                network: None,
            })
            .await
    }

    /// Sends a heartbeat every 300 ms until the handle is dropped.
    pub fn keep_beating(&self) -> Beating {
        let machine = self.clone();
        Beating(tokio::spawn(async move {
            loop {
                let _ = machine.beat().await;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        }))
    }

    /// Asks for work, waiting at most `wait_seconds`.
    pub async fn work(&self, wait_seconds: u64) -> Result<Option<Dispatch>, ClientError> {
        self.client
            .pool_work(&WorkRequest {
                incarnation: self.incarnation(),
                wait_seconds,
            })
            .await
            .map(|answer| answer.work)
    }

    /// Waits for work until `within` passes.
    pub async fn next_work(&self, within: Duration) -> Dispatch {
        let deadline = Instant::now() + within;
        loop {
            if let Some(dispatch) = self.work(1).await.unwrap() {
                return dispatch;
            }
            assert!(
                Instant::now() < deadline,
                "machine {} got no work in {within:?}",
                self.machine
            );
        }
    }

    /// Asks to start `attempt`; holds it from then on.
    pub async fn start(&self, attempt: AttemptRef) -> Result<StartResponse, ClientError> {
        let answer = self.client.pool_start(&StartRequest { attempt }).await?;
        if answer.run {
            self.held.lock().unwrap().push(attempt);
        }
        Ok(answer)
    }

    /// Sends one piece of output.
    pub async fn log(
        &self,
        attempt: AttemptRef,
        seq: u64,
        text: &str,
    ) -> Result<LogsResponse, ClientError> {
        self.client
            .pool_logs(&LogsRequest {
                attempt,
                pieces: vec![LogPiece {
                    seq,
                    stream: LogStream::Stdout,
                    text: text.into(),
                }],
            })
            .await
    }

    /// Reports how `attempt` ended; stops holding it.
    pub async fn report(
        &self,
        attempt: AttemptRef,
        outcome: Outcome,
    ) -> Result<ReportResponse, ClientError> {
        let answer = self
            .client
            .pool_report(&ReportRequest { attempt, outcome })
            .await;
        if answer.is_ok() {
            self.held.lock().unwrap().retain(|held| *held != attempt);
        }
        answer
    }

    /// Stops holding `attempt`, without a report.
    pub fn forget(&self, attempt: AttemptRef) {
        self.held.lock().unwrap().retain(|held| *held != attempt);
    }
}

/// A client of `lab` with a machine's credential.
pub fn machine_client(lab: &Lab, credential: &str) -> Client {
    Client::new(
        ClientConfig::new(&lab.url())
            .unwrap()
            .with_token(credential),
    )
    .unwrap()
}

/// Heartbeats sent in the background; stopped when dropped.
pub struct Beating(JoinHandle<()>);

impl Drop for Beating {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The kind of a pool refusal, from a client error.
pub fn refusal<T: std::fmt::Debug>(result: Result<T, ClientError>) -> PoolRefusalKind {
    match result {
        Ok(value) => panic!("expected a refusal, got {value:?}"),
        Err(error) => error
            .refusal()
            .unwrap_or_else(|| panic!("expected a pool refusal, got {error:?}")),
    }
}

/// Success, with exit code 0.
pub fn success() -> Outcome {
    Outcome::Succeeded { exit_code: Some(0) }
}

// ---------------------------------------------------------------- proxy

/// A TCP relay to the server that can be cut, as a network partition cuts
/// a machine off, and healed. It can also be set to swallow the first
/// request that contains some bytes (a route): the request never reaches
/// the server and the relay cuts itself, as if the server had died with
/// the request in hand.
pub struct Proxy {
    port: u16,
    cut: Arc<AtomicBool>,
    trap: Arc<Mutex<Option<Vec<u8>>>>,
    trapped: watch::Sender<bool>,
    connections: Arc<Mutex<Vec<tokio::task::AbortHandle>>>,
    accept: JoinHandle<()>,
}

/// Whether `haystack` holds `needle`.
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

impl Proxy {
    /// A relay to `127.0.0.1:upstream`.
    pub async fn to(upstream: u16) -> Proxy {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let cut = Arc::new(AtomicBool::new(false));
        let trap: Arc<Mutex<Option<Vec<u8>>>> = Arc::default();
        let trapped = watch::channel(false).0;
        let connections: Arc<Mutex<Vec<tokio::task::AbortHandle>>> = Arc::default();
        let accept = {
            let cut = cut.clone();
            let trap = trap.clone();
            let trapped = trapped.clone();
            let connections = connections.clone();
            tokio::spawn(async move {
                loop {
                    let Ok((inbound, _)) = listener.accept().await else {
                        continue;
                    };
                    // Checked and registered under the lock a cut takes, so
                    // a cut either refuses this connection or aborts it: a
                    // connection let through just as the cut came, and
                    // registered after the cut had aborted the others,
                    // would carry the agent's heartbeats through the
                    // partition (a race a loaded machine makes likely).
                    let mut open = connections.lock().unwrap();
                    if cut.load(Ordering::SeqCst) {
                        drop(inbound);
                        continue;
                    }
                    let relay = tokio::spawn(relay(
                        inbound,
                        upstream,
                        cut.clone(),
                        trap.clone(),
                        trapped.clone(),
                        connections.clone(),
                    ));
                    open.push(relay.abort_handle());
                }
            })
        };
        Proxy {
            port,
            cut,
            trap,
            trapped,
            connections,
            accept,
        }
    }

    /// Its address, for an agent to join through.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Cuts every connection and refuses new ones.
    pub fn cut(&self) {
        cut_all(&self.cut, &self.connections);
    }

    /// Lets connections through again (and disarms the trap).
    pub fn heal(&self) {
        *self.trap.lock().unwrap() = None;
        self.cut.store(false, Ordering::SeqCst);
    }

    /// Swallows the next request that contains `route`, then cuts itself.
    pub fn trap(&self, route: &str) -> watch::Receiver<bool> {
        self.trapped.send_replace(false);
        *self.trap.lock().unwrap() = Some(route.as_bytes().to_vec());
        self.trapped.subscribe()
    }
}

fn cut_all(cut: &AtomicBool, connections: &Mutex<Vec<tokio::task::AbortHandle>>) {
    // The flag is set under the lock the accepting loop registers under.
    let mut open = connections.lock().unwrap();
    cut.store(true, Ordering::SeqCst);
    for connection in open.drain(..) {
        connection.abort();
    }
}

/// Relays one connection, watching what the client sends for the trap.
async fn relay(
    mut inbound: tokio::net::TcpStream,
    upstream: u16,
    cut: Arc<AtomicBool>,
    trap: Arc<Mutex<Option<Vec<u8>>>>,
    trapped: watch::Sender<bool>,
    connections: Arc<Mutex<Vec<tokio::task::AbortHandle>>>,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Ok(outbound) = tokio::net::TcpStream::connect(("127.0.0.1", upstream)).await else {
        return;
    };
    let (mut from_server, mut to_server) = outbound.into_split();
    let (mut from_client, mut to_client) = inbound.split();
    let upward = async {
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let read = match from_client.read(&mut buffer).await {
                Ok(0) | Err(_) => return,
                Ok(read) => read,
            };
            let armed = trap.lock().unwrap().clone();
            if let Some(route) = armed {
                if contains(&buffer[..read], &route) {
                    // The request dies here: the server never sees it.
                    *trap.lock().unwrap() = None;
                    cut.store(true, Ordering::SeqCst);
                    trapped.send_replace(true);
                    return;
                }
            }
            if to_server.write_all(&buffer[..read]).await.is_err() {
                return;
            }
        }
    };
    let downward = tokio::io::copy(&mut from_server, &mut to_client);
    tokio::select! {
        () = upward => {}
        _ = downward => {}
    }
    if cut.load(Ordering::SeqCst) {
        cut_all(&cut, &connections);
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.accept.abort();
        for connection in self.connections.lock().unwrap().drain(..) {
            connection.abort();
        }
    }
}
