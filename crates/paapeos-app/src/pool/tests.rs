//! Tests of the pool's use cases, without network: an in-memory store (or
//! a redb file, for the restarts), a manual clock and a fake agent that
//! calls the use cases the way the real one calls the API.

use super::*;
use async_trait::async_trait;
use paapeos_core::api::pool::{
    BundlePiece, CreateEnrolment, Dispatch, DrainRequest, HeartbeatRequest, HeartbeatResponse,
    JoinRequest, LabelsRequest, LogPiece, LogsRequest, ReportRequest, SessionRequest, StartRequest,
    WorkRequest,
};
use paapeos_core::model::Role;
use paapeos_core::pool::ArtifactStore as _;
use paapeos_core::pool::{
    Arch, AttemptRef, AttemptState, Connectivity, Digest, EnvVar, Input, Isolation, Joined,
    LogStream, Os, Outcome, Power, Priority, ProcessSpec, Profile, RefusalKind, Registration,
    RetryPolicy, RunnerKind, Sample, StoreResult, Submission, Submitted, TaskQuery, TaskRequest,
    TaskSpec, TaskState, BUNDLE_PIECE_MAX_BYTES,
};
use paapeos_core::ports::{MachineRegistry, ManualClock, ProviderResult, TaskStore};
use paapeos_store::{MemoryBundles, MemoryStore, RedbStore};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Barrier;

/// When the tests start.
const T0: u64 = 1_000_000;
/// A sensitive value a task carries.
const SECRET: &str = "s3cr3t-value-of-the-test";

fn operator() -> Principal {
    Principal {
        name: "operator".into(),
        role: Role::Operator,
    }
}

fn viewer() -> Principal {
    Principal {
        name: "viewer".into(),
        role: Role::Viewer,
    }
}

/// The pool on, with a `build` profile that may run `make`, and a
/// `sealed` one whose tasks require their limits enforced.
fn settings() -> PoolSettings {
    let build = Profile {
        commands: vec!["make".into()],
        ..Profile::default()
    };
    let sealed = Profile {
        isolation: Some(Isolation::Required),
        ..build.clone()
    };
    let mut settings = PoolSettings {
        enabled: true,
        ..PoolSettings::default()
    };
    settings.profiles.insert("build".into(), build);
    settings.profiles.insert("sealed".into(), sealed);
    settings
}

/// A `make` task under the `build` profile asking for `cpu_millis`, with a
/// sensitive variable.
fn request(name: &str, retry: RetryPolicy, cpu_millis: u64) -> TaskRequest {
    let mut spec = ProcessSpec::new("make");
    spec.args = vec!["all".into()];
    spec.env = vec![
        EnvVar::plain("MODE", "release"),
        EnvVar::sensitive("API_TOKEN", SECRET),
    ];
    let mut request = TaskRequest::new(name, "build", "build", TaskSpec::Process(spec));
    request.requirements.cpu_millis = cpu_millis;
    request.requirements.memory_bytes = 1 << 30;
    request.retry = retry;
    request
}

/// What a Linux amd64 machine with 4 processors and 8 GiB registers.
fn registration(name: &str) -> Registration {
    let mut registration = Registration::new(
        name,
        &format!("identity-of-{name}-000000"),
        Arch::Amd64,
        Os::Linux,
        4,
        8 << 30,
        vec![RunnerKind::Process],
    );
    registration.disk_bytes = 100 << 30;
    registration
}

/// A pool over an in-memory store.
struct Lab {
    clock: Arc<ManualClock>,
    store: Arc<MemoryStore>,
    pool: Pool,
}

fn lab() -> Lab {
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(T0));
    let pool = Pool::new(store.clone(), store.clone(), clock.clone(), settings());
    Lab { clock, store, pool }
}

impl Lab {
    async fn audit(&self) -> Vec<AuditEvent> {
        self.store.recent(10_000).await.unwrap()
    }

    async fn submit(&self, name: &str, retry: RetryPolicy, cpu_millis: u64) -> TaskId {
        self.pool
            .submit(&operator(), request(name, retry, cpu_millis))
            .await
            .unwrap()
            .task
            .id
    }

    async fn state(&self, id: TaskId) -> TaskState {
        self.pool.task(id).await.unwrap().task.state
    }
}

/// Whether `audit` holds an event of `action` whose outcome is like
/// `outcome` and whose target contains `target`.
fn audited(audit: &[AuditEvent], action: &str, outcome: &str, target: &str) -> bool {
    audit.iter().any(|event| {
        let kind = match &event.outcome {
            AuditOutcome::Succeeded => "succeeded",
            AuditOutcome::Refused(_) => "refused",
            AuditOutcome::Failed(_) => "failed",
            AuditOutcome::Requested => "requested",
            _ => "unknown",
        };
        event.action == action && kind == outcome && event.target.contains(target)
    })
}

/// A fake agent: what the real one sends, without network.
struct Agent {
    id: MachineId,
    credential: String,
    registration: Registration,
    incarnation: u64,
    seq: u64,
}

impl Agent {
    /// Joins `pool` as `name` with a new token, and opens a session.
    async fn enrol(pool: &Pool, name: &str) -> Agent {
        Agent::enrol_as(pool, registration(name)).await
    }

    async fn enrol_as(pool: &Pool, registration: Registration) -> Agent {
        Agent::join(pool, registration, None, None).await.unwrap()
    }

    /// The same machine joining again with a new token made for no machine,
    /// proving itself with the credential it holds.
    async fn rejoin(&self, pool: &Pool) -> Agent {
        let credential = Some(self.credential.clone());
        Agent::join(pool, self.registration.clone(), None, credential)
            .await
            .unwrap()
    }

    /// Joins with a new token (made for `machine` when given), sending
    /// `credential` when given; the refusal otherwise.
    async fn join(
        pool: &Pool,
        registration: Registration,
        machine: Option<MachineId>,
        credential: Option<String>,
    ) -> Result<Agent, PoolError> {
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
                credential,
            })
            .await?;
        let mut agent = Agent {
            id: joined.machine,
            credential: joined.credential,
            registration,
            incarnation: 0,
            seq: 0,
        };
        agent.session(pool).await;
        Ok(agent)
    }

    /// The agent starts: a new session and incarnation.
    async fn session(&mut self, pool: &Pool) {
        let session = pool
            .open_session(
                self.id,
                SessionRequest {
                    registration: self.registration.clone(),
                },
            )
            .await
            .unwrap();
        self.incarnation = session.incarnation;
    }

    fn sample(&mut self) -> Sample {
        self.seq += 1;
        Sample {
            seq: self.seq,
            received_unix: 0,
            cpu_free_millis: 4000,
            memory_free_bytes: 8 << 30,
            disk_free_bytes: 100 << 30,
            usage: Vec::new(),
            interfaces: Vec::new(),
            power: None,
        }
    }

    async fn beat(&mut self, pool: &Pool, held: &[AttemptRef]) -> HeartbeatResponse {
        self.try_beat(pool, held).await.unwrap()
    }

    async fn try_beat(
        &mut self,
        pool: &Pool,
        held: &[AttemptRef],
    ) -> Result<HeartbeatResponse, PoolError> {
        let sample = self.sample();
        pool.heartbeat(
            self.id,
            HeartbeatRequest {
                incarnation: self.incarnation,
                sample,
                held: held.to_vec(),
                packages: None,
                maintenance: None,
            },
        )
        .await
    }

    async fn fetch(&self, pool: &Pool) -> Option<Dispatch> {
        pool.work(
            self.id,
            WorkRequest {
                incarnation: self.incarnation,
                wait_seconds: 0,
            },
        )
        .await
        .unwrap()
        .work
    }

    async fn start(&self, pool: &Pool, attempt: AttemptRef) -> Result<bool, PoolError> {
        pool.start(self.id, StartRequest { attempt })
            .await
            .map(|started| started.run)
    }

    async fn log(
        &self,
        pool: &Pool,
        attempt: AttemptRef,
        seq: u64,
        text: &str,
    ) -> Result<u32, PoolError> {
        pool.append_logs(
            self.id,
            LogsRequest {
                attempt,
                pieces: vec![LogPiece {
                    seq,
                    stream: LogStream::Stdout,
                    text: text.into(),
                }],
            },
        )
        .await
        .map(|logs| logs.accepted)
    }

    async fn report(
        &self,
        pool: &Pool,
        attempt: AttemptRef,
        outcome: Outcome,
    ) -> Result<TaskState, PoolError> {
        pool.report(self.id, ReportRequest { attempt, outcome })
            .await
            .map(|report| report.task)
    }

    /// Fetches the attempt the scheduler reserved for it, and starts it.
    async fn take(&self, pool: &Pool) -> AttemptRef {
        let work = self.fetch(pool).await.expect("an attempt to run");
        assert!(self.start(pool, work.attempt).await.unwrap());
        work.attempt
    }
}

fn success() -> Outcome {
    Outcome::Succeeded { exit_code: Some(0) }
}

fn kind(result: Result<impl std::fmt::Debug, PoolError>) -> PoolRefusalKind {
    result.unwrap_err().kind().expect("a refusal")
}

// ------------------------------------------------------------- whole flow

#[tokio::test]
async fn a_task_runs_from_enrolment_to_success() {
    let lab = lab();
    let pool = &lab.pool;

    // An operator creates a token; the machine joins with it, starts, and
    // reports its load.
    let mut agent = Agent::enrol(pool, "builder").await;
    let caller = pool.authenticate(&agent.credential).await.unwrap().unwrap();
    assert_eq!(caller.id, agent.id);
    assert_eq!(caller.actor, "machine:builder");
    agent.beat(pool, &[]).await;
    let machines = pool.machines().await.unwrap();
    assert_eq!(machines.machines.len(), 1);
    assert_eq!(machines.machines[0].connectivity, Connectivity::Online);

    // An operator submits; the API never shows the sensitive value.
    let submitted = pool
        .submit(&operator(), request("compile", RetryPolicy::Never, 1000))
        .await
        .unwrap();
    assert!(!submitted.replayed);
    assert!(!serde_json::to_string(&submitted).unwrap().contains(SECRET));
    let id = submitted.task.id;

    // The scheduler places it; the agent fetches it, with the value it
    // needs to run it.
    let report = pool.tick().await.unwrap();
    assert_eq!(report.placed, 1);
    assert_eq!(lab.state(id).await, TaskState::Reserved);
    let work = agent.fetch(pool).await.unwrap();
    assert_eq!(work.name, "compile");
    assert_eq!(work.runner, RunnerKind::Process);
    assert!(serde_json::to_string(&work.spec).unwrap().contains(SECRET));
    assert_eq!(lab.state(id).await, TaskState::Dispatched);

    // It starts, runs with its lease renewed, logs and reports.
    assert!(agent.start(pool, work.attempt).await.unwrap());
    assert_eq!(lab.state(id).await, TaskState::Running);
    lab.clock.advance(10);
    let beat = agent.beat(pool, &[work.attempt]).await;
    assert_eq!(beat.renewed, vec![work.attempt]);
    assert!(beat.fence.is_empty() && beat.cancel.is_empty());
    let line = format!("token is {SECRET}");
    assert_eq!(agent.log(pool, work.attempt, 1, &line).await.unwrap(), 1);
    // A resend of the same piece is not kept twice.
    assert_eq!(agent.log(pool, work.attempt, 1, &line).await.unwrap(), 0);
    assert_eq!(agent.log(pool, work.attempt, 2, "done").await.unwrap(), 1);
    let state = agent.report(pool, work.attempt, success()).await.unwrap();
    assert_eq!(state, TaskState::Succeeded);

    // What viewers read: the task, its attempt, its output redacted.
    let detail = pool.task(id).await.unwrap();
    assert_eq!(detail.task.state, TaskState::Succeeded);
    assert_eq!(detail.attempts.len(), 1);
    assert_eq!(detail.attempts[0].state, AttemptState::Succeeded);
    assert_eq!(detail.attempts[0].exit_code, Some(0));
    assert!(!serde_json::to_string(&detail).unwrap().contains(SECRET));
    let logs = pool.task_logs(id, None, 100).await.unwrap();
    assert_eq!(logs.chunks.len(), 2);
    assert!(logs.chunks[0].chunk.text.starts_with("token is "));
    assert!(!logs.chunks[0].chunk.text.contains(SECRET));
    // Reading on from the cursor gives nothing new, and the same cursor.
    let after = pool.task_logs(id, logs.next, 100).await.unwrap();
    assert!(after.chunks.is_empty());
    assert_eq!(after.next, logs.next);
    let list = pool.tasks(false, None, 10).await.unwrap();
    assert_eq!(list.tasks.len(), 1);
    assert!(pool.tasks(true, None, 10).await.unwrap().tasks.is_empty());

    // Every step is in the audit log.
    let audit = lab.audit().await;
    for (action, outcome) in [
        (actions::ENROLMENT, "requested"),
        (actions::ENROLMENT, "succeeded"),
        (actions::JOIN, "succeeded"),
        (actions::SESSION, "succeeded"),
        (actions::SUBMIT, "requested"),
        (actions::SUBMIT, "succeeded"),
        (actions::RESERVE, "succeeded"),
        (actions::START, "succeeded"),
        (actions::REPORT, "succeeded"),
    ] {
        assert!(audited(&audit, action, outcome, ""), "{action} {outcome}");
    }
    assert!(audit
        .iter()
        .all(|event| !event.target.contains(SECRET) && !event.target.contains(&agent.credential)));
}

