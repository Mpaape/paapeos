//! Tests of the server's own runner ([`Pool::sync_runner`]) without a
//! cluster: a fake [`TaskRunner`] that keeps its jobs in memory and checks
//! the store when it is asked to start one, an in-memory store and a manual
//! clock.

use super::*;
use async_trait::async_trait;
use paapeos_core::api::pool::{
    CreateEnrolment, DrainRequest, HeartbeatRequest, JoinRequest, LabelsRequest, SessionRequest,
    WorkRequest,
};
use paapeos_core::model::Role;
use paapeos_core::pool::{
    Arch, AttemptRef, AttemptState, ContainerSpec, Enforcement, EnvVar, Gpu, LogChunk, LogStream,
    Origin, Os, Outcome, Profile, Registration, RetryPolicy, RunnerKind, Sample, TaskRequest,
    TaskSpec, TaskState,
};
use paapeos_core::ports::{
    MachineRegistry, ManualClock, ProviderResult, RunnerNode, RunnerState, TaskRunner, TaskStore,
};
use paapeos_store::MemoryStore;
use std::collections::BTreeSet;

/// When the tests start.
const T0: u64 = 1_000_000;
/// A sensitive value a task carries.
const SECRET: &str = "s3cr3t-value-of-the-test";
/// The physical identity of the first node.
const NODE_A: &str = "identity-of-node-a-000000";

fn operator() -> Principal {
    Principal {
        name: "operator".into(),
        role: Role::Operator,
    }
}

/// The pool on, with a `jobs` profile whose tasks run images of
/// `registry.example.org`.
fn settings() -> PoolSettings {
    let jobs = Profile {
        images: vec!["registry.example.org/*".into()],
        ..Profile::default()
    };
    let mut settings = PoolSettings {
        enabled: true,
        ..PoolSettings::default()
    };
    settings.profiles.insert("jobs".into(), jobs);
    settings
}

/// A container task of the `jobs` profile asking for one processor and
/// 1 GiB, with a sensitive variable.
fn job(name: &str, retry: RetryPolicy) -> TaskRequest {
    let mut spec = ContainerSpec::new("registry.example.org/tools/build:1");
    spec.env = vec![
        EnvVar::plain("MODE", "release"),
        EnvVar::sensitive("API_TOKEN", SECRET),
    ];
    let mut request = TaskRequest::new(name, "build", "jobs", TaskSpec::Container(spec));
    request.requirements.cpu_millis = 1000;
    request.requirements.memory_bytes = 1 << 30;
    request.retry = retry;
    request
}

/// What a ready arm64 Linux node with 8 processors and 16 GiB reports.
fn node(name: &str, identity: &str) -> RunnerNode {
    let mut registration = Registration::new(
        name,
        identity,
        Arch::Arm64,
        Os::Linux,
        8,
        16 << 30,
        vec![RunnerKind::Cluster],
    );
    registration.disk_bytes = 100 << 30;
    registration.runners[0].enforces = Enforcement {
        cpu: true,
        memory: true,
        disk: true,
        time: true,
        network: false,
    };
    registration
        .labels
        .insert("self.cluster.node".into(), name.into());
    RunnerNode {
        registration,
        sample: Sample {
            seq: 0,
            received_unix: 0,
            cpu_free_millis: 8000,
            memory_free_bytes: 16 << 30,
            disk_free_bytes: 100 << 30,
            usage: Vec::new(),
            interfaces: Vec::new(),
            power: None,
        },
    }
}

/// What a Linux amd64 machine with an agent registers.
fn agent_registration(name: &str) -> Registration {
    Registration::new(
        name,
        &format!("identity-of-{name}-000000"),
        Arch::Amd64,
        Os::Linux,
        4,
        8 << 30,
        vec![RunnerKind::Process],
    )
}

/// What the fake runner was asked to start, and what the store said of
/// that attempt at that moment.
#[derive(Debug, Clone)]
struct Started {
    reference: AttemptRef,
    machine: String,
    stored: Option<(AttemptState, u64)>,
}

#[derive(Default)]
struct FakeState {
    nodes: Vec<RunnerNode>,
    nodes_fail: bool,
    attempts_fail: bool,
    refuse: Option<ProviderError>,
    /// Whether a stopped job stays listed (its deletion takes time).
    stop_slowly: bool,
    jobs: BTreeMap<AttemptKey, (AttemptRef, RunnerState)>,
    started: Vec<Started>,
    stops: Vec<AttemptRef>,
    logs: BTreeMap<AttemptKey, Vec<LogChunk>>,
}

/// A cluster in memory.
struct FakeRunner {
    store: Arc<MemoryStore>,
    state: Mutex<FakeState>,
}

impl FakeRunner {
    fn with<T>(&self, change: impl FnOnce(&mut FakeState) -> T) -> T {
        change(&mut self.state.lock().unwrap())
    }

    fn set(&self, reference: &AttemptRef, state: RunnerState) {
        self.with(|fake| {
            fake.jobs.insert(reference.key(), (*reference, state));
        });
    }

