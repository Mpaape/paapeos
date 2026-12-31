//! The agent's loop against a fake server that speaks the pool's contract
//! (`paapeos_core::api::pool`), with real processes. The server asks for a
//! heartbeat every second. Its lease is long, so that only what a test
//! does stops an attempt, however busy the computer; a test of what a
//! lost lease does asks for a short one ([`Script::short_lease`]), so
//! that it shows within seconds.

use super::*;
use crate::exec::ProcessExecutor;
use crate::state::TempDir;
use axum::extract::State as Axum;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use paapeos_client::ClientConfig;
use paapeos_core::api::pool::{
    HeartbeatResponse, LogPiece, LogsResponse, PoolRefusal, ReportResponse, StartResponse,
    WorkResponse,
};
use paapeos_core::detect::invented::Layout;
use paapeos_core::detect::report::{Look, NetworkReport, Seat, Turn, TurnResult};
use paapeos_core::pool::{
    Arch, Digest, EnvVar, Input, Isolation, LogStream, Os, ProcessSpec, Requirements, RunnerKind,
    TaskId, TaskSpec, TaskState,
};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const CREDENTIAL: &str = "pe_machine_credential-for-tests-0001";

/// What the fake server saw.
#[derive(Debug, Clone, PartialEq)]
enum Event {
    Session(u64),
    Heartbeat {
        incarnation: u64,
        held: Vec<AttemptRef>,
    },
    /// A heartbeat carried the packages (how many there are).
    Packages(usize),
    /// A heartbeat said what the machine sees of its network.
    Network(NetworkReport),
    /// A heartbeat said how the security updates stand, with the packages or
    /// without.
    Maintenance(MaintenanceReport, bool),
    Start(AttemptRef),
    Logs(AttemptRef, Vec<LogPiece>),
    Report(AttemptRef, Outcome),
}

/// Sees an invented network from one of its machines.
struct InventedEye;

#[paapeos_core::async_trait]
impl Eye for InventedEye {
    async fn look(&self) -> Look {
        let layout = Layout::two_switches();
        Look {
            seat: Some(layout.seat("alfa")),
            neighbours: layout.neighbours("alfa"),
        }
    }

    async fn measure(&self, seat: &Seat, turn: &Turn) -> TurnResult {
        assert_eq!(*seat, Layout::two_switches().seat("alfa"));
        TurnResult {
            id: turn.id,
            ..TurnResult::default()
        }
    }
}

/// How the fake server answers machine calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// As the contract says.
    Normal,
    /// Every call fails with 503: a partition.
    Unreachable,
}

#[derive(Default)]
struct Script {
    mode: Mutex<Option<Mode>>,
    /// Attempts to hand out, in order.
    work: Mutex<VecDeque<Dispatch>>,
    /// The answer to a start: run or not.
    start_runs: Mutex<Option<bool>>,
    /// Attempts the next heartbeat fences or cancels.
    fence: Mutex<Vec<AttemptRef>>,
    cancel: Mutex<Vec<AttemptRef>>,
    /// Refuse the next heartbeat as coming from an older incarnation.
    old_incarnation: Mutex<bool>,
    /// Answer that refusal only after the lease ran out, and hold every
    /// output sent meanwhile until the agent has had it for a moment: what
    /// the lease ended reaches its report only after the session is over.
    late_refusal: Mutex<bool>,
    /// Whether that refusal was answered.
    refused: AtomicBool,
    /// Refuse reports (and logs) as not current.
    not_current: Mutex<bool>,
    /// Refuse sessions: the credential was revoked.
    revoked: Mutex<bool>,
    /// Refuse this many starts, then reports, with a conflict.
    conflicting_starts: Mutex<u32>,
    conflicting_reports: Mutex<u32>,
    /// Do not answer this many outputs, while every other call is answered.
    unanswered_outputs: Mutex<u32>,
    /// Refuse this many heartbeats that carry the packages, with a conflict.
    conflicting_packages: Mutex<u32>,
    incarnation: AtomicU64,
    events: Mutex<Vec<Event>>,
    /// The agent version heartbeats name.
    upgrade: Mutex<Option<String>>,
    /// The run of security updates heartbeats name.
    maintenance: Mutex<Option<String>>,
    /// Whether heartbeats ask about the network, and the turn they give.
    wants_network: AtomicBool,
    measure: Mutex<Option<Turn>>,
    /// How often work was asked for.
    polls: AtomicU64,
    /// Lease two seconds ([`SHORT_LEASE`]) instead of [`LONG_LEASE`].
    short_lease: AtomicBool,
}

type Fake = Arc<Script>;

impl Script {
    /// A server whose lease is [`SHORT_LEASE`]: for a test of what a lost
    /// lease does.
    fn short_lease() -> Fake {
        let fake = Fake::default();
        fake.short_lease.store(true, Ordering::SeqCst);
        fake
    }

    /// The clocks it tells the agent.
    fn timing(&self) -> AgentTiming {
        AgentTiming {
            heartbeat_seconds: 1,
            lease_seconds: if self.short_lease.load(Ordering::SeqCst) {
                SHORT_LEASE
            } else {
                LONG_LEASE
            },
            poll_seconds: 1,
        }
    }

    fn mode(&self) -> Mode {
        self.mode.lock().unwrap().unwrap_or(Mode::Normal)
    }

    fn record(&self, event: Event) {
        self.events.lock().unwrap().push(event);
    }

    fn events(&self) -> Vec<Event> {
        self.events.lock().unwrap().clone()
    }

    fn reports(&self) -> Vec<(AttemptRef, Outcome)> {
        self.events()
            .into_iter()
            .filter_map(|event| match event {
                Event::Report(attempt, outcome) => Some((attempt, outcome)),
                _ => None,
            })
            .collect()
    }

    fn starts(&self) -> usize {
        self.events()
            .iter()
            .filter(|event| matches!(event, Event::Start(_)))
            .count()
    }

    fn output(&self, stream: LogStream) -> String {
        self.events()
            .into_iter()
            .filter_map(|event| match event {
                Event::Logs(_, pieces) => Some(pieces),
                _ => None,
            })
            .flatten()
            .filter(|piece| piece.stream == stream)
            .map(|piece| piece.text)
            .collect()
    }
}

