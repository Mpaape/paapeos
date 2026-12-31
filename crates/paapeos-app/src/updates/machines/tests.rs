//! A machine's security updates over a real pool and store: only the agent
//! is played by the test, one heartbeat at a time.

use super::*;
use crate::updates::{Adapters, PoolPackages, Updates};
use paapeos_core::api::pool::{
    CreateEnrolment, DrainRequest, HeartbeatRequest, HeartbeatResponse, JoinRequest, ReportRequest,
    SessionRequest, StartRequest, WorkRequest,
};
use paapeos_core::model::{Principal, Role};
use paapeos_core::pool::{
    Arch, AttemptRef, MachineId, MaintenanceReport, Os, Outcome, PoolSettings, ProcessSpec,
    Profile, Registration, RunnerKind, Sample, TaskRequest, TaskSpec,
};
use paapeos_core::ports::{Clock, ManualClock, StateStore};
use paapeos_core::updates::packages::{parse_os_release, PendingPackage};
use paapeos_core::updates::policy::{When, Why};
use paapeos_core::updates::run::{Run, RunState};
use paapeos_core::updates::view::{Refusal, RefusalKind};
use paapeos_core::updates::UpdatesSettings;
use paapeos_store::MemoryStore;
use std::future::Future;

const T0: u64 = 1_797_501_600;

fn operator() -> Principal {
    Principal {
        name: "ana".into(),
        role: Role::Operator,
    }
}

fn nas() -> ItemRef {
    "packages:pool/machines/nas".parse().unwrap()
}

/// What the machine reports with `waiting` security updates, and one other.
fn packages(waiting: usize) -> PackageReport {
    let update = |name: String, security| PendingPackage {
        name,
        installed: "1".into(),
        candidate: "2".into(),
        security,
    };
    PackageReport {
        os: parse_os_release("ID=debian\nVERSION_ID=12\n"),
        format: "dpkg".into(),
        pending: (0..waiting)
            .map(|n| update(format!("lib{n}"), true))
            .chain([update("tzdata".into(), false)])
            .collect(),
        at: T0,
        lists_refreshed_at: T0,
        can_apply: true,
        ..PackageReport::default()
    }
}

/// What outlives a server.
#[derive(Clone)]
struct Lab {
    store: Arc<MemoryStore>,
    clock: Arc<ManualClock>,
}

/// One start of the server.
struct Server {
    pool: Arc<Pool>,
    updates: Arc<Updates>,
}

/// The machine's agent, as far as the server sees it.
struct Nas {
    id: MachineId,
    incarnation: u64,
    seq: u64,
}

impl Lab {
    fn new() -> Lab {
        Lab {
            store: Arc::new(MemoryStore::default()),
            clock: Arc::new(ManualClock::new(T0)),
        }
    }

    fn server(&self, patience: Duration) -> Server {
        self.server_with(|pool| {
            Arc::new(MachineUpdater::new(pool).with_patience(Duration::from_millis(5), patience))
        })
    }

    fn server_with(&self, updater: impl FnOnce(Arc<Pool>) -> Arc<dyn Updater>) -> Server {
        let mut settings = PoolSettings {
            enabled: true,
            ..PoolSettings::default()
        };
        let build = Profile {
            commands: vec!["make".into()],
            ..Profile::default()
        };
        settings.profiles.insert("build".into(), build);
        let pool = Pool::new(
            self.store.clone(),
            self.store.clone(),
            self.clock.clone(),
            settings,
        )
        .with_package_reports(self.store.clone());
        let pool = Arc::new(pool);
        let updates = Updates::new(
            UpdatesSettings {
                enabled: true,
                apply: true,
                ..UpdatesSettings::default()
            },
            Adapters {
                inventories: vec![("pool".into(), Arc::new(PoolPackages::new(pool.clone())))],
                updaters: vec![updater(pool.clone())],
                ..Adapters::default()
            },
            self.store.clone(),
            self.store.clone(),
            self.clock.clone(),
        )
        .with_poll(Duration::from_millis(5))
        .with_settle(Duration::from_millis(20));
        Server {
            pool,
            updates: Arc::new(updates),
        }
    }
}