    fn forget(&self, reference: &AttemptRef) {
        self.with(|fake| fake.jobs.remove(&reference.key()));
    }

    fn print(&self, reference: &AttemptRef, seq: u64, text: &str) {
        self.with(|fake| {
            fake.logs
                .entry(reference.key())
                .or_default()
                .push(LogChunk {
                    seq,
                    stream: LogStream::Stdout,
                    received_unix: 0,
                    text: text.into(),
                });
        });
    }

    fn started(&self) -> Vec<Started> {
        self.with(|fake| fake.started.clone())
    }

    fn stops(&self) -> Vec<AttemptRef> {
        self.with(|fake| fake.stops.clone())
    }

    fn listed(&self) -> usize {
        self.with(|fake| fake.jobs.len())
    }
}

#[async_trait]
impl TaskRunner for FakeRunner {
    fn kind(&self) -> RunnerKind {
        RunnerKind::Cluster
    }

    async fn nodes(&self) -> ProviderResult<Vec<RunnerNode>> {
        self.with(|fake| {
            if fake.nodes_fail {
                Err(ProviderError::Unreachable("the cluster is down".into()))
            } else {
                Ok(fake.nodes.clone())
            }
        })
    }

    async fn start(
        &self,
        task: &Task,
        attempt: &AttemptRef,
        machine: &Machine,
        _gpus: &[String],
    ) -> ProviderResult<()> {
        let stored = self
            .store
            .attempts(task.id)
            .await
            .unwrap()
            .into_iter()
            .find(|stored| stored.generation == attempt.generation)
            .map(|stored| (stored.state, stored.incarnation));
        self.with(|fake| {
            fake.started.push(Started {
                reference: *attempt,
                machine: machine.name.clone(),
                stored,
            });
            if let Some(error) = &fake.refuse {
                return Err(error.clone());
            }
            fake.jobs
                .insert(attempt.key(), (*attempt, RunnerState::Pending));
            Ok(())
        })
    }

    async fn attempts(&self) -> ProviderResult<Vec<(AttemptRef, RunnerState)>> {
        self.with(|fake| {
            if fake.attempts_fail {
                Err(ProviderError::Timeout("the cluster did not answer".into()))
            } else {
                Ok(fake.jobs.values().cloned().collect())
            }
        })
    }

    async fn stop(&self, attempt: &AttemptRef) -> ProviderResult<()> {
        self.with(|fake| {
            fake.stops.push(*attempt);
            if !fake.stop_slowly {
                fake.jobs.remove(&attempt.key());
            }
        });
        Ok(())
    }

    async fn logs(&self, attempt: &AttemptRef, after: u64) -> ProviderResult<Vec<LogChunk>> {
        Ok(self.with(|fake| {
            fake.logs
                .get(&attempt.key())
                .map(|chunks| {
                    chunks
                        .iter()
                        .filter(|chunk| chunk.seq > after)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default()
        }))
    }
}

/// A pool with the fake runner over an in-memory store.
struct Bench {
    clock: Arc<ManualClock>,
    store: Arc<MemoryStore>,
    fake: Arc<FakeRunner>,
    pool: Pool,
}

fn bench(pending_seconds: u64) -> Bench {
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(T0));
    let fake = Arc::new(FakeRunner {
        store: store.clone(),
        state: Mutex::new(FakeState {
            nodes: vec![node("node-a", NODE_A)],
            ..FakeState::default()
        }),
    });
    let pool = Pool::new(store.clone(), store.clone(), clock.clone(), settings())
        .with_runner(fake.clone(), RunnerOptions { pending_seconds });
    Bench {
        clock,
        store,
        fake,
        pool,
    }
}

impl Bench {
    async fn sync(&self) -> RunnerReport {
        self.pool.sync_runner().await.unwrap()
    }

    async fn submit(&self, request: TaskRequest) -> TaskId {
        self.pool
            .submit(&operator(), request)
            .await
            .unwrap()
            .task
            .id
    }

    async fn state(&self, id: TaskId) -> TaskState {
        self.pool.task(id).await.unwrap().task.state
    }

    async fn attempt(&self, id: TaskId, generation: u32) -> Attempt {
        self.store
            .attempts(id)
            .await
            .unwrap()
            .into_iter()
            .find(|attempt| attempt.generation == generation)
            .unwrap()
    }

    async fn machines(&self) -> Vec<Machine> {
        MachineRegistry::machines(self.store.as_ref())
            .await
            .unwrap()
    }

    async fn machine(&self, id: MachineId) -> Machine {
        self.machines()
            .await
            .into_iter()
            .find(|machine| machine.id == id)
            .unwrap()
    }

    async fn audit(&self) -> Vec<AuditEvent> {
        AuditLog::recent(self.store.as_ref(), 10_000).await.unwrap()
    }