/// A lease that lets a lost one show within seconds: two heartbeats.
const SHORT_LEASE: u64 = 2;
/// A lease no test outlasts: nothing but what a test does stops an
/// attempt, even when a busy computer delays the heartbeats.
const LONG_LEASE: u64 = 600;

fn refuse(kind: PoolRefusalKind) -> Response {
    (
        StatusCode::CONFLICT,
        Json(PoolRefusal {
            kind,
            message: format!("refused: {kind:?}"),
        }),
    )
        .into_response()
}

fn unreachable() -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, "partition").into_response()
}

fn authorized(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        == Some(format!("Bearer {CREDENTIAL}").as_str())
}

async fn session(
    Axum(fake): Axum<Fake>,
    headers: axum::http::HeaderMap,
    Json(_): Json<SessionRequest>,
) -> Response {
    if fake.mode() == Mode::Unreachable {
        return unreachable();
    }
    if !authorized(&headers) || *fake.revoked.lock().unwrap() {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "unknown credential"})),
        )
            .into_response();
    }
    let incarnation = fake.incarnation.fetch_add(1, Ordering::SeqCst) + 1;
    fake.record(Event::Session(incarnation));
    Json(SessionResponse {
        machine: MachineId(1),
        incarnation,
        timing: fake.timing(),
    })
    .into_response()
}

async fn heartbeat(Axum(fake): Axum<Fake>, Json(body): Json<HeartbeatRequest>) -> Response {
    if fake.mode() == Mode::Unreachable {
        return unreachable();
    }
    if let Some(report) = &body.packages {
        fake.record(Event::Packages(report.packages.len()));
        if take_one(&fake.conflicting_packages) {
            return refuse(PoolRefusalKind::Conflict);
        }
    }
    if let Some(report) = body.network {
        fake.record(Event::Network(report));
    }
    if let Some(report) = body.maintenance {
        fake.record(Event::Maintenance(report, body.packages.is_some()));
    }
    fake.record(Event::Heartbeat {
        incarnation: body.incarnation,
        held: body.held.clone(),
    });
    let old = std::mem::take(&mut *fake.old_incarnation.lock().unwrap());
    if old && *fake.late_refusal.lock().unwrap() {
        // Longer than the lease: what it held is fenced meanwhile.
        tokio::time::sleep(Duration::from_secs(2 * fake.timing().lease_seconds)).await;
        fake.refused.store(true, Ordering::SeqCst);
    }
    if old || body.incarnation != fake.incarnation.load(Ordering::SeqCst) {
        return refuse(PoolRefusalKind::OldIncarnation);
    }
    let fence = std::mem::take(&mut *fake.fence.lock().unwrap());
    let cancel = std::mem::take(&mut *fake.cancel.lock().unwrap());
    Json(HeartbeatResponse {
        renewed: body
            .held
            .iter()
            .filter(|held| !fence.contains(held))
            .copied()
            .collect(),
        fence,
        cancel,
        sample_ignored: false,
        timing: fake.timing(),
        upgrade: fake.upgrade.lock().unwrap().clone(),
        wants_packages: true,
        maintenance: fake.maintenance.lock().unwrap().clone(),
        wants_network: fake.wants_network.load(Ordering::SeqCst),
        measure: fake.measure.lock().unwrap().clone(),
    })
    .into_response()
}

async fn work(Axum(fake): Axum<Fake>, Json(body): Json<WorkRequest>) -> Response {
    if fake.mode() == Mode::Unreachable {
        return unreachable();
    }
    fake.polls.fetch_add(1, Ordering::SeqCst);
    let next = fake.work.lock().unwrap().pop_front();
    let work = match next {
        Some(mut dispatch) => {
            dispatch.attempt.incarnation = body.incarnation;
            Some(dispatch)
        }
        None => {
            tokio::time::sleep(Duration::from_millis(200)).await;
            None
        }
    };
    Json(WorkResponse { work }).into_response()
}

async fn start(Axum(fake): Axum<Fake>, Json(body): Json<StartRequest>) -> Response {
    if fake.mode() == Mode::Unreachable {
        return unreachable();
    }
    fake.record(Event::Start(body.attempt));
    if take_one(&fake.conflicting_starts) {
        return refuse(PoolRefusalKind::Conflict);
    }
    Json(StartResponse {
        run: fake.start_runs.lock().unwrap().unwrap_or(true),
        lease_seconds: fake.timing().lease_seconds,
    })
    .into_response()
}