const PATIENT: Duration = Duration::from_secs(60);

impl Nas {
    async fn join(server: &Server) -> Nas {
        let registration = Registration::new(
            "nas",
            "identity-of-the-nas-0001",
            Arch::Amd64,
            Os::Linux,
            4,
            8 << 30,
            vec![RunnerKind::Process],
        );
        let token = server
            .pool
            .create_enrolment(&operator(), CreateEnrolment::default())
            .await
            .unwrap()
            .token;
        let joined = server
            .pool
            .join(JoinRequest {
                token,
                registration: registration.clone(),
                credential: None,
            })
            .await
            .unwrap();
        let session = server
            .pool
            .open_session(joined.machine, SessionRequest { registration })
            .await
            .unwrap();
        Nas {
            id: joined.machine,
            incarnation: session.incarnation,
            seq: 0,
        }
    }

    async fn say(
        &mut self,
        server: &Server,
        packages: Option<PackageReport>,
        maintenance: Option<(&str, MaintenanceState, Option<&str>)>,
    ) -> HeartbeatResponse {
        self.seq += 1;
        let request = HeartbeatRequest {
            incarnation: self.incarnation,
            sample: Sample {
                seq: self.seq,
                cpu_free_millis: 4000,
                memory_free_bytes: 8 << 30,
                ..Sample::default()
            },
            held: Vec::new(),
            packages,
            maintenance: maintenance.map(|(run, state, detail)| MaintenanceReport {
                run: run.into(),
                state,
                detail: detail.map(Into::into),
            }),
            network: None,
        };
        server.pool.heartbeat(self.id, request).await.unwrap()
    }