    async fn output(&self, id: TaskId) -> String {
        self.pool
            .task_logs(id, None, 100)
            .await
            .unwrap()
            .chunks
            .into_iter()
            .map(|chunk| chunk.chunk.text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// A task submitted, placed, handed to the runner and running there.
    async fn running(&self, name: &str, retry: RetryPolicy) -> (TaskId, AttemptRef) {
        let id = self.submit(job(name, retry)).await;
        assert_eq!(self.pool.tick().await.unwrap().placed, 1);
        assert_eq!(self.sync().await.started, 1);
        let reference = self.attempt(id, 1).await.reference();
        self.fake.set(&reference, RunnerState::Running);
        (id, reference)
    }
}

/// Whether `audit` holds an event of the runner for `action` whose target
/// contains `target`.
fn audited(audit: &[AuditEvent], action: &str, target: &str) -> bool {
    audit.iter().any(|event| {
        event.actor == RUNNER_ACTOR && event.action == action && event.target.contains(target)
    })
}

/// Joins `registration` with a new enrolment token and opens a session:
/// the machine and its incarnation.
async fn enrol(pool: &Pool, registration: &Registration) -> (MachineId, u64) {
    enrol_for(pool, registration, None).await
}

/// Like [`enrol`], with a token made for `machine` when given (to enrol a
/// machine already in the pool again).
async fn enrol_for(
    pool: &Pool,
    registration: &Registration,
    machine: Option<MachineId>,
) -> (MachineId, u64) {
    let token = pool
        .create_enrolment(
            &operator(),
            CreateEnrolment {
                machine,
                ..CreateEnrolment::default()
            },
        )
        .await
        .unwrap()
        .token;
    let joined = pool
        .join(JoinRequest {
            token,
            registration: registration.clone(),
            credential: None,
        })
        .await
        .unwrap();
    let session = pool
        .open_session(
            joined.machine,
            SessionRequest {
                registration: registration.clone(),
            },
        )
        .await
        .unwrap();
    (joined.machine, session.incarnation)
}

#[tokio::test]
async fn a_node_joins_the_pool_and_runs_a_container_task() {
    let bench = bench(600);
    let report = bench.sync().await;
    assert_eq!((report.joined, report.nodes), (1, 1));
    let machines = bench.machines().await;
    assert_eq!(machines.len(), 1);
    let machine = &machines[0];
    assert!(
        machine.id.0 >= 1_000_000_000,
        "far from the agents' numbers"
    );
    assert_eq!(machine.origin, Origin::Cluster);
    assert_eq!(machine.identity, NODE_A);
    assert!(machine.runner(RunnerKind::Cluster).is_some());
    assert_eq!(machine.sample.as_ref().map(|sample| sample.seq), Some(1));
    assert!(audited(&bench.audit().await, actions::DISCOVER, "joined"));

    let id = bench.submit(job("build", RetryPolicy::Never)).await;
    assert_eq!(bench.pool.tick().await.unwrap().placed, 1);
    let report = bench.sync().await;
    assert_eq!((report.started, report.refused), (1, 0));
    let started = bench.fake.started();
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].machine, "node-a");
    assert_eq!(started[0].reference.incarnation, SERVER_INCARNATION);
    assert_eq!(
        started[0].stored,
        Some((AttemptState::Running, SERVER_INCARNATION)),
        "the attempt is running in the store before the runner is asked"
    );
    assert_eq!(bench.state(id).await, TaskState::Running);
    let reference = started[0].reference;

    // It runs and prints its secret: the lease is renewed, the output kept
    // without it.
    bench.fake.set(&reference, RunnerState::Running);
    bench
        .fake
        .print(&reference, 1, &format!("using token {SECRET}"));
    bench.clock.advance(30);
    let report = bench.sync().await;
    assert_eq!(report.renewed, 1);
    let lease = bench.pool.settings().timing.lease_seconds;
    assert_eq!(bench.attempt(id, 1).await.deadline_unix, T0 + 30 + lease);
    let output = bench.output(id).await;
    assert!(output.contains("using token"));
    assert!(!output.contains(SECRET), "{output}");

    // It ends: the rest of its output is kept and the job removed.
    bench.fake.print(&reference, 2, "done");
    bench.fake.set(
        &reference,
        RunnerState::Finished(Outcome::Succeeded { exit_code: Some(0) }),
    );
    let report = bench.sync().await;
    assert_eq!((report.finished, report.stopped), (1, 1));
    assert_eq!(bench.state(id).await, TaskState::Succeeded);
    assert_eq!(bench.attempt(id, 1).await.state, AttemptState::Succeeded);
    assert!(bench.output(id).await.ends_with("done"));
    assert_eq!(bench.fake.listed(), 0);
    let audit = bench.audit().await;
    assert!(audited(
        &audit,
        actions::START,
        "handed to the cluster runner"
    ));
    assert!(audited(&audit, actions::REPORT, "succeeded"));
    assert!(audited(&audit, actions::STOP, "it ended"));

