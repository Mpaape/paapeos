//! The agent's loop: a session with the server, heartbeats that renew the
//! leases of what runs, a long poll for work, and one task per attempt
//! (ADR 10).
//!
//! - Every start opens a **session** and gets a new incarnation. A call
//!   refused as coming from an older incarnation ends the session: what it
//!   held is killed and forgotten, and a new session opens.
//! - **Heartbeats** carry a numbered sample of the machine's load and the
//!   attempts the agent holds. Their answer renews leases (counted from when
//!   the heartbeat was sent), and names attempts to fence (kill and forget)
//!   or to cancel (stop and report cancelled).
//! - **An attempt** is prepared (runner, isolation, secrets, inputs checked
//!   against their digests), then started only once the server accepts its
//!   start. Its output goes to the server in numbered pieces while it runs;
//!   when it ends, its outcome is sent until the server answers. If its
//!   lease runs out first, the agent kills its whole process tree and
//!   reports it fenced, never as a success.
//! - A heartbeat's answer may name a newer version of the agent. Where the
//!   owner allows upgrades, it takes no more work, waits until it holds
//!   nothing and asks root's helper for it ([`crate::upgrade`]).
//! - It may also name a run of the system's security updates. The server has
//!   drained the machine then; the agent asks another helper of root, and
//!   says in its heartbeats how it goes ([`crate::maintenance`]).
//! - It may also ask what the machine sees of its network, and give it a turn
//!   to time the devices there.
//! - The agent stops on a signal: it stops polling, asks what runs to stop,
//!   kills what is left after the grace period, and reports it fenced.

mod network;

use crate::exec::{self, Control, Ended, Executors, Job, Lease, Stop};
use crate::facts::Sampler;
use crate::inputs::Inputs;
use crate::logs::{self, LogBuffer, SharedLog};
use crate::maintenance;
use crate::packages::Sent;
use crate::secrets::Secrets;
use crate::state::AgentPaths;
use crate::status::{AttemptStatus, Phase, Status};
use crate::upgrade;
use paapeos_client::{Client, ClientError};
use paapeos_core::api::pool::{
    AgentTiming, Dispatch, HeartbeatRequest, LogsRequest, PoolRefusalKind, ReportRequest,
    SessionRequest, SessionResponse, StartRequest, WorkRequest,
};
use paapeos_core::detect::Eye;
use paapeos_core::pool::{
    validate_packages, AttemptKey, AttemptRef, MachineId, MaintenanceReport, MaintenanceState,
    Outcome, RefusalKind, Registration, Sample, TaskSpec, UpgradeMode,
};
use paapeos_core::updates::packages::PackageReport;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

/// Everything the agent's loop needs.
pub struct Agent {
    /// The client of the server it joined, with the machine's credential.
    pub client: Client,
    /// The server's address, for the status file.
    pub server: String,
    /// The machine's id in the pool.
    pub machine: MachineId,
    /// What the machine announces at every session.
    pub registration: Registration,
    /// How it runs tasks.
    pub executors: Executors,
    /// Its directory.
    pub paths: AgentPaths,
    /// Where it reads secrets.
    pub secrets: Secrets,
    /// Where it gets inputs.
    pub inputs: Inputs,
    /// How long an attempt asked to stop has before it is killed.
    pub grace: Duration,
    /// The most output of one attempt kept waiting for the server.
    pub log_buffer_bytes: usize,
    /// Values kept out of every attempt's logs (the machine's credential).
    pub hidden: Vec<String>,
    /// What it announces as free processor time and memory.
    pub load: crate::facts::Load,
    /// The root of the system whose packages it reports (`/` for this
    /// machine), or `None` to report none after the start.
    pub packages_root: Option<std::path::PathBuf>,
    /// How far the owner lets it ask for upgrades.
    pub upgrades: UpgradeMode,
    /// Where root's helper writes how the system's security updates ended,
    /// when the owner lets the agent ask for them (ADR 56).
    pub security_updates: Option<std::path::PathBuf>,
    /// What it looks at the network with, for a server that asks; none for
    /// an agent that measures nothing.
    pub network: Option<Arc<dyn Eye>>,
}

/// How many times the output of an attempt may fail, while the server answers
/// heartbeats, before the attempt is reported without it.
const OUTPUT_ROUNDS: u32 = 3;
/// How long root's helper has to take a request for an upgrade.
const UPGRADE_TAKEN: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 60 });
/// How long it then has to replace this agent, which waits without work.
const UPGRADE_DONE: Duration = Duration::from_secs(if cfg!(test) { 4 } else { 600 });

impl std::fmt::Debug for Agent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Agent")
            .field("server", &self.server)
            .field("machine", &self.registration.name)
            .field("executors", &self.executors)
            .field("paths", &self.paths)
            .finish_non_exhaustive()
    }
}

/// Why the agent's loop stopped with an error.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AgentError {
    /// The server no longer accepts the machine's credential: the machine
    /// was removed, or joined again from elsewhere.
    #[error(
        "the server refuses this machine's credential ({0}): it was removed from the pool or \
         joined again elsewhere; join again with a new enrolment token"
    )]
    Revoked(String),
}

/// The package report waiting for a heartbeat.
#[derive(Default)]
struct PackageOutbox {
    /// Whether the server says it takes reports.
    wanted: bool,
    report: Option<PackageReport>,
    /// The last heartbeat that carried the report failed: the next goes
    /// without it, so that a report never keeps leases from being renewed.
    hold: bool,
    /// The run of security updates the last answer named.
    run: Option<String>,
    /// How that run stands.
    maintenance: Option<MaintenanceReport>,
}

/// Why a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// The agent is stopping.
    Shutdown,
    /// A later start of the agent (or another agent with the same
    /// credential) opened a session.
    OldIncarnation,
    /// The credential is refused.
    Revoked,
}