    /// Beats until the server names a run.
    async fn asked(&mut self, server: &Server) -> String {
        for _ in 0..1000 {
            if let Some(run) = self.say(server, None, None).await.maintenance {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the machine was not asked");
    }

    async fn drained(&self, server: &Server) -> bool {
        server.pool.machine(self.id).await.unwrap().machine.drain
    }

    /// Takes the one task that waits, and starts it.
    async fn work(&mut self, server: &Server) -> AttemptRef {
        let task = TaskSpec::Process(ProcessSpec::new("make"));
        let mut request = TaskRequest::new("make", "build", "build", task);
        request.requirements.cpu_millis = 100;
        request.requirements.memory_bytes = 1 << 20;
        self.say(server, None, None).await;
        server.pool.submit(&operator(), request).await.unwrap();
        server.pool.tick().await.unwrap();
        let ask = WorkRequest {
            incarnation: self.incarnation,
            wait_seconds: 0,
        };
        let work = server.pool.work(self.id, ask).await.unwrap().work;
        let attempt = work.expect("an attempt to run").attempt;
        let start = StartRequest { attempt };
        assert!(server.pool.start(self.id, start).await.unwrap().run);
        attempt
    }
}

/// Scans and asks for the update, as an operator.
async fn apply(server: &Server) -> Result<Run, Refusal> {
    server.updates.scan().await.unwrap();
    server.updates.apply_now(&operator(), &nas()).await
}

async fn ended(server: &Server) -> Run {
    for _ in 0..2000 {
        let run = server.updates.runs(None, 1).await.unwrap().remove(0);
        if run.state.ended() {
            return run;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the run did not end");
}

async fn stopped(server: &Server) -> Option<String> {
    server.updates.overview().await.unwrap().stopped
}

#[tokio::test]
async fn a_machine_is_drained_updated_and_let_to_work_again() {
    let lab = Lab::new();
    let server = lab.server(PATIENT);
    let mut nas_agent = Nas::join(&server).await;
    nas_agent.say(&server, Some(packages(2)), None).await;
    let run = apply(&server).await.unwrap();
    assert_eq!(run.from, "security updates waiting");
    assert_eq!(run.to, NOTHING_WAITS);
    assert_eq!(run.version, "2 security updates");
    let status = server.updates.item(&nas()).await.unwrap();
    assert_eq!(status.decision.when, When::Window, "{:?}", status.decision);
    let run = nas_agent.asked(&server).await;
    assert!(nas_agent.drained(&server).await);
    // Named until it ends, and an end alone is not enough: what the machine
    // has now must have come too.
    let waiting = Some((run.as_str(), MaintenanceState::Waiting, None));
    let answer = nas_agent.say(&server, None, waiting).await;
    assert_eq!(answer.maintenance.as_ref(), Some(&run));
    // Another run's end is not this one's.
    let other = Some(("another", MaintenanceState::Failed, None));
    nas_agent.say(&server, None, other).await;
    let done = Some((run.as_str(), MaintenanceState::Done, None));
    let answer = nas_agent.say(&server, None, done).await;
    assert_eq!(answer.maintenance.as_ref(), Some(&run));
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(nas_agent.drained(&server).await, "nothing was reported yet");
    let mut after = packages(0);
    after.reboot_required = true;
    let answer = nas_agent.say(&server, Some(after), done).await;
    assert_eq!(answer.maintenance, None);
    let run = ended(&server).await;
    assert_eq!(run.state, RunState::Succeeded, "{run:?}");
    assert!(run.detail.unwrap().contains("restart the machine"));
    assert!(!nas_agent.drained(&server).await);
    assert_eq!(stopped(&server).await, None);
    // Nothing waits any more, and there is no way back.
    let scan = server.updates.scan().await.unwrap();
    assert_eq!(scan.items[0].candidate, None);
    let refusal = server.updates.restore_now(&operator(), &nas()).await;
    assert_eq!(refusal.unwrap_err().kind, RefusalKind::Conflict);
    // The drain and its lifting are in the audit log, as the updates'.
    let audit = paapeos_core::ports::AuditLog::recent(&*lab.store, 1000)
        .await
        .unwrap();
    let drains = audit
        .iter()
        .filter(|e| e.action == "pool.machine.drain" && e.actor == "updates")
        .count();
    assert_eq!(drains, 4, "each asked and done");
}

#[tokio::test]
async fn a_machine_that_did_not_opt_in_waits_for_a_person() {
    let lab = Lab::new();
    let server = lab.server(PATIENT);
    let mut nas_agent = Nas::join(&server).await;
    let mut report = packages(2);
    report.can_apply = false;
    nas_agent.say(&server, Some(report), None).await;
    let refusal = apply(&server).await.unwrap_err();
    assert_eq!(refusal.kind, RefusalKind::Conflict);
    let status = server.updates.item(&nas()).await.unwrap();
    assert!(status.candidate.is_some() && !status.appliable);
    assert_eq!(status.decision.why, Why::NoUpdater);
    assert!(!nas_agent.drained(&server).await);
}

#[tokio::test]
async fn a_bad_run_ends_failed_and_nothing_claims_to_put_it_back() {
    // What the helper says, what still waits after it, and what is told.
    let unknown = PackageReport {
        pending_unknown: true,
        ..packages(0)
    };
    for (state, left, told) in [
        (MaintenanceState::Failed, packages(2), "no space left"),
        (
            MaintenanceState::Done,
            packages(1),
            "security updates still wait: 1",
        ),
        (
            MaintenanceState::Done,
            unknown,
            "the package manager could not say what still waits",
        ),
    ] {
        let lab = Lab::new();
        let server = lab.server(PATIENT);
        let mut nas_agent = Nas::join(&server).await;
        nas_agent.say(&server, Some(packages(2)), None).await;
        apply(&server).await.unwrap();
        let run = nas_agent.asked(&server).await;
        let detail = (state == MaintenanceState::Failed).then_some("no space left");
        let said = Some((run.as_str(), state, detail));
        nas_agent.say(&server, Some(left), said).await;
        let run = ended(&server).await;
        assert_eq!(run.state, RunState::Failed, "{run:?}");
        let detail = run.detail.unwrap();
        assert_eq!(detail, format!("the change failed: {told}"));
        assert!(!nas_agent.drained(&server).await);
        // The window stops until a person looks; then it is offered again.
        let why = stopped_soon(&server).await;
        assert!(why.contains(told), "{why}");
        server.updates.resume(&operator()).await.unwrap();
        server.updates.scan().await.unwrap();
        let status = server.updates.item(&nas()).await.unwrap();
        if status.candidate.is_some() {
            assert_eq!(status.decision.when, When::Window, "it is not skipped");
        } else {
            assert!(status.newer_error.is_some(), "{status:?}");
        }
        let audit = paapeos_core::ports::AuditLog::recent(&*lab.store, 1000)
            .await
            .unwrap();
        assert!(!audit.iter().any(|e| e.action == "updates.run.restoring"));
    }
}

/// The journal says how a run ended before the updates are stopped.
async fn stopped_soon(server: &Server) -> String {
    for _ in 0..1000 {
        if let Some(why) = stopped(server).await {
            return why;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the updates were not stopped");
}

#[tokio::test]
async fn a_machine_that_never_reports_ends_failed_in_time() {
    let lab = Lab::new();
    let server = lab.server(PATIENT);
    let mut nas_agent = Nas::join(&server).await;
    nas_agent.say(&server, Some(packages(2)), None).await;
    apply(&server).await.unwrap();
    nas_agent.asked(&server).await;
    until(&server, RunState::Verifying).await;
    // Its package manager has an hour besides the minutes of its health.
    lab.clock.advance(60 * 60);
    nas_agent.say(&server, None, None).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let run = server.updates.runs(None, 1).await.unwrap().remove(0);
    assert_eq!(run.state, RunState::Verifying);
    lab.clock.advance(11 * 60);
    let run = ended(&server).await;
    assert_eq!(run.state, RunState::Failed);
    assert!(run.detail.unwrap().ends_with("the machine is not online"));
    assert!(!nas_agent.drained(&server).await);
    stopped_soon(&server).await;
}

async fn until(server: &Server, state: RunState) {
    for _ in 0..1000 {
        if server.updates.runs(None, 1).await.unwrap()[0].state == state {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the run was never {}", state.as_str());
}

#[tokio::test]
async fn a_busy_machine_is_asked_only_once_its_work_ended() {
    let lab = Lab::new();
    let server = lab.server(PATIENT);
    let mut nas_agent = Nas::join(&server).await;
    nas_agent.say(&server, Some(packages(1)), None).await;
    let attempt = nas_agent.work(&server).await;
    apply(&server).await.unwrap();
    until(&server, RunState::Applying).await;
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert_eq!(nas_agent.say(&server, None, None).await.maintenance, None);
    }
    assert!(nas_agent.drained(&server).await, "it takes nothing new");
    let outcome = Outcome::Succeeded { exit_code: Some(0) };
    let report = ReportRequest { attempt, outcome };
    server.pool.report(nas_agent.id, report).await.unwrap();
    let run = nas_agent.asked(&server).await;
    let done = Some((run.as_str(), MaintenanceState::Done, None));
    nas_agent.say(&server, Some(packages(0)), done).await;
    assert_eq!(ended(&server).await.state, RunState::Succeeded);
}

#[tokio::test]
async fn work_that_does_not_end_leaves_the_machine_as_it_was() {
    let lab = Lab::new();
    let server = lab.server(Duration::from_millis(50));
    let mut nas_agent = Nas::join(&server).await;
    nas_agent.say(&server, Some(packages(1)), None).await;
    nas_agent.work(&server).await;
    apply(&server).await.unwrap();
    let run = ended(&server).await;
    assert_eq!(run.state, RunState::Failed);
    assert!(run.detail.unwrap().contains("work still runs"));
    assert!(!nas_agent.drained(&server).await);
    assert_eq!(nas_agent.say(&server, None, None).await.maintenance, None);
    // Nothing was changed: the other machines still get theirs.
    assert_eq!(stopped(&server).await, None);
}

#[tokio::test]
async fn the_drain_of_an_operator_stays() {
    let lab = Lab::new();
    let server = lab.server(PATIENT);
    let mut nas_agent = Nas::join(&server).await;
    nas_agent.say(&server, Some(packages(1)), None).await;
    let drain = DrainRequest { drain: true };
    server
        .pool
        .drain(&operator(), nas_agent.id, drain)
        .await
        .unwrap();
    apply(&server).await.unwrap();
    let run = nas_agent.asked(&server).await;
    let done = Some((run.as_str(), MaintenanceState::Done, None));
    nas_agent.say(&server, Some(packages(0)), done).await;
    assert_eq!(ended(&server).await.state, RunState::Succeeded);
    assert!(nas_agent.drained(&server).await);
}

/// Refuses every change, and cannot let go of the machine.
struct Stuck(MachineUpdater);

#[paapeos_core::async_trait]
impl Updater for Stuck {
    fn handles(&self, item: &ItemRef) -> bool {
        self.0.handles(item)
    }
    async fn current(&self, item: &ItemRef) -> ProviderResult<String> {
        self.0.current(item).await
    }
    async fn apply(&self, item: &ItemRef, _: &str) -> ProviderResult<()> {
        let machine = self.0.machine(item).await?.machine;
        self.0.pool.begin_maintenance(&machine).await.unwrap();
        Err(ProviderError::Invalid("no".into()))
    }
    async fn health(&self, item: &ItemRef) -> ProviderResult<ItemHealth> {
        self.0.health(item).await
    }
    fn can_restore(&self) -> bool {
        false
    }
    async fn finish(&self, _: &ItemRef) -> ProviderResult<Option<String>> {
        Err(ProviderError::Unreachable("the store is away".into()))
    }
}

#[tokio::test]
async fn a_drain_that_could_not_be_lifted_is_told() {
    let lab = Lab::new();
    let server = lab.server_with(|pool| Arc::new(Stuck(MachineUpdater::new(pool))));
    let mut nas_agent = Nas::join(&server).await;
    nas_agent.say(&server, Some(packages(1)), None).await;
    apply(&server).await.unwrap();
    until(&server, RunState::Applying).await;
    // It is tried again for the minutes a change's health has.
    tokio::time::sleep(Duration::from_millis(30)).await;
    lab.clock.advance(11 * 60);
    let run = ended(&server).await;
    assert_eq!(run.state, RunState::Failed);
    let detail = run.detail.unwrap();
    assert!(detail.contains("the change was refused"), "{detail}");
    assert!(detail.contains("what it held is still held"), "{detail}");
    assert!(nas_agent.drained(&server).await);

    // Once the store answers again, the next run takes it from there, and
    // the machine works again after it.
    let server = lab.server(PATIENT);
    nas_agent.say(&server, Some(packages(1)), None).await;
    apply(&server).await.unwrap();
    let run = nas_agent.asked(&server).await;
    let done = Some((run.as_str(), MaintenanceState::Done, None));
    nas_agent.say(&server, Some(packages(0)), done).await;
    let run = ended(&server).await;
    assert_eq!(run.state, RunState::Succeeded, "{run:?}");
    assert!(!nas_agent.drained(&server).await);
}

/// Runs `work` as one server that then stops dead, with what it had going.
fn killed<T>(work: impl Future<Output = T>) -> T {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let value = runtime.block_on(work);
    runtime.shutdown_timeout(Duration::from_secs(5));
    value
}

#[test]
fn a_server_that_stops_while_the_work_ends_asked_for_nothing() {
    let lab = Lab::new();
    let nas_agent = killed(async {
        let server = lab.server(PATIENT);
        let mut nas_agent = Nas::join(&server).await;
        nas_agent.say(&server, Some(packages(1)), None).await;
        nas_agent.work(&server).await;
        apply(&server).await.unwrap();
        while !nas_agent.drained(&server).await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        nas_agent
    });
    killed(async {
        let server = lab.server(PATIENT);
        assert_eq!(server.updates.recover().await.unwrap(), 1);
        let run = ended(&server).await;
        assert_eq!(run.state, RunState::Failed);
        assert!(run.detail.unwrap().contains("before the change was made"));
        assert!(!nas_agent.drained(&server).await, "its drain is lifted");
        assert_eq!(stopped(&server).await, None);
    });
}

#[test]
fn updates_installed_by_hand_while_the_server_was_down_end_the_maintenance() {
    let lab = Lab::new();
    let mut nas_agent = killed(async {
        let server = lab.server(PATIENT);
        let mut nas_agent = Nas::join(&server).await;
        nas_agent.say(&server, Some(packages(1)), None).await;
        nas_agent.work(&server).await;
        apply(&server).await.unwrap();
        while !nas_agent.drained(&server).await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        nas_agent
    });
    killed(async {
        let server = lab.server(PATIENT);
        nas_agent.say(&server, Some(packages(0)), None).await;
        assert_eq!(server.updates.recover().await.unwrap(), 1);
        let run = ended(&server).await;
        assert_eq!(run.state, RunState::Failed);
        assert!(run.detail.unwrap().contains("before the change was made"));
        assert!(!nas_agent.drained(&server).await, "it takes work again");
        assert_eq!(stopped(&server).await, None);
    });
}

#[test]
fn a_server_that_stops_after_it_asked_goes_on_with_the_same_run() {
    // The machine answers while the server is up, or only after it is back.
    for before in [true, false] {
        let lab = Lab::new();
        let (mut nas_agent, run) = killed(async {
            let server = lab.server(PATIENT);
            let mut nas_agent = Nas::join(&server).await;
            nas_agent.say(&server, Some(packages(1)), None).await;
            apply(&server).await.unwrap();
            let run = nas_agent.asked(&server).await;
            if before {
                let done = Some((run.as_str(), MaintenanceState::Done, None));
                nas_agent.say(&server, None, done).await;
            }
            (nas_agent, run)
        });
        killed(async {
            let server = lab.server(PATIENT);
            assert_eq!(server.updates.recover().await.unwrap(), 1);
            assert_eq!(nas_agent.asked(&server).await, run, "never asked twice");
            let done = Some((run.as_str(), MaintenanceState::Done, None));
            nas_agent.say(&server, Some(packages(0)), done).await;
            let run = ended(&server).await;
            assert_eq!(run.state, RunState::Succeeded, "{run:?}");
            assert!(!nas_agent.drained(&server).await);
        });
    }
}

#[tokio::test]
async fn a_run_let_go_of_but_not_yet_written_as_ended_is_judged_by_what_runs() {
    for (left, state) in [(0, RunState::Succeeded), (1, RunState::Failed)] {
        let lab = Lab::new();
        let server = lab.server(PATIENT);
        let mut nas_agent = Nas::join(&server).await;
        nas_agent.say(&server, Some(packages(1)), None).await;
        apply(&server).await.unwrap();
        let run = nas_agent.asked(&server).await;
        let done = Some((run.as_str(), MaintenanceState::Done, None));
        nas_agent.say(&server, Some(packages(left)), done).await;
        let mut run = ended(&server).await;
        // As the server that stopped just before left it.
        run.state = RunState::Verifying;
        run.updated = lab.clock.now_unix();
        let key = format!("updates.run/{}", run.id);
        let bytes = serde_json::to_vec(&run).unwrap();
        lab.store.put(&key, bytes).await.unwrap();
        let server = lab.server(PATIENT);
        nas_agent.say(&server, None, None).await;
        assert_eq!(server.updates.recover().await.unwrap(), 1);
        assert_eq!(ended(&server).await.state, state);
    }
}