    // Nothing happens twice.
    let report = bench.sync().await;
    assert_eq!((report.finished, report.stopped), (0, 0));
}

#[tokio::test]
async fn a_failure_is_recorded_as_the_runner_says() {
    let bench = bench(600);
    bench.sync().await;
    let (id, reference) = bench.running("build", RetryPolicy::Never).await;
    bench.fake.set(
        &reference,
        RunnerState::Finished(Outcome::Failed {
            exit_code: Some(2),
            reason: "exited with 2".into(),
        }),
    );
    assert_eq!(bench.sync().await.finished, 1);
    assert_eq!(bench.state(id).await, TaskState::Failed);
    let attempt = bench.attempt(id, 1).await;
    assert_eq!(attempt.state, AttemptState::Failed);
    assert_eq!(attempt.exit_code, Some(2));
}

#[tokio::test]
async fn a_lease_is_renewed_only_while_the_node_is_ready() {
    let bench = bench(600);
    bench.sync().await;
    let (id, reference) = bench.running("build", RetryPolicy::Never).await;
    let lease = bench.pool.settings().timing.lease_seconds;

    // The node is no longer reported: the pass that learns it renews with
    // what the last one knew, the next renews nothing.
    bench.fake.with(|fake| fake.nodes.clear());
    bench.clock.advance(10);
    assert_eq!(bench.sync().await.renewed, 1);
    let deadline = bench.attempt(id, 1).await.deadline_unix;
    bench.clock.advance(10);
    assert_eq!(bench.sync().await.renewed, 0);
    assert_eq!(bench.attempt(id, 1).await.deadline_unix, deadline);

    // Its lease runs out: uncertain, then stopped, then fenced once gone.
    bench.clock.advance(lease);
    assert!(bench.pool.tick().await.unwrap().expired >= 1);
    assert_eq!(bench.attempt(id, 1).await.state, AttemptState::Uncertain);
    let report = bench.sync().await;
    assert_eq!((report.stopped, report.finished), (1, 0));
    assert_eq!(bench.fake.stops(), vec![reference]);
    assert_eq!(bench.sync().await.finished, 1);
    let attempt = bench.attempt(id, 1).await;
    assert_eq!(attempt.state, AttemptState::Fenced);
    assert!(attempt
        .reason
        .as_deref()
        .is_some_and(|reason| reason.contains("its lease ran out")));
    assert_eq!(
        bench.state(id).await,
        TaskState::AttemptUncertain,
        "a task that is not idempotent waits for an operator"
    );
}

#[tokio::test]
async fn a_runner_that_cannot_list_its_nodes_renews_nothing() {
    let bench = bench(600);
    bench.sync().await;
    let (id, _) = bench.running("build", RetryPolicy::Never).await;
    let deadline = bench.attempt(id, 1).await.deadline_unix;
    bench.fake.with(|fake| fake.nodes_fail = true);
    bench.clock.advance(10);
    // The pass reconciles (with the nodes it knew) before it fails.
    assert!(matches!(
        bench.pool.sync_runner().await,
        Err(PoolError::Unavailable(_))
    ));
    let renewed_once = bench.attempt(id, 1).await.deadline_unix;
    assert!(renewed_once > deadline);
    bench.clock.advance(10);
    assert!(bench.pool.sync_runner().await.is_err());
    assert_eq!(bench.attempt(id, 1).await.deadline_unix, renewed_once);
}

#[tokio::test]
async fn a_runner_that_cannot_list_its_attempts_starts_nothing() {
    let bench = bench(600);
    bench.sync().await;
    let id = bench.submit(job("build", RetryPolicy::Never)).await;
    assert_eq!(bench.pool.tick().await.unwrap().placed, 1);
    bench.fake.with(|fake| fake.attempts_fail = true);
    assert!(matches!(
        bench.pool.sync_runner().await,
        Err(PoolError::Unavailable(_))
    ));
    assert!(bench.fake.started().is_empty());
    assert_eq!(bench.attempt(id, 1).await.state, AttemptState::Reserved);
    bench.fake.with(|fake| fake.attempts_fail = false);
    assert_eq!(bench.sync().await.started, 1);
}

#[tokio::test]
async fn a_cancelled_attempt_is_stopped_and_ends_once_the_runner_lets_it_go() {
    let bench = bench(600);
    bench.sync().await;
    let (id, reference) = bench.running("build", RetryPolicy::Never).await;
    bench.fake.with(|fake| fake.stop_slowly = true);
    bench.pool.cancel(&operator(), id).await.unwrap();
    assert_eq!(bench.state(id).await, TaskState::Cancelling);

    let report = bench.sync().await;
    assert_eq!((report.stopped, report.finished), (1, 0));
    assert_eq!(bench.state(id).await, TaskState::Cancelling);
    // Still being deleted: asked again, recorded once, never released.
    let report = bench.sync().await;
    assert_eq!((report.stopped, report.finished), (0, 0));
    assert_eq!(bench.fake.stops().len(), 2);
    assert_eq!(bench.state(id).await, TaskState::Cancelling);
    let audit = bench.audit().await;
    let stops = audit
        .iter()
        .filter(|event| event.action == actions::STOP)
        .count();
    assert_eq!(stops, 1);
    assert!(audited(&audit, actions::STOP, "it was cancelled"));

    bench.fake.forget(&reference);
    assert_eq!(bench.sync().await.finished, 1);
    assert_eq!(bench.state(id).await, TaskState::Cancelled);
    assert_eq!(bench.attempt(id, 1).await.state, AttemptState::Cancelled);
}

#[tokio::test]
async fn what_is_not_a_current_attempt_is_stopped() {
    let bench = bench(600);
    bench.sync().await;
    let machine = bench.machines().await[0].id;

    // A job of a task the store does not know.
    let foreign = AttemptRef {
        task: TaskId(4242),
        generation: 1,
        machine,
        incarnation: SERVER_INCARNATION,
    };
    bench.fake.set(&foreign, RunnerState::Running);
    let report = bench.sync().await;
    assert_eq!((report.stopped, report.finished), (1, 0));
    assert_eq!(bench.fake.listed(), 0);
    assert!(audited(
        &bench.audit().await,
        actions::STOP,
        "it is not a current attempt"
    ));

    // A job of an attempt that already ended, listed again.
    let (id, reference) = bench.running("build", RetryPolicy::Never).await;
    bench.fake.set(
        &reference,
        RunnerState::Finished(Outcome::Succeeded { exit_code: Some(0) }),
    );
    bench.sync().await;
    assert_eq!(bench.state(id).await, TaskState::Succeeded);
    // Listed again in the very next pass (a lagging list): stopped again,
    // recorded once.
    bench.fake.set(&reference, RunnerState::Running);
    let report = bench.sync().await;
    assert_eq!((report.stopped, report.finished), (0, 0));
    assert_eq!(bench.fake.listed(), 0);
    // Listed again later, once forgotten: stopped and recorded.
    bench.sync().await;
    bench.fake.set(&reference, RunnerState::Running);
    let report = bench.sync().await;
    assert_eq!((report.stopped, report.finished), (1, 0));
    assert_eq!(bench.state(id).await, TaskState::Succeeded);
    assert_eq!(bench.fake.listed(), 0);
    let stops = bench.fake.stops();
    assert_eq!(stops.iter().filter(|stop| **stop == reference).count(), 3);
}

#[tokio::test]
async fn a_job_that_vanishes_ends_fenced_and_the_retry_policy_decides() {
    let bench = bench(600);
    bench.sync().await;
    let (never, never_ref) = bench.running("once", RetryPolicy::Never).await;
    let (again, again_ref) = bench.running("again", RetryPolicy::Idempotent).await;
    bench.fake.forget(&never_ref);
    bench.fake.forget(&again_ref);

    assert_eq!(bench.sync().await.finished, 2);
    for id in [never, again] {
        let attempt = bench.attempt(id, 1).await;
        assert_eq!(attempt.state, AttemptState::Fenced);
        assert!(attempt
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("no longer has it")));
    }
    assert_eq!(bench.state(never).await, TaskState::AttemptUncertain);
    assert_eq!(bench.state(again).await, TaskState::Queued);