/// Doubling waits between retries, with a little jitter.
#[derive(Debug, Clone)]
pub struct Backoff {
    first: Duration,
    max: Duration,
    next: Duration,
}

impl Backoff {
    /// Waits from `first` up to `max`.
    #[must_use]
    pub fn new(first: Duration, max: Duration) -> Backoff {
        Backoff {
            first,
            max,
            next: first,
        }
    }

    /// The next wait: the last one doubled, up to the maximum, give or take
    /// a fifth.
    pub fn wait(&mut self) -> Duration {
        let base = self.next;
        self.next = (self.next * 2).min(self.max);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.subsec_nanos());
        let jitter = f64::from(nanos % 400) / 1000.0 - 0.2;
        base.mul_f64(1.0 + jitter)
    }

    /// Starts again from the first wait.
    pub fn reset(&mut self) {
        self.next = self.first;
    }
}

fn now_unix() -> u64 {
    paapeos_core::model::time::now_unix()
}

/// Waits until `shutdown` is true (or nobody can set it any more).
async fn stopping(shutdown: &mut watch::Receiver<bool>) {
    while !*shutdown.borrow_and_update() {
        if shutdown.changed().await.is_err() {
            return;
        }
    }
}

impl Agent {
    /// Runs until `shutdown` turns true, or the credential is refused.
    ///
    /// # Errors
    ///
    /// [`AgentError::Revoked`] when the server no longer accepts the
    /// machine's credential.
    pub async fn run(
        self: Arc<Self>,
        mut shutdown: watch::Receiver<bool>,
    ) -> Result<(), AgentError> {
        clean(&self.paths.work_dir());
        let mut backoff = Backoff::new(Duration::from_secs(1), Duration::from_secs(60));
        loop {
            if *shutdown.borrow() {
                return Ok(());
            }
            let request = SessionRequest {
                registration: self.registration.clone(),
            };
            let opened = tokio::select! {
                opened = self.client.pool_session(&request) => opened,
                () = stopping(&mut shutdown) => return Ok(()),
            };
            let wait = match opened {
                Ok(opened) => {
                    tracing::info!(
                        machine = %opened.machine,
                        incarnation = opened.incarnation,
                        "session opened"
                    );
                    let began = Instant::now();
                    match Session::run(self.clone(), opened, shutdown.clone()).await {
                        End::Shutdown => return Ok(()),
                        End::Revoked => return Err(self.revoked("during the session".into())),
                        End::OldIncarnation => {
                            tracing::warn!(
                                "a later session of this machine replaced this one (is another \
                                 agent running with the same credential?); opening a new one"
                            );
                            if began.elapsed() > Duration::from_secs(600) {
                                backoff.reset();
                            }
                            backoff.wait()
                        }
                    }
                }
                Err(ClientError::Unauthorized(message)) => {
                    return Err(self.revoked(message));
                }
                Err(error) => {
                    let wait = if error.refusal() == Some(PoolRefusalKind::Disabled) {
                        Duration::from_secs(30)
                    } else {
                        backoff.wait()
                    };
                    tracing::warn!(%error, ?wait, "cannot open a session");
                    self.write_status(None, false, None, Some(error.to_string()), &[]);
                    wait
                }
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = stopping(&mut shutdown) => return Ok(()),
            }
        }
    }

    /// The end of an agent whose machine was taken out of the pool, left
    /// where `status` reads it.
    fn revoked(&self, message: String) -> AgentError {
        let error = AgentError::Revoked(message);
        self.write_status(None, false, None, Some(error.to_string()), &[]);
        error
    }

    fn write_status(
        &self,
        incarnation: Option<u64>,
        connected: bool,
        last_heartbeat_unix: Option<u64>,
        last_error: Option<String>,
        attempts: &[AttemptStatus],
    ) {
        let status = Status {
            pid: std::process::id(),
            server: self.server.clone(),
            machine: self.machine,
            incarnation,
            connected,
            updated_unix: now_unix(),
            last_heartbeat_unix,
            last_error,
            runners: self.executors.runners().iter().map(|r| r.kind).collect(),
            attempts: attempts.to_vec(),
        };
        let _ = status.save(&self.paths.status_file());
    }
}