async fn logs(Axum(fake): Axum<Fake>, Json(body): Json<LogsRequest>) -> Response {
    if fake.mode() == Mode::Unreachable || take_one(&fake.unanswered_outputs) {
        return unreachable();
    }
    body.validate().unwrap();
    if *fake.late_refusal.lock().unwrap() && !fake.refused.load(Ordering::SeqCst) {
        for _ in 0..200 {
            if fake.refused.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // The agent has read the refusal by now.
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    if *fake.not_current.lock().unwrap() {
        return refuse(PoolRefusalKind::NotCurrent);
    }
    let accepted = u32::try_from(body.pieces.len()).unwrap();
    fake.record(Event::Logs(body.attempt, body.pieces));
    Json(LogsResponse { accepted }).into_response()
}

async fn report(Axum(fake): Axum<Fake>, Json(body): Json<ReportRequest>) -> Response {
    if fake.mode() == Mode::Unreachable {
        return unreachable();
    }
    fake.record(Event::Report(body.attempt, body.outcome.clone()));
    if *fake.not_current.lock().unwrap() {
        return refuse(PoolRefusalKind::NotCurrent);
    }
    if take_one(&fake.conflicting_reports) {
        return refuse(PoolRefusalKind::Conflict);
    }
    Json(ReportResponse {
        task: TaskState::Succeeded,
    })
    .into_response()
}

/// Takes one from `count`, if there is one left.
fn take_one(count: &Mutex<u32>) -> bool {
    let mut count = count.lock().unwrap();
    let left = *count > 0;
    *count = count.saturating_sub(1);
    left
}

async fn serve(fake: Fake) -> String {
    let app = Router::new()
        .route("/api/v1/pool/session", post(session))
        .route("/api/v1/pool/heartbeat", post(heartbeat))
        .route("/api/v1/pool/work", post(work))
        .route("/api/v1/pool/attempts/start", post(start))
        .route("/api/v1/pool/attempts/logs", post(logs))
        .route("/api/v1/pool/attempts/report", post(report))
        .with_state(fake);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}")
}

/// An agent of the fake server, with its own directory, and the switch
/// that stops it.
struct Running {
    fake: Fake,
    dir: TempDir,
    stop: watch::Sender<bool>,
    agent: tokio::task::JoinHandle<Result<(), AgentError>>,
}

impl Running {
    async fn start(fake: Fake) -> Running {
        Running::start_with_git(fake, None).await
    }

    /// An agent whose machine has `git` (a program of the test's).
    async fn start_with_git(fake: Fake, git: Option<PathBuf>) -> Running {
        Running::start_with(fake, git, UpgradeMode::Off).await
    }

    /// An agent whose owner lets it upgrade as far as `upgrades`.
    async fn start_with(fake: Fake, git: Option<PathBuf>, upgrades: UpgradeMode) -> Running {
        let url = serve(fake.clone()).await;
        let dir = TempDir::new("agent");
        let paths = AgentPaths::new(dir.0.join("agent"));
        paths.create().unwrap();
        let client = Client::new(
            ClientConfig::new(&url)
                .unwrap()
                .system_proxy(false)
                .with_token(CREDENTIAL)
                .with_timeout(Duration::from_secs(5)),
        )
        .unwrap();
        let registration = Registration::new(
            "test-machine",
            &crate::identity::derive("test-machine"),
            Arch::current(),
            Os::current(),
            2,
            1 << 30,
            vec![RunnerKind::Process],
        );
        let agent = Arc::new(Agent {
            client,
            server: url,
            machine: MachineId(1),
            registration,
            executors: Executors::new(vec![Arc::new(ProcessExecutor::default())]),
            secrets: Secrets::new(paths.secrets_dir()),
            inputs: Inputs::new(paths.bundles_dir(), git),
            paths,
            grace: Duration::from_millis(500),
            log_buffer_bytes: 1 << 20,
            hidden: vec![CREDENTIAL.into()],
            load: crate::facts::Load::Measured,
            packages_root: Some(dir.0.join("system")),
            upgrades,
            security_updates: Some(dir.0.join("result.json")),
            network: Some(Arc::new(InventedEye)),
        });
        let (stop, shutdown) = watch::channel(false);
        let agent = tokio::spawn(agent.run(shutdown));
        Running {
            fake,
            dir,
            stop,
            agent,
        }
    }

    /// Waits up to `seconds` for `condition` on the fake server.
    async fn until(&self, seconds: u64, what: &str, condition: impl Fn(&Script) -> bool) {
        let limit = Instant::now() + Duration::from_secs(seconds);
        while !condition(&self.fake) {
            assert!(
                Instant::now() < limit,
                "timed out waiting for {what}; events: {:#?}",
                self.fake.events()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The scheduler only gives a machine work after it has sent a
    /// heartbeat. Wait for that event before a short lease can begin.
    async fn online(&self) {
        self.until(10, "the first heartbeat", |fake| {
            fake.events()
                .iter()
                .any(|event| matches!(event, Event::Heartbeat { .. }))
        })
        .await;
    }

    fn marker(&self, name: &str) -> PathBuf {
        self.dir.0.join(name)
    }

    #[cfg(unix)]
    fn work_dir_is_empty(&self) -> bool {
        std::fs::read_dir(self.dir.0.join("agent").join("work"))
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(true)
    }

    async fn stop(self) -> Result<(), AgentError> {
        let _ = self.stop.send(true);
        tokio::time::timeout(Duration::from_secs(30), self.agent)
            .await
            .expect("the agent did not stop")
            .unwrap()
    }
}

fn dispatch(spec: TaskSpec) -> Dispatch {
    Dispatch {
        attempt: AttemptRef {
            task: TaskId(7),
            generation: 1,
            machine: MachineId(1),
            incarnation: 0,
        },
        name: "test-task".into(),
        spec,
        inputs: Vec::new(),
        requirements: Requirements {
            timeout_seconds: 60,
            ..Requirements::default()
        },
        runner: RunnerKind::Process,
        gpus: Vec::new(),
        artifacts: None,
    }
}

/// Waits for `path` to hold a whole line, and returns it.
#[cfg(unix)]
async fn read_line(path: &Path) -> String {
    for _ in 0..200 {
        if let Ok(text) = std::fs::read_to_string(path) {
            if text.ends_with('\n') {
                return text.trim().to_string();
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} was never written", path.display());
}

#[cfg(unix)]
fn shell(script: &str, env: Vec<EnvVar>) -> TaskSpec {
    let mut spec = ProcessSpec::new("sh");
    spec.args = vec!["-c".into(), script.into()];
    spec.env = env;
    TaskSpec::Process(spec)
}

/// A task that prints a line and ends, on every system: this test binary,
/// naming one of its tests.
fn one_line() -> TaskSpec {
    let program = std::env::current_exe().unwrap();
    let mut spec = ProcessSpec::new(&program.display().to_string());
    spec.args = [TREE_ARGS[0], "--exact", "--ignored", "--list"]
        .map(String::from)
        .to_vec();
    TaskSpec::Process(spec)
}

/// The arguments that make this test binary run only [`tree_program`].
const TREE_ARGS: [&str; 4] = [
    "agent::tests::tree_program",
    "--exact",
    "--ignored",
    "--nocapture",
];

/// What the tests that must hold on every system (Windows too) run as a
/// task, instead of a shell: this test binary again, running only this
/// test in a role. The `parent` starts a `child`, which starts a
/// `grandchild`; each appends `<role> <pid>` to `TREE_MARK`, then sleeps
/// for two minutes. Run by anything else, it does nothing.
#[test]
#[ignore = "the program the tests run as a task, on every system"]
fn tree_program() {
    let (Ok(role), Ok(mark)) = (std::env::var("TREE_ROLE"), std::env::var("TREE_MARK")) else {
        return;
    };
    let next = match role.as_str() {
        "parent" => Some("child"),
        "child" => Some("grandchild"),
        _ => None,
    };
    let child = next.map(|next| {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(TREE_ARGS)
            .env("TREE_ROLE", next)
            .env("TREE_MARK", &mark)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    });
    {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&mark)
            .unwrap();
        // One write for the whole line: three processes append to the file
        // while the test reads it.
        let line = format!("{role} {}\n", std::process::id());
        file.write_all(line.as_bytes()).unwrap();
    }
    std::thread::sleep(Duration::from_secs(120));
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// The task that runs [`tree_program`] as its `parent`, writing to `mark`.
fn tree(mark: &Path) -> TaskSpec {
    let program = std::env::current_exe().unwrap();
    let mut spec = ProcessSpec::new(&program.display().to_string());
    spec.args = TREE_ARGS.iter().map(ToString::to_string).collect();
    spec.env = vec![
        EnvVar::plain("TREE_ROLE", "parent"),
        EnvVar::plain("TREE_MARK", &mark.display().to_string()),
    ];
    TaskSpec::Process(spec)
}

/// Waits for the whole tree of [`tree_program`] to write to `mark`, and
/// returns the process ids: parent, child, grandchild.
async fn tree_pids(mark: &Path) -> Vec<String> {
    for _ in 0..400 {
        let text = std::fs::read_to_string(mark).unwrap_or_default();
        let pids: BTreeMap<String, String> = text
            .split_inclusive('\n')
            // A line without its end is still being written.
            .filter_map(|line| line.strip_suffix('\n')?.split_once(' '))
            .map(|(role, pid)| (role.to_string(), pid.to_string()))
            .collect();
        if let (Some(parent), Some(child), Some(grandchild)) = (
            pids.get("parent"),
            pids.get("child"),
            pids.get("grandchild"),
        ) {
            return vec![parent.clone(), child.clone(), grandchild.clone()];
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the tree never wrote {}", mark.display());
}

/// The attempt the fake server saw started.
fn started(fake: &Script) -> AttemptRef {
    fake.events()
        .into_iter()
        .find_map(|event| match event {
            Event::Start(attempt) => Some(attempt),
            _ => None,
        })
        .unwrap()
}

fn alive(pid: &str) -> bool {
    crate::exec::tree::alive(pid.parse().unwrap())
}

async fn eventually_dead(pid: &str) {
    for _ in 0..200 {
        if !alive(pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("process {pid} is still alive");
}

#[cfg(unix)]
#[tokio::test]
async fn a_task_runs_and_its_output_and_result_reach_the_server() {
    let fake = Fake::default();
    let running = Running::start(fake.clone()).await;
    let marker = running.marker("pwd");
    fake.work.lock().unwrap().push_back(dispatch(shell(
        "echo hello; echo \"token=$TOKEN\"; echo warn >&2; pwd > \"$MARK\"",
        vec![
            EnvVar::sensitive("TOKEN", "hunter22-value"),
            EnvVar::plain("MARK", &marker.display().to_string()),
        ],
    )));
    running
        .until(15, "a report", |fake| !fake.reports().is_empty())
        .await;
    let (attempt, outcome) = fake.reports()[0].clone();
    assert_eq!(outcome, Outcome::Succeeded { exit_code: Some(0) });
    assert_eq!(attempt.task, TaskId(7));
    assert_eq!(attempt.incarnation, 1);
    assert_eq!(fake.starts(), 1);
    assert_eq!(fake.output(LogStream::Stdout), "hello\ntoken=[redacted]\n");
    assert_eq!(fake.output(LogStream::Stderr), "warn\n");
    // It ran in its own scratch directory, removed afterwards.
    let pwd = std::fs::read_to_string(&marker).unwrap();
    assert!(pwd.trim().ends_with("7-1-1"), "{pwd}");
    for _ in 0..50 {
        if running.work_dir_is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(running.work_dir_is_empty());
    let status = Status::load(&running.dir.0.join("agent").join("status.json")).unwrap();
    assert_eq!(status.machine, MachineId(1));
    running.stop().await.unwrap();
}

/// A process the agent lost track of after it started may have done
/// anything: it is reported fenced (its task's policy decides), never
/// refused as if nothing ran, which would requeue a `never` task.
#[test]
fn a_process_lost_after_it_started_is_never_reported_refused() {
    let log = || -> SharedLog { Arc::new(Mutex::new(LogBuffer::new(Vec::new(), 1 << 10))) };
    let (outcome, _) = Session::after_supervision(Ended::Lost("no child".into()), log()).unwrap();
    assert!(
        matches!(&outcome, Outcome::Fenced { reason } if reason.contains("not known")),
        "{outcome:?}"
    );
    let (outcome, _) =
        Session::after_supervision(Ended::NotStarted("cannot start".into()), log()).unwrap();
    assert!(matches!(outcome, Outcome::Refused { .. }), "{outcome:?}");
}

/// A conflict on the start or on the report (someone changed the same
/// records first) is asked again: the attempt runs and its result is
/// delivered, never forgotten.
#[cfg(unix)]
#[tokio::test]
async fn a_conflict_on_the_start_or_the_report_is_asked_again() {
    let fake = Fake::default();
    *fake.conflicting_starts.lock().unwrap() = 1;
    *fake.conflicting_reports.lock().unwrap() = 1;
    let running = Running::start(fake.clone()).await;
    fake.work
        .lock()
        .unwrap()
        .push_back(dispatch(shell("exit 0", Vec::new())));
    running
        .until(20, "the report asked again", |fake| {
            fake.reports().len() >= 2
        })
        .await;
    assert_eq!(fake.starts(), 2);
    for (attempt, outcome) in fake.reports() {
        assert_eq!(attempt.task, TaskId(7));
        assert_eq!(outcome, Outcome::Succeeded { exit_code: Some(0) });
    }
    running.stop().await.unwrap();
}

/// A1, the agent's side, on every system: a partition outlasts the lease,
/// the agent kills the attempt's whole process tree (a grandchild too) and
/// reports it fenced (never a success); the server, which moved on,
/// refuses that late report, and the agent forgets it.
#[tokio::test]
async fn a_partitioned_agent_kills_its_attempt_when_the_lease_runs_out() {
    let fake = Script::short_lease();
    let running = Running::start(fake.clone()).await;
    running.online().await;
    let marker = running.marker("tree");
    fake.work.lock().unwrap().push_back(dispatch(tree(&marker)));
    let pids = tree_pids(&marker).await;
    assert!(pids.iter().all(|pid| alive(pid)));

    // Only the lease can end the attempt now: it runs for a minute, and
    // the agent hears nothing from the server until every process is dead.
    // How soon after the lease they die depends on how busy the computer
    // is (ending a process on Windows starts a program); that it was the
    // lease is in the report.
    *fake.mode.lock().unwrap() = Some(Mode::Unreachable);
    for pid in &pids {
        eventually_dead(pid).await;
    }

    // The server took another attempt meanwhile: the late report is refused.
    *fake.not_current.lock().unwrap() = true;
    *fake.mode.lock().unwrap() = Some(Mode::Normal);
    running
        .until(15, "the late report", |fake| !fake.reports().is_empty())
        .await;
    let (_, outcome) = fake.reports()[0].clone();
    assert!(
        matches!(&outcome, Outcome::Fenced { reason } if reason.contains("lease ran out")),
        "reported {outcome:?}"
    );
    // Refused, and forgotten: a heartbeat after the report holds nothing,
    // and the report was not sent again before it was forgotten.
    running
        .until(15, "a heartbeat after the report holding nothing", |fake| {
            emptied_after_report(fake)
        })
        .await;
    assert_eq!(fake.reports().len(), 1, "{:?}", fake.reports());
    running.stop().await.unwrap();
}

/// Whether a heartbeat after the first report held nothing: the agent
/// forgot the attempt.
fn emptied_after_report(fake: &Script) -> bool {
    fake.events()
        .into_iter()
        .skip_while(|event| !matches!(event, Event::Report(..)))
        .any(|event| matches!(event, Event::Heartbeat { held, .. } if held.is_empty()))
}

/// The server comes back between the last try of the output and the report:
/// the report waits for the output, which would be lost behind it.
#[tokio::test]
async fn a_report_does_not_overtake_output_that_failed() {
    let fake = Fake::default();
    // As many as the agent tries before it turns to the report.
    *fake.unanswered_outputs.lock().unwrap() = 3;
    let running = Running::start(fake.clone()).await;
    fake.work.lock().unwrap().push_back(dispatch(one_line()));
    running
        .until(30, "the report", |fake| !fake.reports().is_empty())
        .await;
    assert!(
        fake.output(LogStream::Stdout).contains(TREE_ARGS[0]),
        "reported without its output: {:#?}",
        fake.events()
    );
    assert_eq!(fake.reports().len(), 1);
    running.stop().await.unwrap();
}

/// Output that never gets through does not hold the report for ever while
/// the server answers everything else.
#[tokio::test]
async fn an_attempt_is_reported_without_output_that_never_arrives() {
    let fake = Fake::default();
    *fake.unanswered_outputs.lock().unwrap() = u32::MAX;
    let running = Running::start(fake.clone()).await;
    fake.work.lock().unwrap().push_back(dispatch(one_line()));
    running
        .until(60, "the report", |fake| !fake.reports().is_empty())
        .await;
    let (_, outcome) = fake.reports()[0].clone();
    assert_eq!(outcome, Outcome::Succeeded { exit_code: Some(0) });
    assert_eq!(fake.output(LogStream::Stdout), "");
    running.stop().await.unwrap();
}

/// What a fenced attempt printed, and why it was killed, reach the server
/// once it answers again, before the report.
#[tokio::test]
async fn the_output_of_a_fenced_attempt_is_sent_when_the_server_is_back() {
    let fake = Script::short_lease();
    let running = Running::start(fake.clone()).await;
    running.online().await;
    let marker = running.marker("tree");
    fake.work.lock().unwrap().push_back(dispatch(tree(&marker)));
    let pids = tree_pids(&marker).await;
    *fake.mode.lock().unwrap() = Some(Mode::Unreachable);
    for pid in &pids {
        eventually_dead(pid).await;
    }
    // Longer than the few tries the agent gives its output on its own.
    tokio::time::sleep(Duration::from_secs(5)).await;
    *fake.mode.lock().unwrap() = Some(Mode::Normal);
    running
        .until(20, "the report", |fake| !fake.reports().is_empty())
        .await;
    assert!(
        fake.output(LogStream::Agent).contains("lease ran out"),
        "{:#?}",
        fake.events()
    );
    let events = fake.events();
    let note = events
        .iter()
        .position(|event| matches!(event, Event::Logs(_, pieces) if pieces.iter().any(|p| p.stream == LogStream::Agent)))
        .unwrap();
    let report = events
        .iter()
        .position(|event| matches!(event, Event::Report(..)))
        .unwrap();
    assert!(note < report, "the output came after the report");
    running.stop().await.unwrap();
}

/// On every system: an attempt the server fences loses its whole process
/// tree and is never reported.
#[tokio::test]
async fn an_attempt_the_server_fences_is_killed_and_never_reported() {
    let fake = Fake::default();
    let running = Running::start(fake.clone()).await;
    let marker = running.marker("tree");
    fake.work.lock().unwrap().push_back(dispatch(tree(&marker)));
    let pids = tree_pids(&marker).await;
    fake.fence.lock().unwrap().push(started(&fake));
    for pid in &pids {
        eventually_dead(pid).await;
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(fake.reports().is_empty());
    running.stop().await.unwrap();
}

/// On every system: a cancelled attempt loses its whole process tree and
/// is reported cancelled.
#[tokio::test]
async fn a_cancelled_attempt_stops_and_is_reported_cancelled() {
    let fake = Fake::default();
    let running = Running::start(fake.clone()).await;
    let marker = running.marker("tree");
    fake.work.lock().unwrap().push_back(dispatch(tree(&marker)));
    let pids = tree_pids(&marker).await;
    let attempt = started(&fake);
    fake.cancel.lock().unwrap().push(attempt);
    running
        .until(10, "the cancel report", |fake| !fake.reports().is_empty())
        .await;
    assert_eq!(fake.reports()[0], (attempt, Outcome::Cancelled));
    for pid in &pids {
        eventually_dead(pid).await;
    }
    running.stop().await.unwrap();
}

/// Cancelled during dispatch, as the server sees it: the start is answered
/// "do not run", and nothing runs or is reported.
#[tokio::test]
async fn an_attempt_cancelled_before_its_start_never_runs() {
    let fake = Fake::default();
    *fake.start_runs.lock().unwrap() = Some(false);
    let running = Running::start(fake.clone()).await;
    let marker = running.marker("ran");
    fake.work.lock().unwrap().push_back(dispatch(tree(&marker)));
    running
        .until(10, "the start", |fake| fake.starts() == 1)
        .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!marker.exists(), "it ran");
    assert!(fake.reports().is_empty());
    running.stop().await.unwrap();
}

/// A4, the agent's side: a bundle whose content is not what its digest
/// names is refused before the agent even asks to start the attempt.
#[tokio::test]
async fn a_tampered_bundle_is_refused_before_the_attempt_starts() {
    let fake = Fake::default();
    let running = Running::start(fake.clone()).await;
    let bundles = running.dir.0.join("agent").join("bundles");
    std::fs::create_dir_all(&bundles).unwrap();
    let digest: Digest = format!("sha256:{}", "ab".repeat(32)).parse().unwrap();
    std::fs::write(
        bundles.join(format!("sha256-{}.tar", digest.sha256_hex())),
        b"not what the digest names",
    )
    .unwrap();
    let marker = running.marker("ran");
    let mut task = dispatch(tree(&marker));
    task.inputs = vec![Input::Bundle { digest, path: None }];
    fake.work.lock().unwrap().push_back(task);
    running
        .until(10, "the refusal", |fake| !fake.reports().is_empty())
        .await;
    let (_, outcome) = fake.reports()[0].clone();
    assert!(
        matches!(
            outcome,
            Outcome::Refused {
                kind: RefusalKind::InputMismatch,
                ..
            }
        ),
        "{outcome:?}"
    );
    assert_eq!(fake.starts(), 0, "asked to start a tampered attempt");
    assert!(!marker.exists());
    running.stop().await.unwrap();
}

/// The attempts the last heartbeat the server saw named.
#[cfg(unix)]
fn last_held(fake: &Script) -> Option<Vec<AttemptRef>> {
    fake.events()
        .into_iter()
        .rev()
        .find_map(|event| match event {
            Event::Heartbeat { held, .. } => Some(held),
            _ => None,
        })
}

/// Fetching inputs may take longer than the lease: the attempt is kept
/// while the heartbeats that hold it reach the server. Once they do not,
/// the agent gives up preparing it when its lease runs out, as the server
/// gives it up: nothing is started or reported.
#[cfg(unix)]
#[tokio::test]
async fn preparing_an_attempt_lasts_while_the_heartbeats_keep_it() {
    use std::os::unix::fs::PermissionsExt as _;
    let fake = Script::short_lease();
    let tools = TempDir::new("slow-git");
    let git = tools.0.join("git");
    std::fs::write(&git, "#!/bin/sh\nexec sleep 60\n").unwrap();
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
    let running = Running::start_with_git(fake.clone(), Some(git)).await;
    running.online().await;
    let mut task = dispatch(shell("true", Vec::new()));
    task.inputs = vec![Input::Git {
        url: "https://example.org/source.git".into(),
        commit: "a".repeat(40),
        path: None,
    }];
    let attempt = task.attempt;
    fake.work.lock().unwrap().push_back(task);
    running
        .until(10, "a heartbeat holding it", |fake| {
            last_held(fake).is_some_and(|held| held.len() == 1)
        })
        .await;
    // Twice the lease later, renewed by every heartbeat, it is still held.
    tokio::time::sleep(Duration::from_secs(4)).await;
    let held = last_held(&fake).unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].task, attempt.task);
    assert_eq!(fake.starts(), 0);

    // The heartbeats no longer reach the server: given up within the lease.
    *fake.mode.lock().unwrap() = Some(Mode::Unreachable);
    tokio::time::sleep(Duration::from_secs(4)).await;
    *fake.mode.lock().unwrap() = Some(Mode::Normal);
    running
        .until(5, "a heartbeat holding nothing", |fake| {
            last_held(fake).is_some_and(|held| held.is_empty())
        })
        .await;
    assert_eq!(fake.starts(), 0, "started an attempt the server gave up");
    assert!(fake.reports().is_empty(), "{:?}", fake.reports());
    running.stop().await.unwrap();
}

/// A task that requires a limit this machine cannot enforce is refused,
/// never run unenforced.
#[tokio::test]
async fn required_isolation_without_enforcement_is_refused() {
    let fake = Fake::default();
    let running = Running::start(fake.clone()).await;
    let marker = running.marker("ran");
    let mut task = dispatch(tree(&marker));
    task.requirements.isolation = Isolation::Required;
    fake.work.lock().unwrap().push_back(task);
    running
        .until(10, "the refusal", |fake| !fake.reports().is_empty())
        .await;
    let (_, outcome) = fake.reports()[0].clone();
    assert!(
        matches!(
            &outcome,
            Outcome::Refused {
                kind: RefusalKind::LimitUnavailable,
                reason
            } if reason.contains("cpu, memory")
        ),
        "{outcome:?}"
    );
    assert_eq!(fake.starts(), 0);
    assert!(!marker.exists());
    running.stop().await.unwrap();
}

/// A task that must have no network is refused by a runner that cannot cut
/// it, even with best-effort isolation: never run with the network.
#[tokio::test]
async fn no_network_without_enforcement_is_refused_whatever_the_isolation() {
    let fake = Fake::default();
    let running = Running::start(fake.clone()).await;
    let marker = running.marker("ran");
    let mut task = dispatch(tree(&marker));
    task.requirements.isolation = Isolation::BestEffort;
    task.requirements.network = paapeos_core::pool::NetworkAccess::None;
    fake.work.lock().unwrap().push_back(task);
    running
        .until(10, "the refusal", |fake| !fake.reports().is_empty())
        .await;
    let (_, outcome) = fake.reports()[0].clone();
    assert!(
        matches!(
            &outcome,
            Outcome::Refused {
                kind: RefusalKind::LimitUnavailable,
                reason
            } if reason.contains("network")
        ),
        "{outcome:?}"
    );
    assert_eq!(fake.starts(), 0);
    assert!(!marker.exists());
    running.stop().await.unwrap();
}

/// On every system: a heartbeat refused as coming from an older
/// incarnation: what ran is killed, whole tree, and forgotten, and a new
/// session opens.
#[tokio::test]
async fn an_old_incarnation_kills_what_it_held_and_opens_a_new_session() {
    let fake = Fake::default();
    let running = Running::start(fake.clone()).await;
    let marker = running.marker("tree");
    fake.work.lock().unwrap().push_back(dispatch(tree(&marker)));
    let pids = tree_pids(&marker).await;
    *fake.old_incarnation.lock().unwrap() = true;
    for pid in &pids {
        eventually_dead(pid).await;
    }
    running
        .until(15, "a second session", |fake| {
            fake.events().contains(&Event::Session(2))
        })
        .await;
    running
        .until(15, "the new session's heartbeat", |fake| {
            fake.events().contains(&Event::Heartbeat {
                incarnation: 2,
                held: Vec::new(),
            })
        })
        .await;
    assert!(fake.reports().is_empty(), "reported from an old session");
    running.stop().await.unwrap();
}

/// An attempt whose lease ran out while the server took its time to say
/// the session was replaced is not reported once the agent knows it: a
/// later session cannot report for this one (issue 62).
#[cfg(unix)]
#[tokio::test]
async fn what_ended_as_the_session_was_replaced_is_not_reported_from_it() {
    let fake = Script::short_lease();
    let running = Running::start(fake.clone()).await;
    running.online().await;
    let marker = running.marker("tree");
    fake.work.lock().unwrap().push_back(dispatch(tree(&marker)));
    let pids = tree_pids(&marker).await;
    *fake.late_refusal.lock().unwrap() = true;
    *fake.old_incarnation.lock().unwrap() = true;
    for pid in &pids {
        eventually_dead(pid).await;
    }
    running
        .until(20, "a second session", |fake| {
            fake.events().contains(&Event::Session(2))
        })
        .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        fake.reports().is_empty(),
        "reported from an old session: {:?}",
        fake.events()
    );
    running.stop().await.unwrap();
}

/// Stopping the agent stops what runs (after its grace period) and reports
/// it fenced: something ran, and it did not finish.
#[cfg(unix)]
#[tokio::test]
async fn stopping_the_agent_stops_what_runs_and_reports_it() {
    let fake = Fake::default();
    let running = Running::start(fake.clone()).await;
    let marker = running.marker("pid");
    fake.work.lock().unwrap().push_back(dispatch(shell(
        "trap '' TERM; echo $$ > \"$MARK\"; sleep 120",
        vec![EnvVar::plain("MARK", &marker.display().to_string())],
    )));
    let pid = read_line(&marker).await;
    let fake_again = fake.clone();
    running.stop().await.unwrap();
    eventually_dead(&pid).await;
    let reports = fake_again.reports();
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(matches!(&reports[0].1, Outcome::Fenced { reason } if reason.contains("stopped")));
}

#[tokio::test]
async fn a_refused_credential_stops_the_agent() {
    let fake = Fake::default();
    *fake.revoked.lock().unwrap() = true;
    let running = Running::start(fake).await;
    let result = tokio::time::timeout(Duration::from_secs(10), running.agent)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(result, Err(AgentError::Revoked(_))));
    // `status` reads why, long after the log is gone.
    let status = Status::load(&AgentPaths::new(running.dir.0.join("agent")).status_file()).unwrap();
    let why = status.last_error.unwrap();
    assert!(why.contains("removed from the pool"), "{why}");
}

#[test]
fn backoff_doubles_up_to_its_maximum() {
    let mut backoff = Backoff::new(Duration::from_secs(1), Duration::from_secs(4));
    let waits: Vec<Duration> = (0..4).map(|_| backoff.wait()).collect();
    for (wait, base) in waits.iter().zip([1.0, 2.0, 4.0, 4.0]) {
        let seconds = wait.as_secs_f64();
        assert!(
            seconds >= base * 0.79 && seconds <= base * 1.21,
            "{waits:?}"
        );
    }
    backoff.reset();
    assert!(backoff.wait() <= Duration::from_millis(1210));
}

#[tokio::test]
async fn the_packages_are_reported_when_they_change_not_on_every_beat() {
    let running = Running::start(Fake::default()).await;
    let system = running.dir.0.join("system");
    std::fs::create_dir_all(system.join("etc")).unwrap();
    std::fs::create_dir_all(system.join("var/lib/dpkg")).unwrap();
    std::fs::write(system.join("etc/os-release"), "ID=debian\n").unwrap();
    let status = system.join("var/lib/dpkg/status");
    let package =
        |name: &str| format!("Package: {name}\nStatus: install ok installed\nVersion: 1\n\n");
    std::fs::write(&status, package("a")).unwrap();
    let reports = |fake: &Script| {
        fake.events()
            .into_iter()
            .filter_map(|event| match event {
                Event::Packages(count) => Some(count),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let beats = |fake: &Script| {
        fake.events()
            .iter()
            .filter(|event| matches!(event, Event::Heartbeat { .. }))
            .count()
    };
    running
        .until(20, "a report", |fake| !reports(fake).is_empty())
        .await;
    let seen = beats(&running.fake);
    running
        .until(20, "more beats", |fake| beats(fake) >= seen + 3)
        .await;
    assert_eq!(reports(&running.fake), [1]);
    // The database changes: its time moves, whatever the clock's grain. The
    // server is asked again when it refuses the report with a conflict.
    *running.fake.conflicting_packages.lock().unwrap() = 1;
    std::fs::write(&status, package("a") + &package("b")).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&status)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    running
        .until(20, "another report, twice", |fake| reports(fake).len() == 3)
        .await;
    assert_eq!(reports(&running.fake), [1, 2, 2]);
    running.stop().await.unwrap();
}

/// How often work was asked for.
fn polls(fake: &Script) -> u64 {
    fake.polls.load(Ordering::SeqCst)
}

#[cfg(unix)]
#[tokio::test]
async fn an_upgrade_waits_for_what_runs_and_takes_no_more_work() {
    let fake = Fake::default();
    let running = Running::start_with(fake.clone(), None, UpgradeMode::Any).await;
    let go = running.marker("go");
    let request = running.dir.0.join("agent").join("upgrade.request");
    fake.work.lock().unwrap().push_back(dispatch(shell(
        "while [ ! -e \"$GO\" ]; do sleep 0.1; done",
        vec![EnvVar::plain("GO", &go.display().to_string())],
    )));
    running
        .until(15, "the start", |fake| fake.starts() == 1)
        .await;
    *fake.upgrade.lock().unwrap() = Some("999.0.0".into());
    // Two heartbeats later the answer was read, and the last poll is over.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let asked = polls(&fake);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(polls(&fake), asked, "it asks for no more work");
    assert!(!request.exists(), "an attempt still runs");
    std::fs::write(&go, "").unwrap();
    running.until(15, "the request", |_| request.exists()).await;
    assert_eq!(fake.reports().len(), 1, "what ran was reported first");
    assert_eq!(std::fs::read_to_string(&request).unwrap(), "999.0.0");
    // Nobody takes it: it is withdrawn, not asked again, and work goes on.
    running
        .until(15, "work again", |fake| polls(fake) > asked)
        .await;
    assert!(!request.exists());
    running.stop().await.unwrap();
}

#[tokio::test]
async fn a_machine_that_did_not_opt_in_ignores_the_version_named() {
    let fake = Fake::default();
    *fake.upgrade.lock().unwrap() = Some("999.0.0".into());
    let running = Running::start(fake.clone()).await;
    running.online().await;
    let asked = polls(&fake);
    running
        .until(15, "more polls", |fake| polls(fake) > asked + 5)
        .await;
    assert!(!running.dir.0.join("agent").join("upgrade.request").exists());
    running.stop().await.unwrap();
}

#[tokio::test]
async fn security_updates_are_asked_of_root_once_and_their_end_comes_with_the_packages() {
    let running = Running::start(Fake::default()).await;
    let system = running.dir.0.join("system");
    std::fs::create_dir_all(system.join("etc")).unwrap();
    std::fs::create_dir_all(system.join("var/lib/dpkg")).unwrap();
    std::fs::write(system.join("etc/os-release"), "ID=debian\n").unwrap();
    std::fs::write(
        system.join("var/lib/dpkg/status"),
        "Package: a\nVersion: 1\n",
    )
    .unwrap();
    let said = |fake: &Script| {
        fake.events()
            .into_iter()
            .filter_map(|event| match event {
                Event::Maintenance(report, packages) => Some((report, packages)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let beats = |fake: &Script| {
        fake.events()
            .iter()
            .filter(|event| matches!(event, Event::Heartbeat { .. }))
            .count()
    };
    let request = running.dir.0.join("agent").join("updates.request");
    // Nothing is said to a server that asks for nothing: an older one would
    // refuse the field.
    running.until(20, "beats", |fake| beats(fake) >= 2).await;
    assert!(said(&running.fake).is_empty() && !request.exists());
    *running.fake.maintenance.lock().unwrap() = Some("one".into());
    running
        .until(20, "the request", |fake| {
            request.exists() && !said(fake).is_empty()
        })
        .await;
    assert_eq!(std::fs::read(&request).unwrap(), b"", "it says nothing");
    // Root's helper takes it; until it wrote how it ended, the run waits.
    std::fs::remove_file(&request).unwrap();
    let seen = said(&running.fake).len();
    running
        .until(20, "more beats", |fake| said(fake).len() >= seen + 2)
        .await;
    assert!(!request.exists(), "asked once");
    assert!(said(&running.fake)
        .iter()
        .all(|(report, _)| report.run == "one" && report.state == MaintenanceState::Waiting));
    std::fs::write(
        running.dir.0.join("result.json"),
        r#"{"finished_unix": 7, "error": "apt-get: exit status: 100"}"#,
    )
    .unwrap();
    let ended = |fake: &Script| {
        said(fake)
            .into_iter()
            .filter(|(report, _)| report.state != MaintenanceState::Waiting)
            .collect::<Vec<_>>()
    };
    running
        .until(20, "the end", |fake| ended(fake).len() >= 2)
        .await;
    let ends = ended(&running.fake);
    assert_eq!(ends[0].0.state, MaintenanceState::Failed);
    assert_eq!(
        ends[0].0.detail.as_deref(),
        Some("apt-get: exit status: 100")
    );
    assert!(ends[0].1, "with what the system has after it");
    assert!(!ends[1].1, "once");
    // A server that forgot asks about the same run: it is told again, with
    // the packages, and nothing runs again.
    *running.fake.maintenance.lock().unwrap() = None;
    let seen = beats(&running.fake);
    running
        .until(20, "beats without a run", |fake| beats(fake) >= seen + 3)
        .await;
    let before = ended(&running.fake).len();
    *running.fake.maintenance.lock().unwrap() = Some("one".into());
    running
        .until(20, "the end again", |fake| ended(fake).len() > before)
        .await;
    assert!(ended(&running.fake)[before].1);
    assert!(!request.exists());
    running.stop().await.unwrap();
}

#[tokio::test]
async fn what_is_seen_of_the_network_is_told_to_a_server_that_asks_and_a_turn_is_done_once() {
    let running = Running::start(Fake::default()).await;
    let told = |fake: &Script| {
        fake.events()
            .into_iter()
            .filter_map(|event| match event {
                Event::Network(report) => Some(report),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let beats = |fake: &Script| {
        fake.events()
            .iter()
            .filter(|event| matches!(event, Event::Heartbeat { .. }))
            .count()
    };
    // An older server would refuse the field.
    running.until(20, "beats", |fake| beats(fake) >= 3).await;
    assert!(told(&running.fake).is_empty());
    running.fake.wants_network.store(true, Ordering::SeqCst);
    running
        .until(20, "a look", |fake| !told(fake).is_empty())
        .await;
    let first = told(&running.fake).remove(0);
    let seat = first.look.and_then(|look| look.seat);
    assert_eq!(seat, Some(Layout::two_switches().seat("alfa")));
    *running.fake.measure.lock().unwrap() = Some(Turn {
        id: 7,
        targets: vec![Layout::two_switches().address("beta")],
        decks: 50,
        names: false,
    });
    let results = |fake: &Script| {
        let all = told(fake).into_iter();
        all.filter_map(|one| one.result.map(|result| result.id))
            .collect::<Vec<_>>()
    };
    running
        .until(20, "the result", |fake| !results(fake).is_empty())
        .await;
    // Named again, it is not done again; and what did not change is not told.
    let seen = beats(&running.fake);
    running
        .until(20, "more beats", |fake| beats(fake) >= seen + 3)
        .await;
    assert_eq!(results(&running.fake), [7]);
    assert_eq!(told(&running.fake).len(), 2);
    running.stop().await.unwrap();
}