    // Only the idempotent one runs again, as a new attempt.
    assert_eq!(bench.pool.tick().await.unwrap().placed, 1);
    assert_eq!(bench.sync().await.started, 1);
    assert_eq!(bench.attempt(again, 2).await.state, AttemptState::Running);
}

#[tokio::test]
async fn an_attempt_waiting_too_long_to_run_is_stopped() {
    let bench = bench(60);
    bench.sync().await;
    let id = bench.submit(job("build", RetryPolicy::Never)).await;
    bench.pool.tick().await.unwrap();
    bench.sync().await;
    let reference = bench.attempt(id, 1).await.reference();

    bench.clock.advance(30);
    let report = bench.sync().await;
    assert_eq!(report.stopped, 0, "pending, within its time");
    bench.clock.advance(31);
    let report = bench.sync().await;
    assert_eq!((report.stopped, report.finished), (1, 0));
    assert_eq!(bench.fake.stops(), vec![reference]);
    assert_eq!(bench.sync().await.finished, 1);
    let attempt = bench.attempt(id, 1).await;
    assert_eq!(attempt.state, AttemptState::Fenced);
    assert!(attempt
        .reason
        .as_deref()
        .is_some_and(|reason| reason.contains("waited more than 60 s")));
}

#[tokio::test]
async fn a_start_the_runner_refuses_puts_the_task_back_in_the_queue() {
    let bench = bench(600);
    bench.sync().await;
    bench.fake.with(|fake| {
        fake.refuse = Some(ProviderError::Unsupported(
            "tasks with inputs do not run on the cluster".into(),
        ));
    });
    let id = bench.submit(job("build", RetryPolicy::Never)).await;
    bench.pool.tick().await.unwrap();
    let report = bench.sync().await;
    assert_eq!((report.started, report.refused), (0, 1));
    let attempt = bench.attempt(id, 1).await;
    assert_eq!(attempt.state, AttemptState::Refused);
    assert!(attempt
        .reason
        .as_deref()
        .is_some_and(|reason| reason.contains("inputs")));
    assert_eq!(bench.state(id).await, TaskState::Queued);
    assert!(audited(&bench.audit().await, actions::REPORT, "refused"));

    bench.fake.with(|fake| fake.refuse = None);
    assert_eq!(bench.pool.tick().await.unwrap().placed, 1);
    assert_eq!(bench.sync().await.started, 1);
    assert_eq!(bench.attempt(id, 2).await.state, AttemptState::Running);
}