/// Removes what earlier starts of the agent left in the work directory:
/// scratch directories and the files beside them.
fn clean(work: &Path) {
    if let Ok(entries) = std::fs::read_dir(work) {
        for entry in entries.flatten() {
            let path = entry.path();
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            let _ = if is_dir {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
        }
    }
    let _ = std::fs::create_dir_all(work);
}

/// An attempt the agent holds.
struct Held {
    reference: AttemptRef,
    name: String,
    phase: Phase,
    control: watch::Sender<Control>,
    pid: Option<u32>,
}

/// One session: from opening it to its end.
struct Session {
    agent: Arc<Agent>,
    machine: MachineId,
    incarnation: u64,
    timing: Mutex<AgentTiming>,
    held: Mutex<BTreeMap<AttemptKey, Held>>,
    end: watch::Sender<Option<End>>,
    slots: Arc<Semaphore>,
    sampler: Arc<Mutex<Sampler>>,
    /// The last sample taken, for the next heartbeat.
    sample: watch::Sender<Option<Sample>>,
    contact: Mutex<Contact>,
    packages: Mutex<PackageOutbox>,
    network: network::Outbox,
    /// Counts the times the server answered a heartbeat again after it had
    /// stopped answering: what waits to be sent goes at once, and the agent
    /// asks for work at once.
    answers_again: watch::Sender<u64>,
    /// The version the last heartbeat's answer named, if this agent should
    /// ask for it.
    upgrade: Mutex<Option<String>>,
}

/// Aborts a task when dropped: what a task started for itself ends with it.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What the session knows of its contact with the server.
#[derive(Default)]
struct Contact {
    connected: bool,
    last_heartbeat_unix: Option<u64>,
    last_error: Option<String>,
}

/// What preparing and running an attempt came to: an outcome to report
/// (with the output to send first), or nothing (forget it).
type Step = Option<(Outcome, Option<SharedLog>)>;

impl Session {
    async fn run(
        agent: Arc<Agent>,
        opened: SessionResponse,
        shutdown: watch::Receiver<bool>,
    ) -> End {
        let max_tasks = agent.registration.allocatable().max_tasks.max(1);
        let session = Arc::new(Session {
            sampler: Arc::new(Mutex::new(
                Sampler::new(agent.paths.work_dir()).with_load(agent.load),
            )),
            agent,
            machine: opened.machine,
            incarnation: opened.incarnation,
            timing: Mutex::new(opened.timing),
            held: Mutex::new(BTreeMap::new()),
            end: watch::channel(None).0,
            slots: Arc::new(Semaphore::new(max_tasks as usize)),
            sample: watch::channel(None).0,
            contact: Mutex::new(Contact {
                connected: true,
                ..Contact::default()
            }),
            answers_again: watch::channel(0).0,
            packages: Mutex::default(),
            network: network::Outbox::default(),
            upgrade: Mutex::new(None),
        });
        session.write_status();
        let heartbeats = tokio::spawn(session.clone().heartbeats());
        let poller = tokio::spawn(session.clone().poll());
        let mut ended = session.end.subscribe();
        let mut shutdown = shutdown;
        tokio::select! {
            () = async { while ended.borrow_and_update().is_none() { if ended.changed().await.is_err() { break; } } } => {}
            () = stopping(&mut shutdown) => session.end_with(End::Shutdown),
        }
        let end = session.ended().unwrap_or(End::Shutdown);
        poller.abort();
        let stop = if end == End::Shutdown {
            Stop::Shutdown
        } else {
            heartbeats.abort();
            Stop::Forget
        };
        session.stop_all(stop);
        // What runs gets its grace period, and its report some time more.
        let limit = Instant::now() + session.agent.grace + Duration::from_secs(20);
        while !session.lock_held().is_empty() && Instant::now() < limit {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        heartbeats.abort();
        session.write_status();
        end
    }

    fn lock_held(&self) -> std::sync::MutexGuard<'_, BTreeMap<AttemptKey, Held>> {
        self.held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn timing(&self) -> AgentTiming {
        *self
            .timing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn ended(&self) -> Option<End> {
        *self.end.borrow()
    }

    /// Whether the server answered the last heartbeat.
    fn connected(&self) -> bool {
        self.contact
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .connected
    }

    /// Whether the session ended for good: a later one replaced it, or the
    /// credential was refused. Nothing more is sent for it.
    fn replaced(&self) -> bool {
        matches!(self.ended(), Some(End::OldIncarnation | End::Revoked))
    }

    fn end_with(&self, why: End) {
        self.end.send_if_modified(|end| {
            if end.is_none() {
                *end = Some(why);
                true
            } else {
                false
            }
        });
    }

    /// Reacts to an error every machine call may get: an older incarnation
    /// or a refused credential end the session.
    fn on_error(&self, error: &ClientError) {
        if matches!(error, ClientError::Unauthorized(_)) {
            self.end_with(End::Revoked);
        } else if error.refusal() == Some(PoolRefusalKind::OldIncarnation) {
            self.end_with(End::OldIncarnation);
        }
    }

    fn stop(&self, key: AttemptKey, reference: Option<&AttemptRef>, stop: Stop) {
        if let Some(held) = self.lock_held().get(&key) {
            if reference.is_none_or(|reference| *reference == held.reference) {
                held.control.send_modify(|control| {
                    // A cancel does not soften a kill already asked for.
                    if control.stop.is_none() || stop == Stop::Forget {
                        control.stop = Some(stop);
                    }
                });
            }
        }
    }

    fn stop_all(&self, stop: Stop) {
        let keys: Vec<AttemptKey> = self.lock_held().keys().copied().collect();
        for key in keys {
            self.stop(key, None, stop);
        }
    }

    fn set_phase(&self, key: AttemptKey, phase: Phase) {
        if let Some(held) = self.lock_held().get_mut(&key) {
            held.phase = phase;
        }
    }

    fn write_status(&self) {
        let attempts: Vec<AttemptStatus> = self
            .lock_held()
            .values()
            .map(|held| AttemptStatus {
                attempt: held.reference,
                name: held.name.clone(),
                phase: held.phase,
            })
            .collect();
        let (connected, last, error) = {
            let contact = self
                .contact
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (
                contact.connected,
                contact.last_heartbeat_unix,
                contact.last_error.clone(),
            )
        };
        let mut status = Status {
            pid: std::process::id(),
            server: self.agent.server.clone(),
            machine: self.machine,
            incarnation: Some(self.incarnation),
            connected,
            updated_unix: now_unix(),
            last_heartbeat_unix: last,
            last_error: error,
            runners: self
                .agent
                .executors
                .runners()
                .iter()
                .map(|r| r.kind)
                .collect(),
            attempts,
        };
        if self.ended().is_some() {
            status.incarnation = None;
        }
        let _ = status.save(&self.agent.paths.status_file());
    }

    fn contact(&self, result: Result<(), String>) {
        let mut contact = self
            .contact
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match result {
            Ok(()) => {
                if !contact.connected {
                    tracing::info!("the server answers again");
                    self.answers_again.send_modify(|count| *count += 1);
                }
                contact.connected = true;
                contact.last_heartbeat_unix = Some(now_unix());
                contact.last_error = None;
            }
            Err(error) => {
                if contact.connected {
                    tracing::warn!(%error, "the server does not answer heartbeats");
                }
                contact.connected = false;
                contact.last_error = Some(error);
            }
        }
    }

    // ---------------------------------------------------------- heartbeats

    async fn heartbeats(self: Arc<Self>) {
        let _samples = AbortOnDrop(tokio::spawn(self.clone().samples()));
        let _packages = AbortOnDrop(tokio::spawn(self.clone().package_reports()));
        let _network = AbortOnDrop(tokio::spawn(self.clone().network_reports()));
        // The first heartbeat carries a sample.
        let mut sampled = self.sample.subscribe();
        let _ = sampled.wait_for(Option::is_some).await;
        loop {
            // Every `heartbeat_seconds` from when the last one began, not
            // from when its answer came: the round trip takes time, more
            // on a busy machine, and a lease is only a few heartbeats long.
            let began = Instant::now();
            self.heartbeat().await;
            if self.replaced() {
                return;
            }
            let every = Duration::from_secs(self.timing().heartbeat_seconds.max(1));
            tokio::time::sleep_until(began + every).await;
        }
    }

    /// Samples the machine's load every `heartbeat_seconds`, apart from
    /// the heartbeats: measuring takes longer the busier the machine is
    /// (above a second on a loaded one), and a heartbeat that waited for
    /// it would come too late to renew a lease. A heartbeat carries the
    /// last sample; the server ignores one it already has.
    async fn samples(self: Arc<Self>) {
        // Processor use is measured between two readings.
        tokio::time::sleep(Duration::from_millis(300)).await;
        loop {
            let began = Instant::now();
            let running: Vec<(AttemptKey, u32)> = self
                .lock_held()
                .iter()
                .filter_map(|(key, held)| held.pid.map(|pid| (*key, pid)))
                .collect();
            let sampler = self.sampler.clone();
            let sample = tokio::task::spawn_blocking(move || {
                sampler
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .sample(&running)
            })
            .await
            .unwrap_or_default();
            self.sample.send_replace(Some(sample));
            let every = Duration::from_secs(self.timing().heartbeat_seconds.max(1));
            tokio::time::sleep_until(began + every).await;
        }
    }

    fn outbox(&self) -> std::sync::MutexGuard<'_, PackageOutbox> {
        self.packages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Leaves a package report for the next heartbeat when the server takes
    /// them and one is due: apart from the heartbeats, since the package
    /// manager may take long to answer.
    async fn package_reports(self: Arc<Self>) {
        let Some(root) = self.agent.packages_root.clone() else {
            return;
        };
        let mut sent: Option<Sent> = None;
        // The run whose end was said, together with a report read after it.
        let mut told: Option<MaintenanceReport> = None;
        loop {
            let changed = crate::packages::changed_at(&root);
            let (wanted, run) = {
                let outbox = self.outbox();
                (outbox.wanted, outbox.run.clone())
            };
            let stands = match &run {
                // Named again, by a server that started again, it is told again.
                None => {
                    told = None;
                    None
                }
                Some(run) if told.as_ref().is_some_and(|told| told.run == *run) => told.clone(),
                Some(run) => Some(self.maintain(run)),
            };
            let ended = told != stands
                && stands
                    .as_ref()
                    .is_some_and(|stands| stands.state != MaintenanceState::Waiting);
            if wanted && (ended || crate::packages::due(sent, changed, Instant::now())) {
                let report = crate::packages::current(&root).await;
                sent = Some(Sent::new(report.as_ref(), changed, Instant::now()));
                if let Some(mut report) = report {
                    report.can_apply = self.agent.security_updates.is_some();
                    match validate_packages(&report) {
                        Ok(()) => self.outbox().report = Some(report),
                        Err(error) => tracing::warn!(%error, "the packages are not reported"),
                    }
                }
            }
            if ended {
                told.clone_from(&stands);
            }
            // After the report, so that no heartbeat says an end without it.
            self.outbox().maintenance = stands;
            let every = Duration::from_secs(self.timing().heartbeat_seconds.max(1));
            tokio::time::sleep(every).await;
        }
    }

    /// Asks for the security updates of `run`, once, and says how it stands.
    fn maintain(&self, run: &str) -> MaintenanceReport {
        match &self.agent.security_updates {
            Some(result) => maintenance::follow(&self.agent.paths, result, run),
            None => MaintenanceReport {
                run: run.to_string(),
                state: MaintenanceState::Failed,
                detail: Some("this machine does not let paapeOS install them".into()),
            },
        }
    }

    async fn heartbeat(&self) {
        let held: Vec<AttemptRef> = {
            let table = self.lock_held();
            // A machine that slept past a lease kills the attempt before it
            // says anything to the server.
            let now = Instant::now();
            for held in table.values() {
                held.control.send_if_modified(|control| {
                    let ran_out = control.lease.is_some_and(|lease| lease.ran_out(now));
                    let fence = control.stop.is_none() && ran_out;
                    if fence {
                        control.stop = Some(Stop::Fence);
                    }
                    fence
                });
            }
            table.values().map(|held| held.reference).collect()
        };
        let sample = self.sample.borrow().clone().unwrap_or_default();
        let (packages, maintenance) = {
            let mut outbox = self.outbox();
            let send = outbox.wanted && !outbox.hold;
            let packages = if send { outbox.report.take() } else { None };
            // Only what the last answer asked about: an older server refuses
            // the field.
            let run = outbox.run.clone();
            let maintenance = outbox.maintenance.clone();
            (
                packages,
                maintenance.filter(|m| Some(&m.run) == run.as_ref()),
            )
        };
        let sent = Instant::now();
        let request = HeartbeatRequest {
            incarnation: self.incarnation,
            sample,
            held,
            packages,
            maintenance,
            network: self.network.take(),
        };
        match self.agent.client.pool_heartbeat(&request).await {
            Ok(answer) => {
                {
                    let mut outbox = self.outbox();
                    outbox.wanted = answer.wants_packages;
                    outbox.hold = false;
                    outbox.run = answer.maintenance;
                }
                self.network.heard(answer.wants_network, answer.measure);
                *self
                    .timing
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = answer.timing;
                let until = Lease::after(sent, Duration::from_secs(answer.timing.lease_seconds));
                {
                    let table = self.lock_held();
                    for reference in &answer.renewed {
                        if let Some(held) = table.get(&reference.key()) {
                            if held.reference == *reference {
                                held.control
                                    .send_if_modified(|control| match control.lease {
                                        Some(lease) if until.outlasts(&lease) => {
                                            control.lease = Some(until);
                                            true
                                        }
                                        _ => false,
                                    });
                            }
                        }
                    }
                }
                for reference in &answer.fence {
                    tracing::warn!(attempt = %reference, "the server fences this attempt: killed and forgotten");
                    self.stop(reference.key(), Some(reference), Stop::Forget);
                }
                for reference in &answer.cancel {
                    tracing::info!(attempt = %reference, "cancelled");
                    self.stop(reference.key(), Some(reference), Stop::Cancel);
                }
                self.consider_upgrade(answer.upgrade);
                self.contact(Ok(()));
            }
            Err(error) => {
                // A server that could not take it now is sent it again; one
                // that refused it gets the next report.
                let again = matches!(
                    error,
                    ClientError::Unreachable(_)
                        | ClientError::Timeout(_)
                        | ClientError::Status { status: 500.., .. }
                ) || error.refusal().is_some_and(PoolRefusalKind::is_transient);
                if let Some(report) = request.packages.filter(|_| again) {
                    let mut outbox = self.outbox();
                    outbox.report.get_or_insert(report);
                    outbox.hold = true;
                }
                self.network
                    .failed(request.network.filter(|_| again), again);
                if !again {
                    // Nothing a server refused may keep leases from being
                    // renewed: it names the run again.
                    self.outbox().run = None;
                }
                self.on_error(&error);
                self.contact(Err(error.to_string()));
            }
        }
        self.write_status();
    }

    // ------------------------------------------------------------- upgrades

    /// Keeps the version a heartbeat's answer named, or that it names none
    /// any more: the server gives a machine a while, then another its turn.
    fn consider_upgrade(&self, named: Option<String>) {
        let limit = self.agent.upgrades;
        let wanted =
            named.filter(|version| upgrade::worth_asking(limit, &self.agent.paths, version));
        let mut upgrade = self
            .upgrade
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *upgrade != wanted {
            match &wanted {
                Some(version) => {
                    tracing::info!(%version, "the server asks for an upgrade: no more work until what runs ends");
                }
                None => tracing::info!("no upgrade is waited for any more"),
            }
            *upgrade = wanted;
        }
    }

    fn wanted_upgrade(&self) -> Option<String> {
        self.upgrade
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Asks root's helper for `version` and waits, without work, to be
    /// replaced by it. Returns when that did not happen.
    async fn ask_upgrade(&self, version: &str) {
        let paths = &self.agent.paths;
        if let Err(error) = upgrade::ask(paths, version) {
            tracing::warn!(%error, "cannot ask for the upgrade");
            // The next answer names it again.
            tokio::time::sleep(UPGRADE_TAKEN).await;
            return;
        }
        tracing::info!(%version, "asked for the upgrade");
        tokio::time::sleep(UPGRADE_TAKEN).await;
        if paths.upgrade_request().exists() {
            let _ = std::fs::remove_file(paths.upgrade_request());
            tracing::warn!(
                "nobody took the request for the upgrade (systemctl status \
                 paapeos-agent-upgrade.path): working on"
            );
            return;
        }
        tokio::time::sleep(UPGRADE_DONE).await;
        tracing::warn!(
            %version,
            "the upgrade did not happen (journalctl -u paapeos-agent-upgrade says why): working on"
        );
    }

    // ---------------------------------------------------------------- work

    async fn poll(self: Arc<Self>) {
        let mut backoff = Backoff::new(Duration::from_secs(1), Duration::from_secs(30));
        let mut answers_again = self.answers_again.subscribe();
        loop {
            // What comes after this, the wait after a failure waits for.
            answers_again.borrow_and_update();
            let Ok(permit) = self.slots.clone().acquire_owned().await else {
                return;
            };
            if self.ended().is_some() {
                return;
            }
            if let Some(version) = self.wanted_upgrade() {
                drop(permit);
                // Nothing else asks for work, so what is empty stays empty.
                if self.lock_held().is_empty() {
                    self.ask_upgrade(&version).await;
                    self.consider_upgrade(None);
                } else {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                continue;
            }
            let request = WorkRequest {
                incarnation: self.incarnation,
                wait_seconds: self.timing().poll_seconds,
            };
            // The server hands an attempt out after this request was sent.
            let asked = Instant::now();
            match self.agent.client.pool_work(&request).await {
                Ok(answer) => {
                    backoff.reset();
                    if let Some(dispatch) = answer.work {
                        self.take(dispatch, asked, permit);
                    }
                }
                Err(error) => {
                    self.on_error(&error);
                    if self.ended().is_some() {
                        return;
                    }
                    let wait = if error.refusal() == Some(PoolRefusalKind::Disabled) {
                        Duration::from_secs(30)
                    } else {
                        backoff.wait()
                    };
                    tracing::debug!(%error, ?wait, "asking for work failed");
                    // Or until a heartbeat finds the server answering again:
                    // a machine back from a partition is online for the
                    // scheduler, and work reserved for it must be fetched
                    // before the reservation lapses.
                    tokio::select! {
                        () = tokio::time::sleep(wait) => {}
                        _ = answers_again.changed() => {}
                    }
                }
            }
        }
    }

    /// Takes an attempt the server handed out in answer to a request sent
    /// at `asked`, unless it is not for this session or already held (a
    /// repeated dispatch starts nothing new).
    ///
    /// Until it starts, the attempt has a lease too: the server keeps a
    /// dispatched attempt while the heartbeats say the agent holds it, and
    /// gives it up otherwise, so preparing it (fetching its inputs) stops
    /// when that lease runs out. It is counted from `asked`, which is never
    /// later than when the server handed it out.
    fn take(self: &Arc<Self>, dispatch: Dispatch, asked: Instant, permit: OwnedSemaphorePermit) {
        let reference = dispatch.attempt;
        if reference.machine != self.machine || reference.incarnation != self.incarnation {
            tracing::warn!(attempt = %reference, "ignored an attempt for another machine or session");
            return;
        }
        let (sender, control) = watch::channel(Control {
            stop: None,
            lease: Some(Lease::after(
                asked,
                Duration::from_secs(self.timing().lease_seconds),
            )),
        });
        {
            let mut table = self.lock_held();
            if table.contains_key(&reference.key()) {
                return;
            }
            table.insert(
                reference.key(),
                Held {
                    reference,
                    name: dispatch.name.clone(),
                    phase: Phase::Preparing,
                    control: sender,
                    pid: None,
                },
            );
        }
        tracing::info!(attempt = %reference, task = %dispatch.name, "attempt received");
        let session = self.clone();
        tokio::spawn(async move {
            session.attempt(dispatch, control).await;
            drop(permit);
        });
    }

    // ------------------------------------------------------------- attempts

    async fn attempt(self: Arc<Self>, dispatch: Dispatch, control: watch::Receiver<Control>) {
        let reference = dispatch.attempt;
        let scratch = self.agent.paths.work_dir().join(format!(
            "{}-{}-{}",
            reference.task, reference.generation, reference.incarnation
        ));
        let step = self.prepare_and_run(&dispatch, &scratch, control).await;
        self.set_phase(reference.key(), Phase::Reporting);
        let step = match (step, &dispatch.artifacts) {
            (Some((Outcome::Succeeded { exit_code }, log)), Some(dir)) => {
                // A result that cannot be kept fails the attempt.
                match crate::artifacts::upload(&self.agent.client, reference, &scratch, dir).await {
                    Ok(sent) => {
                        tracing::info!(attempt = %reference, files = sent, "artifacts sent");
                        Some((Outcome::Succeeded { exit_code }, log))
                    }
                    Err(reason) => Some((Outcome::Failed { exit_code, reason }, log)),
                }
            }
            (step, _) => step,
        };
        if let Some((outcome, log)) = step {
            self.report(reference, outcome, log.as_ref()).await;
        }
        let _ = tokio::fs::remove_dir_all(&scratch).await;
        let _ = tokio::fs::remove_file(exec::env_file(&scratch)).await;
        let _ = tokio::fs::remove_dir_all(exec::vm_dir(&scratch)).await;
        self.lock_held().remove(&reference.key());
        self.write_status();
    }

    /// What an attempt stopped before it started comes to: a cancelled one
    /// is reported cancelled, one the agent gives up while stopping is
    /// refused (nothing ran), one the server no longer knows is forgotten.
    fn before_start(stop: Stop) -> Step {
        match stop {
            Stop::Cancel => Some((Outcome::Cancelled, None)),
            Stop::Shutdown => Some((
                Outcome::Refused {
                    kind: RefusalKind::RunnerUnavailable,
                    reason: "the agent stopped before running it".into(),
                },
                None,
            )),
            Stop::Fence | Stop::Forget => None,
        }
    }

    #[allow(clippy::too_many_lines)]
    async fn prepare_and_run(
        self: &Arc<Self>,
        dispatch: &Dispatch,
        scratch: &Path,
        mut control: watch::Receiver<Control>,
    ) -> Step {
        let refuse = |kind: RefusalKind, reason: String| {
            tracing::warn!(attempt = %dispatch.attempt, %reason, "attempt refused");
            Some((Outcome::Refused { kind, reason }, None))
        };
        let reference = dispatch.attempt;
        let key = reference.key();
        if let Some(stop) = control.borrow().stop_at(Instant::now()) {
            return Self::before_start(stop);
        }
        let Some(executor) = self.agent.executors.get(dispatch.runner).cloned() else {
            return refuse(
                RefusalKind::RunnerUnavailable,
                format!("this machine has no {} runner", dispatch.runner),
            );
        };
        if !dispatch.runner.runs(&dispatch.spec) {
            return refuse(
                RefusalKind::Unsupported,
                format!("the {} runner cannot run this spec", dispatch.runner),
            );
        }
        // Every limit with required isolation; no network whenever the task
        // must have none, whatever its isolation.
        let missing = executor
            .enforces()
            .missing(&dispatch.requirements.must_enforce());
        if !missing.is_empty() {
            let names: Vec<&str> = missing.iter().map(|limit| limit.slug()).collect();
            return refuse(
                RefusalKind::LimitUnavailable,
                format!(
                    "the {} runner cannot enforce {}, which this task requires",
                    dispatch.runner,
                    names.join(", ")
                ),
            );
        }
        if let Err(error) = std::fs::create_dir_all(scratch) {
            return refuse(
                RefusalKind::RunnerUnavailable,
                format!("cannot create the scratch directory: {error}"),
            );
        }
        let resolved = match self.agent.secrets.resolve(dispatch.spec.env()) {
            Ok(resolved) => resolved,
            Err(refusal) => return refuse(refusal.kind, refusal.reason),
        };
        let fetch = async {
            self.agent.inputs.place(&dispatch.inputs, scratch).await?;
            match &dispatch.spec {
                TaskSpec::VirtualMachine(vm) => {
                    self.agent.inputs.image(&vm.image, scratch).await.map(Some)
                }
                _ => Ok(None),
            }
        };
        let placed = tokio::select! {
            placed = fetch => placed,
            stop = exec::stopped(&mut control) => {
                if stop == Stop::Fence {
                    tracing::warn!(attempt = %reference, "its lease ran out while its inputs were fetched: given up");
                }
                return Self::before_start(stop);
            }
        };
        let image = match placed {
            Ok(image) => image,
            Err(refusal) => return refuse(refusal.kind, refusal.reason),
        };
        // The directory the task leaves its artifacts in is there when it
        // starts, as programs that write a file expect its directory to be.
        if let Some(dir) = &dispatch.artifacts {
            if let Err(refusal) = exec::directory_inside(scratch, dir) {
                return refuse(refusal.kind, refusal.reason);
            }
        }
        let job = Job {
            attempt: reference,
            spec: dispatch.spec.clone(),
            env: resolved.env,
            scratch: scratch.to_path_buf(),
            requirements: dispatch.requirements.clone(),
            gpus: dispatch.gpus.clone(),
            machine_gpus: self.agent.registration.gpus.clone(),
            image,
            artifacts: dispatch.artifacts.clone(),
        };
        // Making the disks of a virtual machine takes time.
        let preparing = tokio::task::spawn_blocking({
            let executor = executor.clone();
            move || executor.prepare(&job).map(|prepared| (job, prepared))
        });
        let (job, prepared) = match preparing.await {
            Ok(Ok(ready)) => ready,
            Ok(Err(refusal)) => return refuse(refusal.kind, refusal.reason),
            Err(error) => return refuse(RefusalKind::RunnerUnavailable, error.to_string()),
        };
        if let Some(stop) = control.borrow().stop_at(Instant::now()) {
            return Self::before_start(stop);
        }

        // Only an attempt the server accepted as started runs.
        let sent = Instant::now();
        let lease_seconds = match self.start(reference).await {
            Started::Run(seconds) => seconds,
            Started::Refused(reason) => return refuse(RefusalKind::RunnerUnavailable, reason),
            Started::Forget => return None,
        };
        {
            let table = self.lock_held();
            let held = table.get(&key)?;
            held.control.send_modify(|control| {
                control.lease = Some(Lease::after(sent, Duration::from_secs(lease_seconds)));
            });
        }
        self.set_phase(key, Phase::Running);
        tracing::info!(attempt = %reference, "started");

        let mut hidden = resolved.hidden;
        hidden.extend(self.agent.hidden.iter().cloned());
        let log: SharedLog = Arc::new(Mutex::new(LogBuffer::new(
            hidden,
            self.agent.log_buffer_bytes,
        )));
        let (done, finished) = watch::channel(false);
        let shipper = tokio::spawn(self.clone().ship_while_running(
            reference,
            log.clone(),
            finished,
        ));
        let timeout = Duration::from_secs(dispatch.requirements.timeout_seconds.max(1));
        let session = self.clone();
        let ended = exec::supervise(
            &prepared,
            control,
            log.clone(),
            timeout,
            self.agent.grace,
            move |pid| {
                if let Some(held) = session.lock_held().get_mut(&key) {
                    held.pid = pid;
                }
            },
        )
        .await;
        if let Some(held) = self.lock_held().get_mut(&key) {
            held.pid = None;
        }
        let finishing = tokio::task::spawn_blocking({
            let log = log.clone();
            move || executor.finish(&job, &prepared, ended, &log)
        });
        let ended = finishing
            .await
            .unwrap_or_else(|error| Ended::Lost(error.to_string()));
        let _ = done.send(true);
        let _ = shipper.await;
        tracing::info!(attempt = %reference, ?ended, "ended");
        Self::after_supervision(ended, log)
    }

    /// What a supervised attempt comes to, by how it `ended`, with its
    /// output. Something that may have run is never reported refused.
    fn after_supervision(ended: Ended, log: SharedLog) -> Step {
        let outcome = match ended {
            Ended::Exited {
                success: true,
                code,
                ..
            } => Outcome::Succeeded { exit_code: code },
            Ended::Exited { code, signal, .. } => Outcome::Failed {
                exit_code: code,
                reason: match (code, signal) {
                    (Some(code), _) => format!("exited with code {code}"),
                    (None, Some(signal)) => format!("killed by signal {signal}"),
                    (None, None) => "exited with an error".into(),
                },
            },
            Ended::Broken(reason) => {
                logs::note(&log, &reason);
                Outcome::Failed {
                    exit_code: None,
                    reason,
                }
            }
            Ended::TimedOut(limit) => {
                let reason = format!("ran out of time after {} s: killed", limit.as_secs());
                logs::note(&log, &reason);
                Outcome::Failed {
                    exit_code: None,
                    reason,
                }
            }
            Ended::Stopped(Stop::Cancel) => {
                logs::note(&log, "cancelled: stopped");
                Outcome::Cancelled
            }
            Ended::Stopped(Stop::Fence) => {
                let reason = "its lease ran out before the agent could renew it: killed";
                logs::note(&log, reason);
                Outcome::Fenced {
                    reason: reason.into(),
                }
            }
            Ended::Stopped(Stop::Shutdown) => {
                let reason = "the agent was stopped while it ran: killed";
                logs::note(&log, reason);
                Outcome::Fenced {
                    reason: reason.into(),
                }
            }
            Ended::Stopped(Stop::Forget) => return None,
            Ended::StoppedBeforeStart(stop) => return Self::before_start(stop),
            Ended::NotStarted(reason) => Outcome::Refused {
                kind: RefusalKind::RunnerUnavailable,
                reason,
            },
            Ended::Lost(error) => {
                let reason = format!(
                    "the agent lost track of the process after it started ({error}): \
                     killed, what it did is not known"
                );
                logs::note(&log, &reason);
                Outcome::Fenced { reason }
            }
        };
        Some((outcome, Some(log)))
    }

    /// Asks the server to start `reference`, again while it cannot be
    /// reached or answers with a conflict (for at most a minute: an attempt
    /// not started by then is given up by the server).
    async fn start(&self, reference: AttemptRef) -> Started {
        let mut backoff = Backoff::new(Duration::from_millis(500), Duration::from_secs(5));
        let give_up = Instant::now() + Duration::from_secs(60);
        loop {
            match self
                .agent
                .client
                .pool_start(&StartRequest { attempt: reference })
                .await
            {
                Ok(answer) if answer.run => return Started::Run(answer.lease_seconds),
                Ok(_) => {
                    tracing::info!(attempt = %reference, "cancelled before it started");
                    return Started::Forget;
                }
                Err(error) => {
                    self.on_error(&error);
                    match error.refusal() {
                        // The server may have accepted a start whose
                        // answer was lost: say plainly that nothing ran.
                        Some(PoolRefusalKind::State) => {
                            return Started::Refused(format!(
                                "the server did not confirm the start ({error}); nothing ran"
                            ))
                        }
                        Some(kind) if !kind.is_transient() => {
                            tracing::warn!(attempt = %reference, %error, "start refused");
                            return Started::Forget;
                        }
                        // Unreachable, or a conflict: asked again.
                        _ if self.ended().is_some() || Instant::now() > give_up => {
                            return Started::Forget
                        }
                        _ => tokio::time::sleep(backoff.wait()).await,
                    }
                }
            }
        }
    }

    /// Sends the attempt's output every second while it runs.
    async fn ship_while_running(
        self: Arc<Self>,
        reference: AttemptRef,
        log: SharedLog,
        mut finished: watch::Receiver<bool>,
    ) {
        loop {
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(1)) => {}
                _ = finished.changed() => return,
            }
            if self.ship(reference, &log).await == Shipped::NotCurrent {
                return;
            }
        }
    }

    /// Sends what is left of the output, a few tries at most. Returns
    /// whether some of it is still waiting.
    async fn ship_all(&self, reference: AttemptRef, log: &SharedLog) -> bool {
        let mut failures = 0;
        for _ in 0..64 {
            match self.ship(reference, log).await {
                Shipped::Empty | Shipped::NotCurrent => return false,
                Shipped::Sent => {}
                Shipped::Failed => {
                    failures += 1;
                    if failures >= 3 || self.ended().is_some() {
                        return true;
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
        false
    }

    async fn ship(&self, reference: AttemptRef, log: &SharedLog) -> Shipped {
        let pieces = log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some(last) = pieces.last().map(|piece| piece.seq) else {
            return Shipped::Empty;
        };
        let request = LogsRequest {
            attempt: reference,
            pieces,
        };
        let ack = |log: &SharedLog| {
            log.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .ack(last);
        };
        match self.agent.client.pool_logs(&request).await {
            Ok(_) => {
                ack(log);
                Shipped::Sent
            }
            Err(error) => {
                self.on_error(&error);
                match error.refusal() {
                    Some(PoolRefusalKind::NotCurrent | PoolRefusalKind::NotFound) => {
                        tracing::warn!(attempt = %reference, "the server no longer takes this attempt: killed and forgotten");
                        self.stop(reference.key(), Some(&reference), Stop::Forget);
                        Shipped::NotCurrent
                    }
                    Some(PoolRefusalKind::Invalid) => {
                        // Never sent again as it is: dropped.
                        ack(log);
                        Shipped::Failed
                    }
                    _ => Shipped::Failed,
                }
            }
        }
    }

    /// Sends the rest of the attempt's output, then how it ended, again
    /// until the server answers or refuses it for good: output that could
    /// not be sent (the server unreachable, which is often why an attempt
    /// was fenced) goes before every new try of the report.
    ///
    /// A report behind which output still waits is not sent: the server may
    /// come back at that very moment, take it, and the output would be lost.
    /// Only when the server answers heartbeats and still does not take the
    /// output, [`OUTPUT_ROUNDS`] times, does the report go without it.
    async fn report(&self, reference: AttemptRef, outcome: Outcome, log: Option<&SharedLog>) {
        let mut backoff = Backoff::new(Duration::from_secs(1), Duration::from_secs(30));
        let request = ReportRequest {
            attempt: reference,
            outcome,
        };
        let mut answers_again = self.answers_again.subscribe();
        let mut rounds = 0;
        loop {
            // What comes after this, the next try waits for.
            answers_again.borrow_and_update();
            // A later session cannot report for this one: an attempt that
            // ended as the server said so (its lease ran out while the
            // refusal was on its way) is forgotten, not reported.
            if self.replaced() {
                tracing::info!(attempt = %reference, "the session was replaced: not reported");
                return;
            }
            let waiting = match log {
                Some(log) => self.ship_all(reference, log).await,
                None => false,
            };
            if self.replaced() {
                tracing::info!(attempt = %reference, "the session was replaced: not reported");
                return;
            }
            if waiting && self.connected() {
                rounds += 1;
            }
            // A session that ends (the agent stops) tells what it can.
            if waiting && rounds < OUTPUT_ROUNDS && self.ended().is_none() {
                tracing::debug!(attempt = %reference, "its output waits: not reported yet");
            } else {
                match self.agent.client.pool_report(&request).await {
                    Ok(answer) => {
                        tracing::info!(attempt = %reference, task = ?answer.task, "reported");
                        return;
                    }
                    Err(error) => {
                        self.on_error(&error);
                        // A conflict is asked again, as an unreachable server.
                        if error.refusal().is_some_and(|kind| !kind.is_transient()) {
                            tracing::warn!(attempt = %reference, %error, "report refused: forgotten");
                            return;
                        }
                        tracing::debug!(attempt = %reference, %error, "report not delivered yet");
                    }
                }
            }
            if self.replaced() {
                return;
            }
            // Tried again after a while, or as soon as a heartbeat finds
            // the server answering again, so that what ended during a
            // partition reaches it when the partition heals.
            tokio::select! {
                () = tokio::time::sleep(backoff.wait()) => {}
                _ = answers_again.changed() => {}
            }
        }
    }
}

/// What the server said to a start.
enum Started {
    /// Run it; the lease lasts this many seconds from the request.
    Run(u64),
    /// Report it refused, for this reason: nothing ran.
    Refused(String),
    /// Forget it: cancelled, or no longer current.
    Forget,
}

/// What sending output came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shipped {
    Empty,
    Sent,
    Failed,
    NotCurrent,
}

#[cfg(test)]
mod tests;