#[tokio::test]
async fn output_is_refused_after_the_report() {
    let lab = lab();
    let pool = &lab.pool;
    let mut agent = Agent::enrol(pool, "builder").await;
    agent.beat(pool, &[]).await;
    lab.submit("compile", RetryPolicy::Never, 1000).await;
    pool.tick().await.unwrap();
    let attempt = agent.take(pool).await;
    agent.report(pool, attempt, success()).await.unwrap();
    let late = agent.log(pool, attempt, 1, "late").await;
    assert_eq!(kind(late), PoolRefusalKind::NotCurrent);
}

#[tokio::test]
async fn a_report_sent_again_changes_nothing() {
    let lab = lab();
    let pool = &lab.pool;
    let mut agent = Agent::enrol(pool, "builder").await;
    agent.beat(pool, &[]).await;
    let id = lab.submit("compile", RetryPolicy::Never, 1000).await;
    pool.tick().await.unwrap();
    let attempt = agent.take(pool).await;
    // A start asked again (its answer was lost) runs, and counts once.
    assert!(agent.start(pool, attempt).await.unwrap());
    let failed = Outcome::Failed {
        exit_code: Some(2),
        reason: "exit status 2".into(),
    };
    let first = agent.report(pool, attempt, failed.clone()).await.unwrap();
    let again = agent.report(pool, attempt, failed).await.unwrap();
    assert_eq!(first, again);
    let detail = pool.task(id).await.unwrap();
    assert_eq!(detail.attempts.len(), 1);
    assert_eq!(detail.attempts[0].state, AttemptState::Failed);
    let reports = lab
        .audit()
        .await
        .iter()
        .filter(|event| event.action == actions::REPORT)
        .count();
    assert_eq!(reports, 1);
}

// ------------------------------------------------------------- who may do what

#[tokio::test]
async fn only_an_operator_changes_the_pool() {
    let lab = lab();
    let pool = &lab.pool;
    let agent = Agent::enrol(pool, "builder").await;
    let id = lab.submit("compile", RetryPolicy::Never, 1000).await;
    let reader = viewer();
    assert_eq!(
        kind(
            pool.create_enrolment(&reader, CreateEnrolment::default())
                .await
        ),
        PoolRefusalKind::Policy
    );
    assert_eq!(
        kind(
            pool.submit(&reader, request("x", RetryPolicy::Never, 1))
                .await
        ),
        PoolRefusalKind::Policy
    );
    assert_eq!(
        kind(pool.cancel(&reader, id).await),
        PoolRefusalKind::Policy
    );
    assert_eq!(kind(pool.retry(&reader, id).await), PoolRefusalKind::Policy);
    assert_eq!(
        kind(
            pool.drain(&reader, agent.id, DrainRequest { drain: true })
                .await
        ),
        PoolRefusalKind::Policy
    );
    assert_eq!(
        kind(
            pool.set_labels(
                &reader,
                agent.id,
                LabelsRequest {
                    labels: BTreeMap::new()
                }
            )
            .await
        ),
        PoolRefusalKind::Policy
    );
    assert_eq!(
        kind(pool.remove_machine(&reader, agent.id).await),
        PoolRefusalKind::Policy
    );
    // A machine's own principal is no operator either.
    let machine = Principal {
        name: "machine:builder".into(),
        role: Role::Machine,
    };
    assert_eq!(
        kind(
            pool.submit(&machine, request("x", RetryPolicy::Never, 1))
                .await
        ),
        PoolRefusalKind::Policy
    );
    let refusals = lab
        .audit()
        .await
        .iter()
        .filter(|event| {
            matches!(event.outcome, AuditOutcome::Refused(_))
                && (event.actor == "viewer" || event.actor == "machine:builder")
        })
        .count();
    assert_eq!(refusals, 8);
    // Viewers read.
    assert_eq!(pool.tasks(true, None, 10).await.unwrap().tasks.len(), 1);
    assert_eq!(pool.machine(agent.id).await.unwrap().machine.id, agent.id);
}

#[tokio::test]
async fn a_task_outside_its_profile_is_refused() {
    let lab = lab();
    let pool = &lab.pool;
    let mut other = request("x", RetryPolicy::Never, 1000);
    other.spec = TaskSpec::Process(ProcessSpec::new("rm"));
    assert_eq!(
        kind(pool.submit(&operator(), other).await),
        PoolRefusalKind::Policy
    );
    let mut unknown = request("x", RetryPolicy::Never, 1000);
    unknown.profile = "nobody".into();
    assert_eq!(
        kind(pool.submit(&operator(), unknown).await),
        PoolRefusalKind::Policy
    );
    let mut invalid = request("x", RetryPolicy::Never, 1000);
    invalid.name = String::new();
    assert_eq!(
        kind(pool.submit(&operator(), invalid).await),
        PoolRefusalKind::Invalid
    );
    assert!(audited(&lab.audit().await, actions::SUBMIT, "refused", "x"));
    assert!(pool.tasks(false, None, 10).await.unwrap().tasks.is_empty());
}

#[tokio::test]
async fn a_machine_cannot_act_on_another_machines_attempt() {
    let lab = lab();
    let pool = &lab.pool;
    let mut owner = Agent::enrol(pool, "owner").await;
    let mut other = Agent::enrol(pool, "other").await;
    owner.beat(pool, &[]).await;
    lab.submit("compile", RetryPolicy::Never, 1000).await;
    // Only the owner is reconciled, so the task goes there.
    pool.tick().await.unwrap();
    other.beat(pool, &[]).await;
    assert!(other.fetch(pool).await.is_none());
    let attempt = owner.fetch(pool).await.unwrap().attempt;
    assert_eq!(attempt.machine, owner.id);

    assert_eq!(
        kind(other.start(pool, attempt).await),
        PoolRefusalKind::NotCurrent
    );
    assert!(owner.start(pool, attempt).await.unwrap());
    assert_eq!(
        kind(other.log(pool, attempt, 1, "x").await),
        PoolRefusalKind::NotCurrent
    );
    assert_eq!(
        kind(other.report(pool, attempt, success()).await),
        PoolRefusalKind::NotCurrent
    );
    // Naming it as its own does not help either.
    let forged = AttemptRef {
        machine: other.id,
        ..attempt
    };
    assert_eq!(
        kind(other.report(pool, forged, success()).await),
        PoolRefusalKind::NotCurrent
    );
    // And holding it in a heartbeat only gets it fenced.
    let beat = other.beat(pool, &[attempt]).await;
    assert!(beat.renewed.is_empty());
    let audit = lab.audit().await;
    assert!(audited(
        &audit,
        actions::START,
        "refused",
        &attempt.to_string()
    ));
    assert!(audited(&audit, actions::REPORT, "refused", ""));
    assert_eq!(
        owner.report(pool, attempt, success()).await.unwrap(),
        TaskState::Succeeded
    );
}

// ------------------------------------------------------------- enrolment

#[tokio::test]
async fn an_enrolment_token_is_used_once_and_expires() {
    let lab = lab();
    let pool = &lab.pool;
    let token = pool
        .create_enrolment(&operator(), CreateEnrolment::default())
        .await
        .unwrap()
        .token;
    assert!(token.starts_with(ENROLMENT_PREFIX));
    let join = |name: &str| JoinRequest {
        token: token.clone(),
        registration: registration(name),
        credential: None,
    };
    let joined = pool.join(join("first")).await.unwrap();
    assert!(joined.credential.starts_with(CREDENTIAL_PREFIX));
    assert_eq!(
        kind(pool.join(join("second")).await),
        PoolRefusalKind::Enrolment
    );

    let short = pool
        .create_enrolment(
            &operator(),
            CreateEnrolment {
                ttl_seconds: Some(60),
                note: Some("rack".into()),
                machine: None,
            },
        )
        .await
        .unwrap();
    lab.clock.advance(61);
    let late = pool
        .join(JoinRequest {
            token: short.token,
            registration: registration("late"),
            credential: None,
        })
        .await;
    assert_eq!(kind(late), PoolRefusalKind::Enrolment);
    let wrong = pool
        .create_enrolment(
            &operator(),
            CreateEnrolment {
                ttl_seconds: Some(1),
                note: None,
                machine: None,
            },
        )
        .await;
    assert_eq!(kind(wrong), PoolRefusalKind::Invalid);
    // The log says why the first refusal happened, not who the caller
    // claimed to be: nothing it said is written before its token is proven.
    let audit = lab.audit().await;
    assert!(audit.iter().any(|event| event.action == actions::JOIN
        && event.actor == "anonymous"
        && event.outcome == AuditOutcome::Refused("the enrolment token was used already".into())));
    assert!(!audited(&audit, actions::JOIN, "refused", "second"));
    // Nothing but a machine credential authenticates a machine.
    assert!(pool
        .authenticate("paapeos_machine_nope")
        .await
        .unwrap()
        .is_none());
    assert!(pool.authenticate(&token).await.unwrap().is_none());
}