#[tokio::test]
async fn nodes_are_kept_up_to_date_with_the_operators_labels_and_drain() {
    let bench = bench(600);
    bench.sync().await;
    let first = bench.machines().await[0].clone();
    let mut labels = BTreeMap::new();
    labels.insert("zone".to_string(), "rack-1".to_string());
    bench
        .pool
        .set_labels(&operator(), first.id, LabelsRequest { labels })
        .await
        .unwrap();
    bench
        .pool
        .drain(&operator(), first.id, DrainRequest { drain: true })
        .await
        .unwrap();

    let mut broken = node("node-c", "identity-of-node-c-000000");
    broken.registration.runners.clear();
    bench.fake.with(|fake| {
        fake.nodes[0].sample.cpu_free_millis = 2500;
        fake.nodes.push(node("node-b", "identity-of-node-b-000000"));
        fake.nodes.push(broken);
    });
    bench.clock.advance(10);
    let report = bench.sync().await;
    assert_eq!(
        (report.joined, report.nodes),
        (1, 2),
        "the broken one is left out"
    );

    let machine = bench.machine(first.id).await;
    let sample = machine.sample.clone().unwrap();
    assert_eq!((sample.seq, sample.cpu_free_millis), (2, 2500));
    assert_eq!(sample.received_unix, T0 + 10);
    assert_eq!(machine.last_seen_unix, T0 + 10);
    assert!(machine.version > first.version);
    assert_eq!(
        machine.labels.get("zone").map(String::as_str),
        Some("rack-1")
    );
    assert_eq!(
        machine.labels.get("self.cluster.node").map(String::as_str),
        Some("node-a")
    );
    assert!(machine.drain);
    let ids: BTreeSet<u64> = bench
        .machines()
        .await
        .iter()
        .map(|machine| machine.id.0)
        .collect();
    assert_eq!(ids, BTreeSet::from([first.id.0, first.id.0 + 1]));
}

/// A node's GPUs that the pool's attempts hold keep their ids when other
/// pods take devices: the pool offers what is left, never more.
#[test]
fn a_nodes_gpus_keep_the_ids_its_attempts_hold() {
    let gpu = |index: u32| Gpu {
        id: format!("nvidia.com:gpu-{index}"),
        name: "a GPU model".into(),
        vendor: Some("nvidia".into()),
        memory_bytes: None,
    };
    let had: Vec<Gpu> = (0..4).map(gpu).collect();
    let held: BTreeSet<String> = ["nvidia.com:gpu-1", "nvidia.com:gpu-3"]
        .into_iter()
        .map(String::from)
        .collect();
    let ids = |gpus: Vec<Gpu>| -> Vec<String> { gpus.into_iter().map(|gpu| gpu.id).collect() };
    // Four devices, one taken by another pod: three for the pool, two of
    // them held, so one free.
    let offered: Vec<Gpu> = (0..3).map(gpu).collect();
    assert_eq!(
        ids(cluster::keep_held_gpus(&offered, &had, &held)),
        ["nvidia.com:gpu-1", "nvidia.com:gpu-3", "nvidia.com:gpu-0"]
    );
    // Other pods took all but one: the held ones stay, nothing is free.
    let offered: Vec<Gpu> = (0..1).map(gpu).collect();
    assert_eq!(
        ids(cluster::keep_held_gpus(&offered, &had, &held)),
        ["nvidia.com:gpu-1", "nvidia.com:gpu-3"]
    );
    // Nothing held: what was offered.
    let offered: Vec<Gpu> = (0..2).map(gpu).collect();
    assert_eq!(
        ids(cluster::keep_held_gpus(&offered, &had, &BTreeSet::new())),
        ["nvidia.com:gpu-0", "nvidia.com:gpu-1"]
    );
}

#[test]
fn a_node_whose_name_is_taken_gets_one_of_its_own() {
    let machine = |id: u64, name: &str| {
        Machine::new(MachineId(id), agent_registration(name), Origin::Agent, 0)
    };
    let machines = vec![machine(1, "host"), machine(2, "host-node")];
    assert_eq!(cluster::free_name("other", &machines), "other");
    assert_eq!(cluster::free_name("host", &machines), "host-node-2");
    let long = "n".repeat(paapeos_core::pool::limits::NAME_MAX);
    let taken = vec![machine(3, &long)];
    let free = cluster::free_name(&long, &taken);
    assert_eq!(free.len(), paapeos_core::pool::limits::NAME_MAX);
    assert!(free.ends_with("-node"));
    assert!(paapeos_core::pool::validate_name("name", &free).is_ok());
}

#[tokio::test]
async fn a_host_with_an_agent_and_a_node_is_one_machine() {
    let bench = bench(600);
    bench.fake.with(|fake| fake.nodes.clear());
    // Same physical identity, another name.
    let by_identity = agent_registration("host-b");
    let (b, _) = enrol(&bench.pool, &by_identity).await;
    // Same name, another physical identity: another host, never joined by
    // its name alone.
    let by_name = agent_registration("host-c");
    let (c, _) = enrol(&bench.pool, &by_name).await;
    bench.fake.with(|fake| {
        fake.nodes = vec![
            node("node-b", &by_identity.identity),
            node("host-c", "identity-of-the-node-host-c"),
        ];
    });

    let report = bench.sync().await;
    assert_eq!((report.joined, report.nodes), (1, 2));
    assert_eq!(bench.machines().await.len(), 3);
    let machine = bench.machine(b).await;
    assert_eq!(machine.name, "host-b");
    assert_eq!(machine.origin, Origin::Agent);
    let kinds: Vec<_> = machine.runners.iter().map(|runner| runner.kind).collect();
    assert_eq!(kinds, vec![RunnerKind::Process, RunnerKind::Cluster]);
    assert_eq!(
        machine.labels.get("self.cluster.node").map(String::as_str),
        Some("node-b")
    );
    let agent_c = bench.machine(c).await;
    assert_eq!(agent_c.runner(RunnerKind::Cluster), None, "joined by name");
    assert_eq!(agent_c.labels.get("self.cluster.node"), None);
    let node_c = bench
        .machines()
        .await
        .into_iter()
        .find(|machine| machine.identity == "identity-of-the-node-host-c")
        .expect("the node is a machine of its own");
    assert_eq!(node_c.origin, Origin::Cluster);
    assert_eq!(node_c.name, "host-c-node", "a name of its own");
    assert_eq!(
        node_c.labels.get("self.cluster.node").map(String::as_str),
        Some("host-c")
    );
    assert!(audited(
        &bench.audit().await,
        actions::DISCOVER,
        "runs attempts of the cluster runner too"
    ));
    let version = bench.machine(b).await.version;
    bench.sync().await;
    assert_eq!(bench.machine(b).await.version, version, "nothing new");

    // Its node goes away: the agent's runners stay.
    bench.fake.with(|fake| fake.nodes.clear());
    bench.sync().await;
    let kinds: Vec<_> = bench
        .machine(b)
        .await
        .runners
        .iter()
        .map(|runner| runner.kind)
        .collect();
    assert_eq!(kinds, vec![RunnerKind::Process]);
    assert!(audited(
        &bench.audit().await,
        actions::DISCOVER,
        "no longer runs attempts"
    ));
}

#[tokio::test]
async fn the_agent_of_a_node_never_touches_what_the_server_runs() {
    let bench = bench(600);
    let registration = agent_registration("host-b");
    bench
        .fake
        .with(|fake| fake.nodes = vec![node("node-b", &registration.identity)]);
    let (id, incarnation) = enrol(&bench.pool, &registration).await;
    bench.sync().await;
    let heartbeat = |incarnation: u64, seq: u64| HeartbeatRequest {
        incarnation,
        sample: Sample {
            seq,
            received_unix: 0,
            cpu_free_millis: 4000,
            memory_free_bytes: 8 << 30,
            disk_free_bytes: 0,
            usage: Vec::new(),
            interfaces: Vec::new(),
            power: None,
        },
        held: Vec::new(),
        packages: None,
        maintenance: None,
        network: None,
    };
    bench
        .pool
        .heartbeat(id, heartbeat(incarnation, 1))
        .await
        .unwrap();

    // Only the node can run a container here: reserved for the server.
    let task = bench.submit(job("build", RetryPolicy::Never)).await;
    assert_eq!(bench.pool.tick().await.unwrap().placed, 1);
    let work = bench
        .pool
        .work(
            id,
            WorkRequest {
                incarnation,
                wait_seconds: 0,
            },
        )
        .await
        .unwrap();
    assert!(work.work.is_none(), "never handed to the agent");
    assert_eq!(bench.sync().await.started, 1);
    let reference = bench.attempt(task, 1).await.reference();
    assert_eq!(reference.machine, id);
    bench.fake.set(&reference, RunnerState::Running);

    // The agent starts again, beats without it, and joins again.
    let session = bench
        .pool
        .open_session(
            id,
            SessionRequest {
                registration: registration.clone(),
            },
        )
        .await
        .unwrap();
    let beat = bench
        .pool
        .heartbeat(id, heartbeat(session.incarnation, 2))
        .await
        .unwrap();
    assert!(!beat.fence.contains(&reference) && !beat.cancel.contains(&reference));
    let machine = bench.machine(id).await;
    assert!(
        machine.runner(RunnerKind::Cluster).is_some(),
        "the node's runner is kept across the agent's starts"
    );
    assert_eq!(
        machine.labels.get("self.cluster.node").map(String::as_str),
        Some("node-b")
    );
    enrol_for(&bench.pool, &registration, Some(id)).await;
    let attempt = bench.attempt(task, 1).await;
    assert_eq!(
        (attempt.state, attempt.incarnation),
        (AttemptState::Running, SERVER_INCARNATION)
    );
    assert_eq!(bench.sync().await.renewed, 1);

    // Removing the machine settles it too, and the job is stopped.
    bench.pool.remove_machine(&operator(), id).await.unwrap();
    let attempt = bench.attempt(task, 1).await;
    assert_ne!(attempt.state, AttemptState::Running);
    bench.sync().await;
    assert!(bench.fake.stops().contains(&reference));
}