/// Joins anyone can send, refused before a token is proven, cannot fill
/// the audit log nor write in a machine's name: they are counted and
/// written at most once a minute, as `anonymous`.
#[tokio::test]
async fn refused_joins_are_counted_not_each_written_to_the_audit_log() {
    let lab = lab();
    let pool = &lab.pool;
    let builder = Agent::enrol(pool, "builder").await;
    let before = lab.audit().await.len();
    for round in 0..100 {
        let mut registration = registration("builder");
        if round % 2 == 0 {
            registration.cpu_cores = 0;
        }
        let refused = pool
            .join(JoinRequest {
                token: format!("{ENROLMENT_PREFIX}guessed-{round}"),
                registration,
                credential: None,
            })
            .await;
        assert!(refused.is_err());
    }
    let audit = lab.audit().await;
    let written = &audit[..audit.len() - before];
    assert_eq!(written.len(), 1, "{written:#?}");
    assert_eq!(written[0].actor, "anonymous");
    assert!(written
        .iter()
        .all(|event| !event.actor.starts_with("machine:")));

    // A pass a minute later writes the rest, counted.
    lab.clock.advance(machines::REFUSED_JOINS_EVERY_SECONDS);
    pool.tick().await.unwrap();
    let audit = lab.audit().await;
    assert!(audited(
        &audit,
        actions::JOIN,
        "refused",
        "99 join(s) refused"
    ));
    pool.tick().await.unwrap();
    assert_eq!(lab.audit().await.len(), audit.len());
    // The machine was never touched.
    assert!(pool
        .authenticate(&builder.credential)
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn a_second_enrolment_of_the_same_machine_replaces_the_first() {
    let lab = lab();
    let pool = &lab.pool;
    let mut first = Agent::enrol(pool, "builder").await;
    first.beat(pool, &[]).await;
    let id = lab.submit("compile", RetryPolicy::Never, 1000).await;
    pool.tick().await.unwrap();
    let attempt = first.take(pool).await;

    // Its identity alone takes nothing over: a token made for no machine,
    // without the credential, or with another, is refused, and the machine
    // keeps its credential and its attempt.
    for credential in [None, Some(format!("{CREDENTIAL_PREFIX}not-the-one"))] {
        let refused = Agent::join(pool, registration("builder"), None, credential).await;
        assert_eq!(kind(refused.map(|_| ())), PoolRefusalKind::Enrolment);
    }
    assert!(pool
        .authenticate(&first.credential)
        .await
        .unwrap()
        .is_some());
    assert!(audited(
        &lab.audit().await,
        actions::JOIN,
        "refused",
        "builder"
    ));
    // A token made for another machine serves no other.
    let other = Agent::enrol(pool, "other").await;
    let refused = Agent::join(pool, registration("builder"), Some(other.id), None).await;
    assert_eq!(kind(refused.map(|_| ())), PoolRefusalKind::Enrolment);

    // Readers see a fingerprint of the identity, enough to tell two apart.
    let shown = pool.machine(first.id).await.unwrap().machine.identity;
    assert!(shown.starts_with("sha256:"), "{shown}");
    assert_ne!(shown, first.registration.identity);

    let second = first.rejoin(pool).await;
    assert_eq!(second.id, first.id);
    assert!(second.incarnation > first.incarnation);
    // One machine per physical identity; the old credential is gone.
    assert_eq!(pool.machines().await.unwrap().machines.len(), 2);
    assert!(pool
        .authenticate(&first.credential)
        .await
        .unwrap()
        .is_none());
    assert!(pool
        .authenticate(&second.credential)
        .await
        .unwrap()
        .is_some());
    // What the first one ran is uncertain, not failed, and its late word
    // is refused.
    assert_eq!(lab.state(id).await, TaskState::Uncertain);
    let late = first.report(pool, attempt, success()).await;
    assert_eq!(kind(late), PoolRefusalKind::OldIncarnation);
}

// ------------------------------------------------------------- the machine's power

#[tokio::test]
async fn an_impossible_power_report_is_refused_and_heat_is_remembered() {
    let lab = lab();
    let pool = &lab.pool;
    let mut agent = Agent::enrol(pool, "phone").await;
    for (percent, celsius, accepted, hot) in [
        (101, 30, false, false),
        (50, 900, false, false),
        (50, 46, true, true),
        // Still cooling: not 3 degrees under the limit yet.
        (50, 43, true, true),
        (50, 40, true, false),
    ] {
        let sample = Sample {
            power: Some(Power {
                battery_percent: Some(percent),
                temperature_millicelsius: Some(celsius * 1000),
                ..Power::default()
            }),
            ..agent.sample()
        };
        let request = HeartbeatRequest {
            incarnation: agent.incarnation,
            sample,
            held: Vec::new(),
            packages: None,
            maintenance: None,
        };
        let answer = pool.heartbeat(agent.id, request).await;
        if accepted {
            answer.unwrap();
        } else {
            assert_eq!(kind(answer), PoolRefusalKind::Invalid);
        }
        let machine = pool.machine(agent.id).await.unwrap().machine;
        assert_eq!(machine.resting.hot, hot, "{celsius}");
    }
}

// ------------------------------------------------------------- the agent's clocks

#[tokio::test]
async fn a_stale_sample_is_ignored() {
    let lab = lab();
    let pool = &lab.pool;
    let mut agent = Agent::enrol(pool, "builder").await;
    agent.seq = 10;
    assert!(!agent.beat(pool, &[]).await.sample_ignored);
    agent.seq = 3;
    let beat = agent.beat(pool, &[]).await;
    assert!(beat.sample_ignored);
    let kept = pool
        .machine(agent.id)
        .await
        .unwrap()
        .machine
        .sample
        .unwrap();
    assert_eq!(kept.seq, 11);
}

#[tokio::test]
async fn an_older_incarnation_is_refused() {
    let lab = lab();
    let pool = &lab.pool;
    let mut agent = Agent::enrol(pool, "builder").await;
    agent.beat(pool, &[]).await;
    let id = lab.submit("compile", RetryPolicy::Never, 1000).await;
    pool.tick().await.unwrap();
    let attempt = agent.take(pool).await;

    // The agent restarts: its old start may no longer say anything.
    let old = agent.incarnation;
    agent.session(pool).await;
    assert!(agent.incarnation > old);
    assert_eq!(lab.state(id).await, TaskState::Uncertain);
    let mut ghost = Agent {
        id: agent.id,
        credential: agent.credential.clone(),
        registration: agent.registration.clone(),
        incarnation: old,
        seq: 100,
    };
    assert_eq!(
        kind(ghost.try_beat(pool, &[attempt]).await),
        PoolRefusalKind::OldIncarnation
    );
    assert_eq!(
        kind(agent.report(pool, attempt, success()).await),
        PoolRefusalKind::OldIncarnation
    );
    let work = pool
        .work(
            agent.id,
            WorkRequest {
                incarnation: old,
                wait_seconds: 0,
            },
        )
        .await;
    assert_eq!(kind(work), PoolRefusalKind::OldIncarnation);
    // The new start holding the old attempt is told to fence it.
    let beat = agent.beat(pool, &[attempt]).await;
    assert_eq!(beat.fence, vec![attempt]);
    let audit = lab.audit().await;
    assert!(audited(&audit, actions::FENCE, "refused", ""));
    assert!(audited(&audit, actions::REPORT, "refused", ""));
}

// ------------------------------------------------------------- A1: partition

/// Two machines; a task runs on the first, which then goes silent.
async fn partitioned(retry: RetryPolicy) -> (Lab, Agent, Agent, TaskId, AttemptRef) {
    let lab = lab();
    let mut lost = Agent::enrol(&lab.pool, "lost").await;
    lost.beat(&lab.pool, &[]).await;
    let id = lab.submit("compile", retry, 1000).await;
    lab.pool.tick().await.unwrap();
    let attempt = lost.take(&lab.pool).await;
    let mut kept = Agent::enrol(&lab.pool, "kept").await;
    kept.beat(&lab.pool, &[]).await;
    (lab, lost, kept, id, attempt)
}

/// Moves the clock by `seconds`, with `agent` beating every 10.
async fn pass(lab: &Lab, agent: &mut Agent, seconds: u64) {
    let mut left = seconds;
    while left > 0 {
        let step = left.min(10);
        lab.clock.advance(step);
        agent.beat(&lab.pool, &[]).await;
        left -= step;
    }
}

#[tokio::test]
async fn a1_partition_makes_an_attempt_uncertain_and_an_idempotent_task_runs_again() {
    let (lab, lost, mut kept, id, attempt) = partitioned(RetryPolicy::Idempotent).await;
    let timing = lab.pool.settings().timing;

    // Within its lease, nothing happens.
    pass(&lab, &mut kept, timing.lease_seconds).await;
    lab.pool.tick().await.unwrap();
    assert_eq!(lab.state(id).await, TaskState::Running);

    // The lease ran out: uncertain, never failed, and nothing new starts.
    pass(&lab, &mut kept, 10).await;
    let report = lab.pool.tick().await.unwrap();
    assert_eq!(report.expired, 1);
    assert_eq!(report.placed, 0);
    assert_eq!(lab.state(id).await, TaskState::Uncertain);
    assert!(kept.fetch(&lab.pool).await.is_none());

    // Only after the margin may another attempt start, elsewhere.
    pass(&lab, &mut kept, timing.lease_margin_seconds).await;
    let report = lab.pool.tick().await.unwrap();
    assert_eq!(report.placed, 1);
    let second = kept.take(&lab.pool).await;
    assert_eq!(second.generation, 2);
    assert_eq!(second.machine, kept.id);

    // The silent machine's late result is refused and recorded.
    let late = lost.report(&lab.pool, attempt, success()).await;
    assert_eq!(kind(late), PoolRefusalKind::NotCurrent);
    assert!(audited(
        &lab.audit().await,
        actions::REPORT,
        "refused",
        &attempt.to_string()
    ));
    assert_eq!(
        kept.report(&lab.pool, second, success()).await.unwrap(),
        TaskState::Succeeded
    );
    let attempts = lab.pool.task(id).await.unwrap().attempts;
    assert_eq!(attempts[0].state, AttemptState::Expired);
    assert_eq!(attempts[1].state, AttemptState::Succeeded);
    // The silent machine is offline once the limit passes.
    pass(&lab, &mut kept, timing.offline_after_seconds).await;
    let view = lab.pool.machine(lost.id).await.unwrap();
    assert_eq!(view.connectivity, Connectivity::Offline);
}

#[tokio::test]
async fn a1_partition_stops_a_never_task_for_an_operator() {
    let (lab, _lost, mut kept, id, _) = partitioned(RetryPolicy::Never).await;
    let timing = lab.pool.settings().timing;
    pass(
        &lab,
        &mut kept,
        timing.lease_seconds + timing.lease_margin_seconds + 20,
    )
    .await;
    lab.pool.tick().await.unwrap();
    lab.pool.tick().await.unwrap();
    assert_eq!(lab.state(id).await, TaskState::AttemptUncertain);
    assert!(kept.fetch(&lab.pool).await.is_none());
    assert_eq!(lab.pool.tick().await.unwrap().placed, 0);

    // An operator decides it may run twice.
    let retried = lab.pool.retry(&operator(), id).await.unwrap();
    assert_eq!(retried.task.state, TaskState::Queued);
    assert_eq!(lab.pool.tick().await.unwrap().placed, 1);
    let second = kept.take(&lab.pool).await;
    assert_eq!(second.generation, 2);
    assert!(audited(&lab.audit().await, actions::RETRY, "succeeded", ""));
    // A retry of a task that is not waiting for one is refused.
    assert_eq!(
        kind(lab.pool.retry(&operator(), id).await),
        PoolRefusalKind::State
    );
}

#[tokio::test]
async fn a_late_report_within_the_margin_is_heard() {
    let (lab, mut lost, mut kept, id, attempt) = partitioned(RetryPolicy::Idempotent).await;
    let timing = lab.pool.settings().timing;
    pass(&lab, &mut kept, timing.lease_seconds + 10).await;
    lab.pool.tick().await.unwrap();
    assert_eq!(lab.state(id).await, TaskState::Uncertain);
    // The agent comes back before the margin ran out, with its result:
    // its lease is not renewed and it is told to kill what still runs, but
    // its report is the current attempt's.
    let beat = lost.beat(&lab.pool, &[attempt]).await;
    assert!(beat.renewed.is_empty());
    assert_eq!(beat.fence, vec![attempt]);
    assert_eq!(
        lost.report(&lab.pool, attempt, success()).await.unwrap(),
        TaskState::Succeeded
    );
}

// ------------------------------------------------------------- A2: double booking

/// A store that holds the first `commit`s at a barrier until both
/// schedulers reached it: both decided on the same view. When `sequenced`,
/// the commits after those two also wait until the first one is written,
/// so that the two reservations land one after the other, before anything
/// else either pass writes.
struct Gated {
    inner: Arc<MemoryStore>,
    armed: AtomicUsize,
    barrier: Barrier,
    sequenced: Option<tokio::sync::watch::Sender<bool>>,
    /// When set, a removal tells `removing` it got to the store and waits
    /// for `removal` before it deletes the machine.
    hold_removal: std::sync::atomic::AtomicBool,
    removing: tokio::sync::Notify,
    removal: tokio::sync::Notify,
    /// What happens once, right after the next time the tasks are read.
    after_tasks: std::sync::Mutex<Option<Meanwhile>>,
}

/// Something that happens while a use case is at work.
type Meanwhile = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;

impl Gated {
    fn new(inner: Arc<MemoryStore>, sequenced: bool) -> Gated {
        Gated {
            inner,
            armed: AtomicUsize::new(usize::MAX / 2),
            barrier: Barrier::new(2),
            sequenced: sequenced.then(|| tokio::sync::watch::channel(false).0),
            hold_removal: std::sync::atomic::AtomicBool::new(false),
            removing: tokio::sync::Notify::new(),
            removal: tokio::sync::Notify::new(),
            after_tasks: std::sync::Mutex::default(),
        }
    }

    /// Waits as the commit numbered on arrival must; returns its number.
    async fn gate(&self) -> usize {
        let index = self.armed.fetch_add(1, Ordering::SeqCst);
        if index < 2 {
            self.barrier.wait().await;
        } else if let (Some(first), true) = (&self.sequenced, index < usize::MAX / 4) {
            let mut done = first.subscribe();
            let _ = done.wait_for(|done| *done).await;
        }
        index
    }
}

#[async_trait]
impl MachineRegistry for Gated {
    async fn machines(&self) -> ProviderResult<Vec<Machine>> {
        self.inner.machines().await
    }
    async fn machine(&self, id: MachineId) -> ProviderResult<Option<Machine>> {
        self.inner.machine(id).await
    }
    async fn authenticate(
        &self,
        credential: &paapeos_core::pool::SecretHash,
    ) -> ProviderResult<Option<MachineId>> {
        self.inner.authenticate(credential).await
    }
    async fn create_enrolment(&self, enrolment: paapeos_core::pool::Enrolment) -> StoreResult<()> {
        self.inner.create_enrolment(enrolment).await
    }
    async fn join(&self, join: paapeos_core::pool::Join) -> StoreResult<Joined> {
        self.inner.join(join).await
    }
    async fn update_machine(&self, machine: Machine, expected: u64) -> StoreResult<()> {
        self.inner.update_machine(machine, expected).await
    }
    async fn remove_machine(&self, id: MachineId) -> StoreResult<Option<Machine>> {
        if self.hold_removal.load(Ordering::SeqCst) {
            self.removing.notify_one();
            self.removal.notified().await;
        }
        self.inner.remove_machine(id).await
    }
    async fn prune_enrolments(&self, before: u64) -> ProviderResult<usize> {
        self.inner.prune_enrolments(before).await
    }
}

#[async_trait]
impl TaskStore for Gated {
    async fn submit(&self, submission: Submission) -> StoreResult<Submitted> {
        self.inner.submit(submission).await
    }
    async fn task(&self, id: TaskId) -> ProviderResult<Option<Task>> {
        self.inner.task(id).await
    }
    async fn tasks(&self, query: TaskQuery) -> ProviderResult<Vec<Task>> {
        let tasks = self.inner.tasks(query).await;
        let meanwhile = self.after_tasks.lock().unwrap().take();
        if let Some(meanwhile) = meanwhile {
            meanwhile.await;
        }
        tasks
    }
    async fn attempts(&self, task: TaskId) -> ProviderResult<Vec<Attempt>> {
        self.inner.attempts(task).await
    }
    async fn active_attempts(&self) -> ProviderResult<Vec<Attempt>> {
        self.inner.active_attempts().await
    }
    async fn commit(&self, changes: Changes) -> StoreResult<()> {
        let index = self.gate().await;
        let result = self.inner.commit(changes).await;
        if let (0, Some(first)) = (index, &self.sequenced) {
            first.send_replace(true);
        }
        result
    }
    async fn append_log(
        &self,
        attempt: AttemptKey,
        chunk: paapeos_core::pool::LogChunk,
        limit_bytes: u64,
    ) -> StoreResult<bool> {
        self.inner.append_log(attempt, chunk, limit_bytes).await
    }
    async fn logs(
        &self,
        task: TaskId,
        after: Option<paapeos_core::pool::LogCursor>,
        limit: usize,
    ) -> ProviderResult<Vec<(AttemptKey, paapeos_core::pool::LogChunk)>> {
        self.inner.logs(task, after, limit).await
    }
}

#[tokio::test]
async fn a2_two_schedulers_on_one_view_never_book_the_same_capacity() {
    let inner = Arc::new(MemoryStore::default());
    let gated = Arc::new(Gated::new(inner.clone(), false));
    let clock = Arc::new(ManualClock::new(T0));
    let first = Pool::new(gated.clone(), inner.clone(), clock.clone(), settings());
    let second = Pool::new(gated.clone(), inner.clone(), clock.clone(), settings());
    let mut agent = Agent::enrol(&first, "builder").await;
    agent.beat(&first, &[]).await;
    // Each fills most of the machine: only one fits.
    for name in ["one", "two"] {
        first
            .submit(&operator(), request(name, RetryPolicy::Never, 3000))
            .await
            .unwrap();
    }

    gated.armed.store(0, Ordering::SeqCst);
    let (a, b) = tokio::join!(first.tick(), second.tick());
    let placed = a.unwrap().placed + b.unwrap().placed;
    assert_eq!(placed, 1);
    let holding: Vec<Attempt> = inner
        .active_attempts()
        .await
        .unwrap()
        .into_iter()
        .filter(Attempt::holds_capacity)
        .collect();
    assert_eq!(holding.len(), 1);
    let reservations = inner
        .recent(1000)
        .await
        .unwrap()
        .iter()
        .filter(|event| event.action == actions::RESERVE)
        .count();
    assert_eq!(reservations, 1);
    // The other task waits, and says why.
    let waiting = first.tasks(true, None, 10).await.unwrap();
    let queued: Vec<_> = waiting
        .tasks
        .iter()
        .filter(|task| task.state == TaskState::Queued)
        .collect();
    assert_eq!(queued.len(), 1);
    assert!(queued[0]
        .waiting
        .as_deref()
        .is_some_and(|why| why.contains("waiting for capacity")));
}

/// A2 for a shared storage group: two passes that decide on different
/// views (a task submitted between them) reserve on two members of one
/// group, whose scratch disk is one. Only one may win, though each
/// reserves on another machine.
#[tokio::test]
async fn a2_two_passes_never_overbook_a_shared_storage_group() {
    let inner = Arc::new(MemoryStore::default());
    let gated = Arc::new(Gated::new(inner.clone(), true));
    let clock = Arc::new(ManualClock::new(T0));
    let first = Arc::new(Pool::new(
        gated.clone(),
        inner.clone(),
        clock.clone(),
        settings(),
    ));
    let second = Pool::new(gated.clone(), inner.clone(), clock.clone(), settings());
    // Two machines on one storage of 100 GiB, told apart by architecture.
    for (name, arch) in [("left", Arch::Arm64), ("right", Arch::Amd64)] {
        let mut registration = registration(name);
        registration.arch = arch;
        registration.storage_group = Some("shared".into());
        let mut agent = Agent::enrol_as(&first, registration).await;
        agent.beat(&first, &[]).await;
    }
    let task = |name: &str, arch: Arch, priority: Priority| {
        let mut request = request(name, RetryPolicy::Never, 1000);
        request.requirements.disk_bytes = 60 << 30;
        request.requirements.arch = Some(arch);
        request.priority = priority;
        request
    };
    first
        .submit(&operator(), task("on-left", Arch::Arm64, Priority::Normal))
        .await
        .unwrap();

    // The first pass decides on a view with one task, and waits at the
    // store; a second task, more urgent, comes before the second pass.
    gated.armed.store(0, Ordering::SeqCst);
    let pass = tokio::spawn({
        let first = first.clone();
        async move { first.tick().await }
    });
    while gated.armed.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    second
        .submit(
            &operator(),
            task("on-right", Arch::Amd64, Priority::Interactive),
        )
        .await
        .unwrap();
    let b = second.tick().await.unwrap();
    let a = pass.await.unwrap().unwrap();
    assert_eq!(a.placed + b.placed, 1, "{a:?} {b:?}");
    let committed: u64 = inner
        .active_attempts()
        .await
        .unwrap()
        .iter()
        .filter(|attempt| attempt.holds_capacity())
        .map(|attempt| attempt.commitment.disk_bytes)
        .sum();
    assert_eq!(committed, 60 << 30, "the shared 100 GiB overbooked");
}

/// A pass between the settling of a removed machine and its deletion
/// does not place on it what the settling gave back.
#[tokio::test]
async fn a_machine_being_removed_takes_no_new_attempt() {
    let inner = Arc::new(MemoryStore::default());
    let gated = Arc::new(Gated::new(inner.clone(), false));
    let clock = Arc::new(ManualClock::new(T0));
    let pool = Arc::new(Pool::new(
        gated.clone(),
        inner.clone(),
        clock.clone(),
        settings(),
    ));
    let mut agent = Agent::enrol(&pool, "leaving").await;
    agent.beat(&pool, &[]).await;
    let task = pool
        .submit(&operator(), request("build", RetryPolicy::Never, 1000))
        .await
        .unwrap()
        .task
        .id;
    assert_eq!(pool.tick().await.unwrap().placed, 1);

    gated.hold_removal.store(true, Ordering::SeqCst);
    let removal = tokio::spawn({
        let pool = pool.clone();
        let id = agent.id;
        async move { pool.remove_machine(&operator(), id).await }
    });
    gated.removing.notified().await;
    // The reservation went back to the queue; the machine is still there.
    let pass = pool.tick().await.unwrap();
    assert_eq!(pass.placed, 0, "{pass:?}");
    gated.removal.notify_one();
    let removed = removal.await.unwrap().unwrap();
    assert_eq!(removed.attempts.len(), 1);

    let attempts = inner.active_attempts().await.unwrap();
    assert!(
        attempts.iter().all(|attempt| attempt.machine != agent.id),
        "{attempts:?}"
    );
    let detail = pool.task(task).await.unwrap();
    assert_eq!(detail.task.state, TaskState::Queued);
}

// ------------------------------------------------------------- A3: restarts

/// A redb file in a directory of its own, removed at the end.
struct Disk(PathBuf);

impl Disk {
    fn new(name: &str) -> Disk {
        let dir = std::env::temp_dir().join(format!(
            "paapeos-app-pool-{}-{name}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Disk(dir)
    }

    /// The server starting over the file at the clock's now.
    fn server(&self, clock: &Arc<ManualClock>) -> (Arc<RedbStore>, Pool) {
        let store = Arc::new(RedbStore::open(&self.0.join("state.redb")).unwrap());
        let pool = Pool::new(store.clone(), store.clone(), clock.clone(), settings());
        (store, pool)
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Where the server stops in [`a3_restart_at_each_crash_point_runs_the_attempt_once`].
#[derive(Debug, Clone, Copy)]
enum Crash {
    AfterReserve,
    AfterDispatch,
    BeforeResultStored,
}

#[tokio::test]
async fn a3_restart_at_each_crash_point_runs_the_attempt_once() {
    for crash in [
        Crash::AfterReserve,
        Crash::AfterDispatch,
        Crash::BeforeResultStored,
    ] {
        let disk = Disk::new(&format!("{crash:?}"));
        let clock = Arc::new(ManualClock::new(T0));
        let (store, pool) = disk.server(&clock);
        let mut agent = Agent::enrol(&pool, "builder").await;
        agent.beat(&pool, &[]).await;
        let id = pool
            .submit(&operator(), request("compile", RetryPolicy::Never, 1000))
            .await
            .unwrap()
            .task
            .id;
        assert_eq!(pool.tick().await.unwrap().placed, 1);
        let mut held = None;
        match crash {
            Crash::AfterReserve => {}
            Crash::AfterDispatch => held = Some(agent.fetch(&pool).await.unwrap().attempt),
            Crash::BeforeResultStored => held = Some(agent.take(&pool).await),
        }

        // The server stops, and is down longer than any deadline.
        drop(pool);
        drop(store);
        clock.advance(600);
        let (store, pool) = disk.server(&clock);
        assert!(pool.recover().await.unwrap() >= 1, "{crash:?}");
        assert!(audited(
            &store.recent(1000).await.unwrap(),
            actions::RECOVER,
            "succeeded",
            ""
        ));
        let report = pool.tick().await.unwrap();
        assert_eq!(report.expired, 0, "{crash:?}");
        assert_eq!(report.placed, 0, "{crash:?}");

        // Until the machine reported again, nothing new goes to it.
        let beat = agent.beat(&pool, held.as_slice()).await;
        assert!(beat.fence.is_empty(), "{crash:?}");
        let attempt = match crash {
            Crash::AfterReserve => agent.take(&pool).await,
            Crash::AfterDispatch => {
                let attempt = held.unwrap();
                assert!(agent.start(&pool, attempt).await.unwrap(), "{crash:?}");
                attempt
            }
            Crash::BeforeResultStored => held.unwrap(),
        };
        // The result is sent (again), and once more as if its answer was
        // lost: it lands once.
        let state = agent.report(&pool, attempt, success()).await.unwrap();
        assert_eq!(state, TaskState::Succeeded, "{crash:?}");
        let again = agent.report(&pool, attempt, success()).await.unwrap();
        assert_eq!(again, TaskState::Succeeded, "{crash:?}");
        let detail = pool.task(id).await.unwrap();
        assert_eq!(detail.attempts.len(), 1, "{crash:?}");
        assert_eq!(detail.attempts[0].generation, 1, "{crash:?}");
    }
}

#[tokio::test]
async fn without_recovery_the_downtime_would_count_against_the_lease() {
    // The control of the test above: the same restart without `recover`
    // makes the running attempt uncertain at the first pass.
    let disk = Disk::new("control");
    let clock = Arc::new(ManualClock::new(T0));
    let (store, pool) = disk.server(&clock);
    let mut agent = Agent::enrol(&pool, "builder").await;
    agent.beat(&pool, &[]).await;
    let id = pool
        .submit(&operator(), request("compile", RetryPolicy::Never, 1000))
        .await
        .unwrap()
        .task
        .id;
    pool.tick().await.unwrap();
    agent.take(&pool).await;
    drop(pool);
    drop(store);
    clock.advance(600);
    let (_store, pool) = disk.server(&clock);
    pool.tick().await.unwrap();
    assert_eq!(
        pool.task(id).await.unwrap().task.state,
        TaskState::Uncertain
    );
}

// ------------------------------------------------------------- A4: tampered input

#[tokio::test]
async fn a4_an_input_that_does_not_match_fails_the_task_without_retry() {
    let lab = lab();
    let pool = &lab.pool;
    let mut agent = Agent::enrol(pool, "builder").await;
    agent.beat(pool, &[]).await;
    let id = lab.submit("compile", RetryPolicy::Idempotent, 1000).await;
    pool.tick().await.unwrap();
    // The agent checks its inputs before asking to start: the digest does
    // not match, it refuses and runs nothing.
    let work = agent.fetch(pool).await.unwrap();
    let refused = Outcome::Refused {
        kind: RefusalKind::InputMismatch,
        reason: "input 0 does not match its digest".into(),
    };
    let state = agent.report(pool, work.attempt, refused).await.unwrap();
    assert_eq!(state, TaskState::Failed);
    assert_eq!(pool.tick().await.unwrap().placed, 0);
    let detail = pool.task(id).await.unwrap();
    assert_eq!(detail.attempts.len(), 1);
    assert_eq!(detail.attempts[0].state, AttemptState::Refused);
}

/// Fetching a task's inputs (a large git clone) may take longer than the
/// time a fetched attempt has to start: the heartbeats that hold it keep
/// it.
#[tokio::test]
async fn an_attempt_held_while_its_inputs_are_fetched_still_starts() {
    let lab = lab();
    let pool = &lab.pool;
    let mut agent = Agent::enrol(pool, "builder").await;
    agent.beat(pool, &[]).await;
    let id = lab.submit("compile", RetryPolicy::Never, 1000).await;
    pool.tick().await.unwrap();
    let work = agent.fetch(pool).await.unwrap();
    let timing = pool.settings().timing;
    // Ten minutes of preparation, past the time to start many times over.
    for _ in 0..60 {
        lab.clock.advance(10);
        let beat = agent.beat(pool, &[work.attempt]).await;
        assert_eq!(beat.renewed, vec![work.attempt]);
        assert!(beat.fence.is_empty());
        pool.tick().await.unwrap();
    }
    assert!(600 > timing.dispatch_timeout_seconds);
    assert_eq!(lab.state(id).await, TaskState::Dispatched);
    assert!(agent.start(pool, work.attempt).await.unwrap());
    assert_eq!(lab.state(id).await, TaskState::Running);
}

/// An agent that restarts between fetching and starting an attempt, or a
/// fetch whose answer was lost, do not use up a task that never ran.
#[tokio::test]
async fn attempts_that_never_started_do_not_use_up_the_task() {
    let lab = lab();
    let pool = &lab.pool;
    let mut agent = Agent::enrol(pool, "builder").await;
    agent.beat(pool, &[]).await;
    let mut request = request("compile", RetryPolicy::Never, 1000);
    request.max_attempts = 1;
    let id = pool.submit(&operator(), request).await.unwrap().task.id;
    for _ in 0..3 {
        pool.tick().await.unwrap();
        assert!(agent.fetch(pool).await.is_some());
        // The agent starts again before starting it.
        agent.session(pool).await;
        agent.beat(pool, &[]).await;
        assert_eq!(lab.state(id).await, TaskState::Queued);
    }
    // The answer to a fetch is lost: given up after the time to start.
    pool.tick().await.unwrap();
    assert!(agent.fetch(pool).await.is_some());
    let timing = pool.settings().timing;
    pass(&lab, &mut agent, timing.dispatch_timeout_seconds + 10).await;
    // Given up, and placed again by the same pass: it still gets its one
    // run.
    pool.tick().await.unwrap();
    let detail = pool.task(id).await.unwrap();
    let states: Vec<AttemptState> = detail.attempts.iter().map(|a| a.state).collect();
    assert_eq!(states.len(), 5);
    assert_eq!(
        states
            .iter()
            .filter(|s| **s == AttemptState::Abandoned)
            .count(),
        4,
        "{states:?}"
    );
    assert_eq!((detail.task.runs, detail.task.max_attempts), (0, 1));
    let attempt = agent.take(pool).await;
    assert_eq!(attempt.generation, 5);
    assert_eq!(
        agent.report(pool, attempt, success()).await.unwrap(),
        TaskState::Succeeded
    );
}

/// A refusal for want of something (git, a bundle, a secret, a runner)
/// uses none of the task's attempts and sends it to another machine, even
/// one the scheduler likes less; when every machine refused it, it waits
/// in the queue saying why (C4), and the first machine whose agent starts
/// again (git installed) may take it.
#[tokio::test]
async fn a_refusal_for_another_reason_sends_the_task_elsewhere_or_lets_it_wait() {
    let lab = lab();
    let pool = &lab.pool;
    let mut registration = registration("big");
    registration.cpu_cores = 16;
    registration.memory_bytes = 32 << 30;
    let mut big = Agent::enrol_as(pool, registration).await;
    big.beat(pool, &[]).await;
    let mut request = request("compile", RetryPolicy::Never, 1000);
    request.max_attempts = 1;
    let id = pool.submit(&operator(), request).await.unwrap().task.id;
    pool.tick().await.unwrap();
    let refused = Outcome::Refused {
        kind: RefusalKind::InputUnavailable,
        reason: "git is not installed on this machine".into(),
    };
    let work = big.fetch(pool).await.unwrap();
    assert_eq!(
        big.report(pool, work.attempt, refused.clone())
            .await
            .unwrap(),
        TaskState::Queued
    );
    // Only the machine that refused: the task waits, and says why.
    assert_eq!(pool.tick().await.unwrap().placed, 0);
    let waiting = pool.task(id).await.unwrap().task;
    assert_eq!(waiting.state, TaskState::Queued);
    assert!(
        waiting.waiting.as_deref().unwrap().contains("refused"),
        "{:?}",
        waiting.waiting
    );

    // A smaller machine joins: it gets the task.
    let mut small = Agent::enrol(pool, "small").await;
    small.beat(pool, &[]).await;
    big.beat(pool, &[]).await;
    assert_eq!(pool.tick().await.unwrap().placed, 1);
    let work = small.fetch(pool).await.unwrap();
    assert_eq!(work.attempt.generation, 2);
    assert_eq!(
        small.report(pool, work.attempt, refused).await.unwrap(),
        TaskState::Queued
    );
    assert_eq!(pool.tick().await.unwrap().placed, 0);

    // The big machine's agent starts again: it may take it at once.
    big.session(pool).await;
    big.beat(pool, &[]).await;
    assert_eq!(pool.tick().await.unwrap().placed, 1);
    let attempt = big.take(pool).await;
    assert_eq!(attempt.generation, 3);
    assert_eq!(
        big.report(pool, attempt, success()).await.unwrap(),
        TaskState::Succeeded
    );
}

// ------------------------------------------------------------- edge cases

#[tokio::test]
async fn a_draining_machine_finishes_what_it_runs_and_takes_nothing_new() {
    let lab = lab();
    let pool = &lab.pool;
    let mut agent = Agent::enrol(pool, "builder").await;
    agent.beat(pool, &[]).await;
    let first = lab.submit("first", RetryPolicy::Never, 1000).await;
    pool.tick().await.unwrap();
    let attempt = agent.take(pool).await;

    let view = pool
        .drain(&operator(), agent.id, DrainRequest { drain: true })
        .await
        .unwrap();
    assert!(view.machine.drain);
    assert_eq!(view.connectivity, Connectivity::Online);
    let second = lab.submit("second", RetryPolicy::Never, 1000).await;
    lab.clock.advance(10);
    let beat = agent.beat(pool, &[attempt]).await;
    assert_eq!(beat.renewed, vec![attempt]);
    assert_eq!(pool.tick().await.unwrap().placed, 0);
    let waiting = pool.task(second).await.unwrap();
    assert!(waiting
        .task
        .waiting
        .as_deref()
        .is_some_and(|why| why.contains("draining")));
    assert!(!waiting.why.is_empty());
    assert_eq!(
        agent.report(pool, attempt, success()).await.unwrap(),
        TaskState::Succeeded
    );
    assert_eq!(lab.state(first).await, TaskState::Succeeded);

    pool.drain(&operator(), agent.id, DrainRequest { drain: false })
        .await
        .unwrap();
    assert_eq!(pool.tick().await.unwrap().placed, 1);
    assert!(audited(&lab.audit().await, actions::DRAIN, "succeeded", ""));
}

#[tokio::test]
async fn cancelling_before_the_machine_starts_runs_nothing() {
    let lab = lab();
    let pool = &lab.pool;
    let mut agent = Agent::enrol(pool, "builder").await;
    agent.beat(pool, &[]).await;

    // Reserved, not fetched: cancelled at once.
    let reserved = lab.submit("reserved", RetryPolicy::Never, 1000).await;
    pool.tick().await.unwrap();
    let cancelled = pool.cancel(&operator(), reserved).await.unwrap();
    assert_eq!(cancelled.task.state, TaskState::Cancelled);
    assert!(agent.fetch(pool).await.is_none());

    // Fetched, not started: the start is refused and the task cancelled.
    let fetched = lab.submit("fetched", RetryPolicy::Never, 1000).await;
    pool.tick().await.unwrap();
    let work = agent.fetch(pool).await.unwrap();
    let cancelling = pool.cancel(&operator(), fetched).await.unwrap();
    assert_eq!(cancelling.task.state, TaskState::Cancelling);
    assert!(!agent.start(pool, work.attempt).await.unwrap());
    assert_eq!(lab.state(fetched).await, TaskState::Cancelled);

    // Queued: cancelled at once; a final task cannot be cancelled again.
    let queued = lab.submit("queued", RetryPolicy::Never, 1000).await;
    pool.cancel(&operator(), queued).await.unwrap();
    assert_eq!(lab.state(queued).await, TaskState::Cancelled);
    assert_eq!(
        kind(pool.cancel(&operator(), queued).await),
        PoolRefusalKind::State
    );
    assert_eq!(
        kind(pool.cancel(&operator(), TaskId(999)).await),
        PoolRefusalKind::NotFound
    );
    assert!(audited(
        &lab.audit().await,
        actions::CANCEL,
        "succeeded",
        "queued"
    ));
}

#[tokio::test]
async fn cancelling_a_running_task_waits_for_its_machine() {
    let lab = lab();
    let pool = &lab.pool;
    let mut agent = Agent::enrol(pool, "builder").await;
    agent.beat(pool, &[]).await;
    let id = lab.submit("compile", RetryPolicy::Never, 1000).await;
    pool.tick().await.unwrap();
    let attempt = agent.take(pool).await;
    let cancelling = pool.cancel(&operator(), id).await.unwrap();
    assert_eq!(cancelling.task.state, TaskState::Cancelling);
    let beat = agent.beat(pool, &[attempt]).await;
    assert_eq!(beat.cancel, vec![attempt]);
    assert_eq!(
        agent
            .report(pool, attempt, Outcome::Cancelled)
            .await
            .unwrap(),
        TaskState::Cancelled
    );
}

#[tokio::test]
async fn cancelling_while_uncertain_ends_cancel_uncertain() {
    // Cancelled while the attempt is uncertain: once its margin passes.
    let (lab, _lost, mut kept, id, _) = partitioned(RetryPolicy::Idempotent).await;
    let timing = lab.pool.settings().timing;
    pass(&lab, &mut kept, timing.lease_seconds + 10).await;
    lab.pool.tick().await.unwrap();
    assert_eq!(lab.state(id).await, TaskState::Uncertain);
    let cancelling = lab.pool.cancel(&operator(), id).await.unwrap();
    assert_eq!(cancelling.task.state, TaskState::Cancelling);
    pass(&lab, &mut kept, timing.lease_margin_seconds + 10).await;
    let report = lab.pool.tick().await.unwrap();
    assert_eq!(report.placed, 0);
    assert_eq!(lab.state(id).await, TaskState::CancelUncertain);

    // Cancelled while it waits for an operator: at once.
    let (lab, _lost, mut kept, id, _) = partitioned(RetryPolicy::Never).await;
    pass(
        &lab,
        &mut kept,
        timing.lease_seconds + timing.lease_margin_seconds + 20,
    )
    .await;
    lab.pool.tick().await.unwrap();
    lab.pool.tick().await.unwrap();
    assert_eq!(lab.state(id).await, TaskState::AttemptUncertain);
    let cancelled = lab.pool.cancel(&operator(), id).await.unwrap();
    assert_eq!(cancelled.task.state, TaskState::CancelUncertain);
}

#[tokio::test]
async fn required_isolation_without_a_capable_machine_waits_with_why() {
    let lab = lab();
    let pool = &lab.pool;
    let mut agent = Agent::enrol(pool, "builder").await;
    agent.beat(pool, &[]).await;
    let mut sealed = request("sealed", RetryPolicy::Never, 1000);
    sealed.profile = "sealed".into();
    let id = pool.submit(&operator(), sealed).await.unwrap().task.id;
    assert_eq!(pool.tick().await.unwrap().waiting, 1);
    let detail = pool.task(id).await.unwrap();
    assert_eq!(detail.task.state, TaskState::Queued);
    assert!(detail
        .task
        .waiting
        .as_deref()
        .is_some_and(|why| why.contains("isolation")));
    assert_eq!(detail.why.len(), 1);
    assert_eq!(detail.why[0].machine, agent.id);
    assert!(!detail.why[0].reasons.is_empty());
    assert!(agent.fetch(pool).await.is_none());
}

#[tokio::test]
async fn an_idempotency_key_returns_the_first_task() {
    let lab = lab();
    let pool = &lab.pool;
    let mut keyed = request("compile", RetryPolicy::Never, 1000);
    keyed.idempotency_key = Some("build-42".into());
    let first = pool.submit(&operator(), keyed.clone()).await.unwrap();
    let again = pool.submit(&operator(), keyed.clone()).await.unwrap();
    assert!(!first.replayed);
    assert!(again.replayed);
    assert_eq!(first.task.id, again.task.id);
    let mut other = keyed;
    other.name = "something-else".into();
    assert_eq!(
        kind(pool.submit(&operator(), other).await),
        PoolRefusalKind::Conflict
    );
    assert_eq!(pool.tasks(false, None, 10).await.unwrap().tasks.len(), 1);
    assert!(audited(&lab.audit().await, actions::SUBMIT, "failed", ""));
}

#[tokio::test]
async fn removing_a_machine_settles_what_it_ran_and_revokes_it() {
    let lab = lab();
    let pool = &lab.pool;
    let mut agent = Agent::enrol(pool, "builder").await;
    agent.beat(pool, &[]).await;
    let id = lab.submit("compile", RetryPolicy::Never, 1000).await;
    pool.tick().await.unwrap();
    agent.take(pool).await;
    let removed = pool.remove_machine(&operator(), agent.id).await.unwrap();
    assert_eq!(removed.machine, agent.id);
    assert_eq!(removed.attempts.len(), 1);
    assert_eq!(lab.state(id).await, TaskState::Uncertain);
    assert!(pool
        .authenticate(&agent.credential)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        kind(pool.machine(agent.id).await),
        PoolRefusalKind::NotFound
    );
    assert_eq!(
        kind(agent.try_beat(pool, &[]).await),
        PoolRefusalKind::NotFound
    );
    assert!(audited(
        &lab.audit().await,
        actions::REMOVE,
        "succeeded",
        ""
    ));
}

#[tokio::test]
async fn operator_labels_steer_tasks_and_self_labels_do_not() {
    let lab = lab();
    let pool = &lab.pool;
    let mut plain = Agent::enrol(pool, "plain").await;
    let mut boasting = registration("boasting");
    boasting.labels.insert("self.zone".into(), "fast".into());
    let mut boasting = Agent::enrol_as(pool, boasting).await;
    plain.beat(pool, &[]).await;
    boasting.beat(pool, &[]).await;

    let mut labels = BTreeMap::new();
    labels.insert("zone".into(), "fast".into());
    let view = pool
        .set_labels(&operator(), plain.id, LabelsRequest { labels })
        .await
        .unwrap();
    assert_eq!(
        view.machine.labels.get("zone").map(String::as_str),
        Some("fast")
    );
    let mut fast = request("fast", RetryPolicy::Never, 1000);
    fast.requirements
        .labels
        .insert("zone".into(), "fast".into());
    pool.submit(&operator(), fast).await.unwrap();
    assert_eq!(pool.tick().await.unwrap().placed, 1);
    assert!(boasting.fetch(pool).await.is_none());
    assert!(plain.fetch(pool).await.is_some());
    // An operator may not set what machines announce.
    let mut forged = BTreeMap::new();
    forged.insert("self.zone".into(), "fast".into());
    assert_eq!(
        kind(
            pool.set_labels(&operator(), plain.id, LabelsRequest { labels: forged })
                .await
        ),
        PoolRefusalKind::Invalid
    );
}

#[tokio::test]
async fn a_machine_that_stops_reporting_goes_offline() {
    let lab = lab();
    let pool = &lab.pool;
    let mut agent = Agent::enrol(pool, "builder").await;
    agent.beat(pool, &[]).await;
    let timing = pool.settings().timing;
    lab.clock.advance(timing.stale_after_seconds + 1);
    assert_eq!(
        pool.machine(agent.id).await.unwrap().connectivity,
        Connectivity::Stale
    );
    lab.clock.advance(timing.offline_after_seconds);
    assert_eq!(
        pool.machine(agent.id).await.unwrap().connectivity,
        Connectivity::Offline
    );
    lab.submit("compile", RetryPolicy::Never, 1000).await;
    assert_eq!(pool.tick().await.unwrap().placed, 0);
    // Back: it takes work again.
    agent.beat(pool, &[]).await;
    assert_eq!(pool.tick().await.unwrap().placed, 1);
}

#[tokio::test]
async fn waiting_for_work_wakes_when_the_scheduler_places_some() {
    let lab = lab();
    let pool = Arc::new(lab.pool);
    let mut agent = Agent::enrol(&pool, "builder").await;
    agent.beat(&pool, &[]).await;
    let waiter = {
        let pool = pool.clone();
        let (id, incarnation) = (agent.id, agent.incarnation);
        tokio::spawn(async move {
            pool.work(
                id,
                WorkRequest {
                    incarnation,
                    wait_seconds: 20,
                },
            )
            .await
        })
    };
    tokio::task::yield_now().await;
    pool.submit(&operator(), request("compile", RetryPolicy::Never, 1000))
        .await
        .unwrap();
    pool.tick().await.unwrap();
    let work = tokio::time::timeout(Duration::from_secs(10), waiter)
        .await
        .expect("woken before its time limit")
        .unwrap()
        .unwrap();
    assert!(work.work.is_some());
}

#[tokio::test]
async fn lists_are_paged() {
    let lab = lab();
    for index in 0..5 {
        lab.submit(&format!("t{index}"), RetryPolicy::Never, 1000)
            .await;
    }
    let first = lab.pool.tasks(false, None, 2).await.unwrap();
    assert_eq!(first.tasks.len(), 2);
    let next = first.next.unwrap();
    let second = lab.pool.tasks(false, Some(next), 2).await.unwrap();
    assert_eq!(second.tasks.len(), 2);
    assert!(second.tasks[0].id < next);
    let last = lab.pool.tasks(false, second.next, 2).await.unwrap();
    assert_eq!(last.tasks.len(), 1);
    assert!(last.next.is_none());
}

#[test]
fn the_service_carries_the_pool_only_when_given_one() {
    let service = crate::Service::new(
        crate::Providers::default(),
        Vec::new(),
        Duration::from_secs(1),
    );
    assert!(service.pool().is_none());
    let lab = lab();
    let service = service.with_pool(Arc::new(lab.pool));
    assert!(service.pool().is_some_and(|pool| pool.settings().enabled));
}

#[tokio::test]
async fn a_task_that_finishes_is_published_once() {
    use crate::events::{publishing_pool, Bus};
    use paapeos_core::events::EventKind;
    use paapeos_core::ports::EventLog;
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(T0));
    let bus = Arc::new(
        Bus::new(store.clone(), clock.clone(), 1000, 4)
            .await
            .unwrap(),
    );
    let (pool_store, pool_audit) = publishing_pool(store.clone(), store.clone(), bus);
    let pool = Pool::new(pool_store, pool_audit, clock, settings());
    let submitted = pool
        .submit(&operator(), request("one", RetryPolicy::Never, 1000))
        .await
        .unwrap();
    pool.cancel(&operator(), submitted.task.id).await.unwrap();
    let page = store.read(0, 100).await.unwrap();
    // Published after the audit record of the cancel, never before it.
    let audit = store.recent(100).await.unwrap();
    assert!(audit
        .iter()
        .any(|e| e.action == actions::CANCEL && e.outcome == AuditOutcome::Succeeded));
    let finished: Vec<&EventKind> = page
        .events
        .iter()
        .map(|event| &event.kind)
        .filter(|kind| matches!(kind, EventKind::TaskFinished { .. }))
        .collect();
    assert_eq!(
        finished,
        [&EventKind::TaskFinished {
            task: submitted.task.id.0,
            state: "cancelled".into()
        }]
    );
    // Cancelling again changes nothing and publishes nothing.
    let _ = pool.cancel(&operator(), submitted.task.id).await;
    assert_eq!(
        store.read(0, 100).await.unwrap().events.len(),
        page.events.len()
    );
}

#[tokio::test]
async fn a_dry_run_names_the_machine_the_scheduler_would_choose_and_stores_nothing() {
    let lab = lab();
    let before = lab.audit().await.len();
    let waiting = lab
        .pool
        .dry_run_submit(&operator(), request("t", RetryPolicy::Never, 1000))
        .await
        .unwrap();
    assert_eq!(waiting.machine, None);
    assert!(waiting.reason.contains("wait"), "{}", waiting.reason);
    let mut agent = Agent::enrol(&lab.pool, "builder").await;
    agent.beat(&lab.pool, &[]).await;
    let audited_before = lab.audit().await.len();
    let placed = lab
        .pool
        .dry_run_submit(&operator(), request("t", RetryPolicy::Never, 1000))
        .await
        .unwrap();
    assert_eq!(placed.machine, Some(agent.id), "{placed:?}");
    assert!(!placed.verdicts.is_empty());
    // Nothing was stored nor audited.
    let tasks = lab.pool.tasks(false, None, 100).await.unwrap();
    assert!(tasks.tasks.is_empty());
    assert_eq!(lab.audit().await.len(), audited_before);
    assert!(before <= audited_before);
    // The same checks as a submission, unrecorded.
    assert_eq!(
        kind(
            lab.pool
                .dry_run_submit(&viewer(), request("t", RetryPolicy::Never, 1))
                .await
        ),
        PoolRefusalKind::Policy
    );
    let mut outside = request("t", RetryPolicy::Never, 1);
    outside.profile = "nope".into();
    assert_eq!(
        kind(lab.pool.dry_run_submit(&operator(), outside).await),
        PoolRefusalKind::Policy
    );
    assert_eq!(lab.audit().await.len(), audited_before);
}

/// A state store that counts what is written under `pool.packages/`.
#[derive(Default)]
struct CountingState {
    inner: MemoryStore,
    writes: AtomicUsize,
}

#[async_trait]
impl paapeos_core::ports::StateStore for CountingState {
    async fn get(&self, key: &str) -> ProviderResult<Option<Vec<u8>>> {
        self.inner.get(key).await
    }
    async fn put(&self, key: &str, value: Vec<u8>) -> ProviderResult<()> {
        if key.starts_with("pool.packages/") {
            self.writes.fetch_add(1, Ordering::SeqCst);
        }
        self.inner.put(key, value).await
    }
    async fn delete(&self, key: &str) -> ProviderResult<()> {
        self.inner.delete(key).await
    }
    async fn keys(&self, prefix: &str) -> ProviderResult<Vec<String>> {
        self.inner.keys(prefix).await
    }
}

fn report(version: &str) -> paapeos_core::updates::packages::PackageReport {
    paapeos_core::updates::packages::PackageReport {
        os: paapeos_core::updates::packages::parse_os_release("ID=debian\nVERSION_ID=12\n"),
        format: "dpkg".into(),
        packages: paapeos_core::updates::packages::parse_dpkg_status(&format!(
            "Package: libssl3\nSource: openssl\nVersion: {version}\n"
        )),
        pending: Vec::new(),
        reboot_required: false,
        at: 0,
        lists_refreshed_at: 0,
        can_apply: false,
        pending_unknown: false,
        unread: None,
    }
}

#[tokio::test]
async fn package_reports_stay_out_of_the_machine_record_and_are_written_only_when_they_change() {
    let state = Arc::new(CountingState::default());
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(T0));
    let pool = Pool::new(store.clone(), store.clone(), clock.clone(), settings())
        .with_package_reports(state.clone());
    let mut with_packages = registration("nas");
    with_packages.packages = Some(report("3.0.11-1"));
    let mut agent = Agent::enrol_as(&pool, with_packages).await;
    // Kept once, under its own key, though the join and the session both
    // carried it.
    assert_eq!(state.writes.load(Ordering::SeqCst), 1);
    assert_eq!(
        pool.package_report(agent.id).await.unwrap().packages[0].version,
        "3.0.11-1"
    );
    // Neither the machine's record nor its view in the API holds it.
    let listed = serde_json::to_string(&pool.machines().await.unwrap()).unwrap();
    assert!(!listed.contains("libssl3"), "{listed}");
    for _ in 0..5 {
        clock.advance(5);
        agent.beat(&pool, &[]).await;
    }
    agent.session(&pool).await;
    assert_eq!(
        state.writes.load(Ordering::SeqCst),
        1,
        "heartbeats and an unchanged report write nothing"
    );
    agent.registration.packages = Some(report("3.0.13-1"));
    agent.session(&pool).await;
    assert_eq!(state.writes.load(Ordering::SeqCst), 2);
    // An agent of 0.10 sends none: nothing changes.
    let old = Agent::enrol(&pool, "old").await;
    assert!(pool.package_report(old.id).await.is_none());
    // A pool that keeps no reports drops them.
    let plain = Pool::new(store.clone(), store.clone(), clock, settings());
    assert!(plain.package_report(agent.id).await.is_none());
}

#[tokio::test]
async fn what_waits_on_a_machine_outlives_a_restart_of_its_agent() {
    use paapeos_core::updates::packages::PendingPackage;
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(T0));
    let pool = Pool::new(store.clone(), store.clone(), clock.clone(), settings())
        .with_package_reports(store.clone());
    let mut with_packages = registration("nas");
    with_packages.packages = Some(report("3.0.11-1"));
    let mut agent = Agent::enrol_as(&pool, with_packages).await;
    // An agent of before says that nothing waits, and did not ask.
    let kept = pool.package_report(agent.id).await.unwrap();
    assert!(kept.pending_unknown && kept.pending.is_empty());

    let mut asked = report("3.0.11-1");
    asked.pending = vec![PendingPackage {
        name: "libssl3".into(),
        installed: "3.0.11-1".into(),
        candidate: "3.0.15-1".into(),
        security: true,
    }];
    asked.lists_refreshed_at = T0 - 60;
    asked.can_apply = true;
    let beat = |agent: &mut Agent, packages| HeartbeatRequest {
        incarnation: agent.incarnation,
        sample: agent.sample(),
        held: Vec::new(),
        packages: Some(packages),
        maintenance: None,
    };
    let first = beat(&mut agent, asked.clone());
    pool.heartbeat(agent.id, first).await.unwrap();

    // It starts again, and its administrator no longer allows them.
    let mut registered = report("3.0.11-1");
    registered.lists_refreshed_at = T0;
    registered.reboot_required = true;
    agent.registration.packages = Some(registered.clone());
    clock.advance(60);
    agent.session(&pool).await;
    let kept = pool.package_report(agent.id).await.unwrap();
    assert_eq!(kept.pending, asked.pending);
    assert!(!kept.pending_unknown);
    // The lists that said what waits are the ones of then.
    assert_eq!(kept.lists_refreshed_at, asked.lists_refreshed_at);
    assert!(kept.reboot_required && !kept.can_apply);

    // Once a package changed, nobody knows until it is asked.
    registered.packages = report("3.0.15-1").packages;
    agent.registration.packages = Some(registered.clone());
    agent.session(&pool).await;
    let kept = pool.package_report(agent.id).await.unwrap();
    assert!(kept.pending_unknown && kept.pending.is_empty());
    assert_eq!(kept.packages, registered.packages);
    let next = beat(&mut agent, registered);
    pool.heartbeat(agent.id, next).await.unwrap();
    let kept = pool.package_report(agent.id).await.unwrap();
    assert!(!kept.pending_unknown);
}

/// A release that is signed, or one that is not.
struct Signed(bool);

#[async_trait]
impl paapeos_core::pool::Releases for Signed {
    async fn checked(
        &self,
        version: &str,
    ) -> Result<paapeos_core::pool::CheckedRelease, paapeos_core::pool::ReleaseError> {
        if !self.0 {
            return Err(paapeos_core::pool::ReleaseError::NotTrusted("no".into()));
        }
        Ok(paapeos_core::pool::CheckedRelease {
            version: version.to_string(),
            source: "https://mirror.example.org".to_string(),
            signer: "release".to_string(),
            sums: Vec::new(),
        })
    }
}

/// A pool under `[pool.upgrade]` that offers 1.2.0, at 03:00 UTC, with its
/// release already read.
async fn upgrading(signed: bool, mode: paapeos_core::pool::UpgradeMode) -> Lab {
    let store = Arc::new(MemoryStore::default());
    let night = T0 - T0 % 86_400 + 86_400 + 3 * 3600;
    let clock = Arc::new(ManualClock::new(night));
    let releases = Arc::new(Signed(signed));
    let installers = Arc::new(install::Installers::new(releases, "1.2.0"));
    assert_eq!(installers.scripts().await.is_ok(), signed);
    let mut settings = settings();
    settings.upgrade.mode = mode;
    let pool = Pool::new(store.clone(), store.clone(), clock.clone(), settings)
        .with_installers(installers);
    Lab { clock, store, pool }
}

async fn running(pool: &Pool, name: &str, version: &str) -> Agent {
    let mut registration = registration(name);
    registration.agent_version = Some(version.to_string());
    Agent::enrol_as(pool, registration).await
}

#[tokio::test]
async fn a_heartbeat_names_a_newer_signed_version_to_a_few_at_a_time() {
    let lab = upgrading(true, paapeos_core::pool::UpgradeMode::Any).await;
    let mut first = running(&lab.pool, "first", "1.1.0").await;
    let mut second = running(&lab.pool, "second", "1.1.0").await;
    let mut newer = running(&lab.pool, "newer", "1.3.0").await;
    let named = Some("1.2.0".to_string());

    assert_eq!(first.beat(&lab.pool, &[]).await.upgrade, named);
    // One at a time, and never a downgrade.
    assert_eq!(second.beat(&lab.pool, &[]).await.upgrade, None);
    assert_eq!(newer.beat(&lab.pool, &[]).await.upgrade, None);
    assert_eq!(first.beat(&lab.pool, &[]).await.upgrade, named);
    // Both want it, whoever's turn it is.
    let view = lab.pool.machine(second.id).await.unwrap();
    assert_eq!(view.wanted_agent_version, named);
    let view = lab.pool.machine(newer.id).await.unwrap();
    assert_eq!(view.wanted_agent_version, None);

    // The first one upgraded: its place is free.
    first.registration.agent_version = named.clone();
    first.session(&lab.pool).await;
    assert_eq!(first.beat(&lab.pool, &[]).await.upgrade, None);
    assert_eq!(second.beat(&lab.pool, &[]).await.upgrade, named);
}

#[tokio::test]
async fn a_machine_that_does_not_upgrade_gives_up_its_place() {
    let lab = upgrading(true, paapeos_core::pool::UpgradeMode::Any).await;
    let mut stuck = running(&lab.pool, "stuck", "1.1.0").await;
    let mut waiting = running(&lab.pool, "waiting", "1.1.0").await;
    assert!(stuck.beat(&lab.pool, &[]).await.upgrade.is_some());

    lab.clock.advance(machines::UPGRADE_SECONDS);
    assert_eq!(stuck.beat(&lab.pool, &[]).await.upgrade, None);
    assert!(waiting.beat(&lab.pool, &[]).await.upgrade.is_some());

    // The next night it is asked again.
    lab.clock.advance(86_400 - machines::UPGRADE_SECONDS);
    assert!(stuck.beat(&lab.pool, &[]).await.upgrade.is_some());
    // And nothing outside the night.
    lab.clock.advance(6 * 3600);
    assert_eq!(stuck.beat(&lab.pool, &[]).await.upgrade, None);
}

/// A release source that is away until it is told to be back, counting how
/// often it is asked.
#[derive(Default)]
struct Away {
    asked: std::sync::atomic::AtomicUsize,
    back: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl paapeos_core::pool::Releases for Away {
    async fn checked(
        &self,
        version: &str,
    ) -> Result<paapeos_core::pool::CheckedRelease, paapeos_core::pool::ReleaseError> {
        use std::sync::atomic::Ordering::SeqCst;
        self.asked.fetch_add(1, SeqCst);
        Signed(self.back.load(SeqCst)).checked(version).await
    }
}

#[tokio::test]
async fn a_release_source_that_is_away_is_asked_less_and_less_often() {
    use std::sync::atomic::Ordering::SeqCst;
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(T0));
    let away = Arc::new(Away::default());
    let installers = install::Installers::new(away.clone(), "1.2.0").with_clock(clock.clone());
    let mut settings = settings();
    settings.upgrade.mode = paapeos_core::pool::UpgradeMode::Any;
    let pool = Pool::new(store.clone(), store, clock.clone(), settings)
        .with_installers(Arc::new(installers));
    let mut agent = running(&pool, "old", "1.1.0").await;
    // How often the source was asked, `seconds` later, after a heartbeat.
    macro_rules! asked_after {
        ($seconds:expr) => {{
            clock.advance($seconds);
            agent.beat(&pool, &[]).await;
            // The release is read in the background.
            tokio::task::yield_now().await;
            away.asked.load(SeqCst)
        }};
    }
    assert_eq!(asked_after!(0), 1);
    for (times, minutes) in [1, 5, 15, 60, 60, 60].into_iter().enumerate() {
        assert_eq!(asked_after!(minutes * 60 - 1), times + 1, "{minutes}");
        assert_eq!(asked_after!(1), times + 2, "{minutes}");
    }
    // It is back: it is read once more and then kept.
    away.back.store(true, SeqCst);
    assert_eq!(asked_after!(3600), 8);
    assert_eq!(asked_after!(86_400), 8);
    let view = pool.machine(agent.id).await.unwrap();
    assert_eq!(view.wanted_agent_version.as_deref(), Some("1.2.0"));
}

#[tokio::test]
async fn a_removed_machine_frees_its_place_among_the_upgrades() {
    let lab = upgrading(true, paapeos_core::pool::UpgradeMode::Any).await;
    let mut gone = running(&lab.pool, "gone", "1.1.0").await;
    let mut waiting = running(&lab.pool, "waiting", "1.1.0").await;
    assert!(gone.beat(&lab.pool, &[]).await.upgrade.is_some());
    assert_eq!(waiting.beat(&lab.pool, &[]).await.upgrade, None);
    lab.pool.remove_machine(&operator(), gone.id).await.unwrap();
    assert!(waiting.beat(&lab.pool, &[]).await.upgrade.is_some());
}

#[tokio::test]
async fn no_version_is_named_when_off_or_not_signed() {
    use paapeos_core::pool::UpgradeMode;
    for (signed, mode) in [(true, UpgradeMode::Off), (false, UpgradeMode::Any)] {
        let lab = upgrading(signed, mode).await;
        let mut agent = running(&lab.pool, "old", "1.1.0").await;
        assert_eq!(agent.beat(&lab.pool, &[]).await.upgrade, None);
        let view = lab.pool.machine(agent.id).await.unwrap();
        assert_eq!(view.wanted_agent_version, None);
    }
}

#[tokio::test]
async fn a_heartbeat_brings_a_new_package_report_and_an_oversized_one_is_refused() {
    use paapeos_core::updates::packages::{PendingPackage, MAX_PACKAGES};
    let state = Arc::new(CountingState::default());
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(T0));
    let pool = Pool::new(store.clone(), store.clone(), clock.clone(), settings())
        .with_package_reports(state.clone());
    let mut agent = Agent::enrol(&pool, "nas").await;
    let mut pending = report("3.0.11-1");
    pending.pending = vec![PendingPackage {
        name: "libssl3".into(),
        installed: "3.0.11-1".into(),
        candidate: "3.0.15-1".into(),
        security: true,
    }];
    let request = |agent: &mut Agent, packages| HeartbeatRequest {
        incarnation: agent.incarnation,
        sample: agent.sample(),
        held: Vec::new(),
        packages,
        maintenance: None,
    };
    let beat = request(&mut agent, Some(pending.clone()));
    let answer = pool.heartbeat(agent.id, beat).await.unwrap();
    assert!(answer.wants_packages);
    assert!(pool.package_report(agent.id).await.unwrap().pending[0].security);
    // One without a report leaves what is kept.
    let beat = request(&mut agent, None);
    pool.heartbeat(agent.id, beat).await.unwrap();
    assert_eq!(state.writes.load(Ordering::SeqCst), 1);
    let mut oversized = pending;
    oversized.pending = vec![oversized.pending[0].clone(); MAX_PACKAGES + 1];
    let beat = request(&mut agent, Some(oversized));
    assert_eq!(
        kind(pool.heartbeat(agent.id, beat).await),
        PoolRefusalKind::Invalid
    );
    assert_eq!(state.writes.load(Ordering::SeqCst), 1);
}

// ------------------------------------------------------------ bundles

/// The digest of `content`, as a task names it.
fn digest_of(content: &[u8]) -> Digest {
    use sha2::Digest as _;
    let hex: String = sha2::Sha256::digest(content)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("sha256:{hex}").parse().unwrap()
}

/// A lab that keeps bundles in memory, under `change`d settings.
fn bundle_lab(change: impl FnOnce(&mut PoolSettings)) -> Lab {
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(T0));
    let mut settings = settings();
    change(&mut settings);
    let pool = Pool::new(store.clone(), store.clone(), clock.clone(), settings)
        .with_bundles(Arc::new(MemoryBundles::default()));
    Lab { clock, store, pool }
}

fn piece(offset: u64, last: bool) -> BundlePiece {
    BundlePiece { offset, last }
}

/// An operator uploads `content` in one piece.
async fn upload(pool: &Pool, content: &[u8]) -> Digest {
    let digest = digest_of(content);
    pool.put_bundle(&operator(), &digest, &piece(0, true), content)
        .await
        .unwrap();
    digest
}

/// Submits a task whose input is the bundle `digest`.
async fn submit_with(pool: &Pool, name: &str, digest: &Digest) -> TaskId {
    let mut request = request(name, RetryPolicy::Never, 1000);
    request.inputs = vec![Input::Bundle {
        digest: digest.clone(),
        path: None,
    }];
    pool.submit(&operator(), request).await.unwrap().task.id
}

#[tokio::test]
async fn a_bundle_is_uploaded_in_pieces_by_an_operator_only() {
    let lab = bundle_lab(|_| {});
    let pool = &lab.pool;
    let digest = digest_of(b"hello, world");
    let refused = pool
        .put_bundle(&viewer(), &digest, &piece(0, false), b"hello")
        .await;
    assert_eq!(kind(refused), PoolRefusalKind::Policy);
    let first = pool
        .put_bundle(&operator(), &digest, &piece(0, false), b"hello")
        .await
        .unwrap();
    assert_eq!((first.bytes, first.bundle), (5, None));
    let again = pool
        .put_bundle(&operator(), &digest, &piece(0, false), b"hello")
        .await
        .unwrap();
    assert_eq!(again.bytes, 5);
    let gap = pool
        .put_bundle(&operator(), &digest, &piece(9, false), b"x")
        .await;
    assert_eq!(kind(gap), PoolRefusalKind::Invalid);
    let done = pool
        .put_bundle(&operator(), &digest, &piece(5, true), b", world")
        .await
        .unwrap();
    assert!(done.bundle.as_ref().is_some_and(|b| b.complete));
    // The last piece sent again, its answer lost, is answered the same.
    let resent = pool
        .put_bundle(&operator(), &digest, &piece(5, true), b", world")
        .await
        .unwrap();
    assert_eq!(resent, done);
    // What does not match its name is discarded.
    let wrong = digest_of(b"something else");
    let mismatch = pool
        .put_bundle(&operator(), &wrong, &piece(0, true), b"abc")
        .await;
    assert_eq!(kind(mismatch), PoolRefusalKind::Invalid);
    assert_eq!(pool.bundles().await.unwrap().len(), 1);
    let audit = lab.audit().await;
    let name = digest.to_string();
    for outcome in ["refused", "requested", "succeeded"] {
        assert!(audited(&audit, actions::BUNDLE_PUT, outcome, &name));
    }
}

#[tokio::test]
async fn bundles_keep_to_their_limits() {
    let lab = bundle_lab(|settings| {
        settings.bundle_bytes = 8;
        settings.bundles_total_bytes = 12;
    });
    let pool = &lab.pool;
    let large = pool
        .put_bundle(
            &operator(),
            &digest_of(b"123456789"),
            &piece(0, true),
            b"123456789",
        )
        .await;
    assert!(large.unwrap_err().to_string().contains("bundle_bytes"));
    upload(pool, b"12345678").await;
    let over = pool
        .put_bundle(&operator(), &digest_of(b"abcde"), &piece(0, true), b"abcde")
        .await;
    assert!(over
        .unwrap_err()
        .to_string()
        .contains("bundles_total_bytes"));
    upload(pool, b"abcd").await;
    let huge = vec![0u8; BUNDLE_PIECE_MAX_BYTES + 1];
    let refused = pool
        .put_bundle(&operator(), &digest_of(&huge), &piece(0, true), &huge)
        .await;
    assert_eq!(kind(refused), PoolRefusalKind::Invalid);
}

#[tokio::test]
async fn a_machine_reads_only_the_bundles_of_its_current_attempt() {
    let lab = bundle_lab(|_| {});
    let pool = &lab.pool;
    let digest = upload(pool, b"the sources").await;
    let other = upload(pool, b"another job's").await;
    let mut agent = Agent::enrol(pool, "builder").await;
    agent.beat(pool, &[]).await;
    // Nothing placed on it yet.
    let refused = pool.read_bundle(agent.id, &digest, 0, 100).await;
    assert_eq!(kind(refused), PoolRefusalKind::Policy);
    submit_with(pool, "compile", &digest).await;
    pool.tick().await.unwrap();
    let attempt = agent.fetch(pool).await.unwrap().attempt;
    // It reads what its attempt names, before it starts it, and no other.
    assert_eq!(
        pool.read_bundle(agent.id, &digest, 4, 100).await.unwrap(),
        b"sources"
    );
    let refused = pool.read_bundle(agent.id, &other, 0, 100).await;
    assert_eq!(kind(refused), PoolRefusalKind::Policy);
    let idle = Agent::enrol(pool, "idle").await;
    let refused = pool.read_bundle(idle.id, &digest, 0, 100).await;
    assert_eq!(kind(refused), PoolRefusalKind::Policy);
    assert!(audited(
        &lab.audit().await,
        actions::BUNDLES,
        "refused",
        &other.to_string()
    ));
    // Nor once the attempt is over.
    assert!(agent.start(pool, attempt).await.unwrap());
    agent.report(pool, attempt, success()).await.unwrap();
    let refused = pool.read_bundle(agent.id, &digest, 0, 100).await;
    assert_eq!(kind(refused), PoolRefusalKind::Policy);
}

#[tokio::test]
async fn an_unused_bundle_is_removed_and_one_in_use_never() {
    let lab = bundle_lab(|settings| settings.bundle_days = 2);
    let pool = &lab.pool;
    let needed = upload(pool, b"needed").await;
    let unused = upload(pool, b"unused").await;
    let task = submit_with(pool, "compile", &needed).await;
    let in_use = pool.delete_bundle(&operator(), &needed).await;
    assert_eq!(kind(in_use), PoolRefusalKind::State);
    let refused = pool.delete_bundle(&viewer(), &unused).await;
    assert_eq!(kind(refused), PoolRefusalKind::Policy);
    assert_eq!(pool.prune_bundles().await.unwrap(), 0);
    lab.clock.advance(3 * 86_400);
    // The scheduler's pass does it, by itself.
    pool.tick().await.unwrap();
    let kept: Vec<Digest> = pool
        .bundles()
        .await
        .unwrap()
        .into_iter()
        .map(|bundle| bundle.digest)
        .collect();
    assert_eq!(kept, std::slice::from_ref(&needed));
    assert!(audited(
        &lab.audit().await,
        actions::BUNDLE_PRUNE,
        "succeeded",
        &unused.to_string()
    ));
    // Its days start when the task that needs it is over.
    pool.cancel(&operator(), task).await.unwrap();
    assert_eq!(pool.prune_bundles().await.unwrap(), 0);
    lab.clock.advance(3 * 86_400);
    assert_eq!(pool.prune_bundles().await.unwrap(), 1);
    let gone = pool.delete_bundle(&operator(), &needed).await;
    assert_eq!(kind(gone), PoolRefusalKind::NotFound);
}

#[tokio::test]
async fn a_bundle_a_task_names_while_the_old_ones_are_removed_is_kept() {
    let bundles = Arc::new(MemoryBundles::default());
    let inner = Arc::new(MemoryStore::default());
    let gated = Arc::new(Gated::new(inner.clone(), false));
    let clock = Arc::new(ManualClock::new(T0));
    let pool_over = |store: Arc<dyn paapeos_core::ports::PoolStore>| {
        Pool::new(store, inner.clone(), clock.clone(), settings()).with_bundles(bundles.clone())
    };
    let pool = pool_over(gated.clone());
    let others = pool_over(inner.clone());
    let named = upload(&pool, b"named late").await;
    upload(&pool, b"never named").await;
    clock.advance(365 * 86_400);
    let digest = named.clone();
    *gated.after_tasks.lock().unwrap() = Some(Box::pin(async move {
        submit_with(&others, "late", &digest).await;
    }));
    assert_eq!(pool.prune_bundles().await.unwrap(), 1);
    let kept = pool.bundles().await.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!((&kept[0].digest, kept[0].used_unix), (&named, pool.now()));
}

// ---------------------------------------------------------- artifacts

#[tokio::test]
async fn a_piece_of_which_half_is_there_counts_once_towards_the_limit() {
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(T0));
    let files = Arc::new(paapeos_store::MemoryArtifacts::default());
    let mut settings = settings();
    settings.artifact_bytes = 12;
    let pool = Pool::new(store.clone(), store, clock, settings).with_artifacts(files.clone());
    let mut agent = Agent::enrol(&pool, "builder").await;
    agent.beat(&pool, &[]).await;
    let mut request = request("compile", RetryPolicy::Never, 1000);
    request.artifacts = Some("out".into());
    pool.submit(&operator(), request).await.unwrap();
    pool.tick().await.unwrap();
    let attempt = agent.fetch(&pool).await.unwrap().attempt;
    assert!(agent.start(&pool, attempt).await.unwrap());
    // The disk was full in the middle of the first piece.
    let content = b"hello, world";
    files
        .append(attempt.key(), "a.txt", 0, &content[..4])
        .await
        .unwrap();
    let piece = |offset| paapeos_core::api::pool::ArtifactPiece {
        task: attempt.task.0,
        generation: attempt.generation,
        machine: attempt.machine.0,
        incarnation: attempt.incarnation,
        name: "a.txt".into(),
        offset,
        sha256: None,
    };
    let sent = pool.put_artifact(agent.id, &piece(0), &content[..10]).await;
    assert_eq!(sent.unwrap().bytes, 10);
    let sent = pool.put_artifact(agent.id, &piece(10), b"d and more").await;
    assert!(sent.unwrap_err().to_string().contains("artifact_bytes"));
    let sent = pool
        .put_artifact(agent.id, &piece(10), &content[10..])
        .await;
    assert_eq!(sent.unwrap().bytes, 12);
}