#[tokio::test]
async fn after_a_restart_the_first_pass_reconciles_what_the_cluster_runs() {
    let bench = bench(600);
    bench.sync().await;
    let (id, reference) = bench.running("build", RetryPolicy::Never).await;
    let machine = reference.machine;
    let orphan = AttemptRef {
        task: TaskId(4242),
        generation: 3,
        machine,
        incarnation: SERVER_INCARNATION,
    };
    bench.fake.set(&orphan, RunnerState::Running);

    // A new server over the same store and cluster.
    bench.clock.advance(20);
    let restarted = Pool::new(
        bench.store.clone(),
        bench.store.clone(),
        bench.clock.clone(),
        settings(),
    )
    .with_runner(
        bench.fake.clone(),
        RunnerOptions {
            pending_seconds: 600,
        },
    );
    restarted.recover().await.unwrap();
    let report = restarted.sync_runner().await.unwrap();
    assert_eq!(report.stopped, 1, "only the job the store does not know");
    assert_eq!(report.finished, 0);
    assert_eq!(report.joined, 0, "the node is the machine it was");
    assert_eq!(bench.machines().await.len(), 1);
    assert_eq!(bench.fake.stops(), vec![orphan]);
    assert_eq!(bench.attempt(id, 1).await.state, AttemptState::Running);

    // Its node is known now: the next pass renews and follows it.
    bench.clock.advance(10);
    assert_eq!(restarted.sync_runner().await.unwrap().renewed, 1);
    bench.fake.set(
        &reference,
        RunnerState::Finished(Outcome::Succeeded { exit_code: Some(0) }),
    );
    assert_eq!(restarted.sync_runner().await.unwrap().finished, 1);
    assert_eq!(bench.state(id).await, TaskState::Succeeded);
}

#[tokio::test]
async fn a_pool_without_a_runner_does_nothing() {
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(T0));
    let pool = Pool::new(store.clone(), store, clock, settings());
    assert!(!pool.has_runner());
    assert_eq!(pool.sync_runner().await.unwrap(), RunnerReport::default());
    assert!(bench(600).pool.has_runner());
}

#[tokio::test]
async fn an_agent_cannot_say_what_only_the_cluster_says() {
    let bench = bench(600);
    let token = || async {
        bench
            .pool
            .create_enrolment(&operator(), CreateEnrolment::default())
            .await
            .unwrap()
            .token
    };

    // The cluster runner, announced by an agent.
    let mut runner = agent_registration("host-d");
    runner.runners = node("host-d", &runner.identity).registration.runners;
    let refused = bench
        .pool
        .join(JoinRequest {
            token: token().await,
            registration: runner,
            credential: None,
        })
        .await
        .expect_err("the cluster runner is the server's");
    assert_eq!(refused.kind(), Some(PoolRefusalKind::Invalid));

    // A label that would steer the server's attempts to another node.
    let mut steering = agent_registration("host-e");
    steering
        .labels
        .insert(format!("{CLUSTER_LABEL_PREFIX}node"), "node-a".into());
    let refused = bench
        .pool
        .join(JoinRequest {
            token: token().await,
            registration: steering.clone(),
            credential: None,
        })
        .await
        .expect_err("written by the cluster runner only");
    assert_eq!(refused.kind(), Some(PoolRefusalKind::Invalid));

    // Nor when the agent starts again.
    let honest = agent_registration("host-e");
    let (id, _) = enrol(&bench.pool, &honest).await;
    let refused = bench
        .pool
        .open_session(
            id,
            SessionRequest {
                registration: steering,
            },
        )
        .await
        .expect_err("refused at every start");
    assert_eq!(refused.kind(), Some(PoolRefusalKind::Invalid));
}

#[tokio::test]
async fn a_host_whose_labels_leave_no_room_for_its_node_keeps_its_agents_runners() {
    let bench = bench(600);
    let mut crowded = agent_registration("host-f");
    for index in 0..paapeos_core::pool::limits::LABELS_MAX {
        crowded
            .labels
            .insert(format!("self.label{index:02}"), "x".into());
    }
    let (id, _) = enrol(&bench.pool, &crowded).await;
    bench
        .fake
        .with(|fake| fake.nodes = vec![node("node-f", &crowded.identity)]);
    let report = bench.sync().await;
    assert_eq!((report.nodes, report.joined), (0, 0));
    let machine = bench.machine(id).await;
    assert!(
        machine.runner(RunnerKind::Cluster).is_none(),
        "never a cluster runner without the node to pin attempts to"
    );
    assert_eq!(bench.machines().await.len(), 1);
}
