//! The machine pool's use cases (ADR 9 and ADR 10): enrolment, the agent's
//! protocol, the operator's actions, what viewers read, and the scheduler's
//! loop.
//!
//! [`Pool`] composes the ports of the kernel: the pool's store
//! ([`PoolStore`]), the audit log ([`AuditLog`]) and a [`Clock`]. Every
//! decision is made by the pure functions of [`paapeos_core::pool`] (the
//! scheduler, the lifecycle of tasks and attempts); this module reads what
//! they need, writes what they return in one compare-and-swap transaction,
//! and reads again when someone else wrote first.
//!
//! - **Operators** create enrolment tokens, submit, cancel and retry tasks,
//!   and drain, label and remove machines. Every one of these is audited:
//!   a refusal once, an action as `requested` before anything changes and
//!   then its result (ADR 4).
//! - **Viewers** read machines, tasks, attempts and output; tasks are always
//!   [redacted](paapeos_core::pool::Task::redacted).
//! - **Machines** join with a single-use token, open a session (a new
//!   incarnation) every time their agent starts, send heartbeats, ask for
//!   work, start, log and report **only their own, current** attempts. A
//!   call about any other attempt is refused and audited.
//! - **The scheduler** ([`Pool::tick`]) lets time act on attempts (a lease
//!   that expired makes an attempt uncertain, never failed), then places the
//!   queue with [`plan`](paapeos_core::pool::plan) and reserves each
//!   placement atomically.
//! - **The server's own runner** ([`Pool::sync_runner`]), when the
//!   composition root gives one ([`Pool::with_runner`]): the attempts placed
//!   on the nodes of a container cluster are started, followed and
//!   reconciled by the server, and the nodes are kept in the pool.
//!
//! The pool is off unless the composition root builds a [`Pool`]; it is
//! only built for `[pool] enabled = true`, which needs sign-in by token.

mod artifacts;
mod attempts;
mod bundles;
mod cluster;
#[cfg(test)]
mod cluster_tests;
pub mod install;
mod machines;
mod maintenance;
mod packages;
mod scheduler;
mod secret;
mod tasks;
#[cfg(test)]
mod tests;

pub use cluster::{
    RunnerOptions, RunnerReport, CLUSTER_LABEL_PREFIX, RUNNER_ACTOR, SERVER_INCARNATION,
};
pub use scheduler::TickReport;
pub use secret::{hash_secret, CREDENTIAL_PREFIX, ENROLMENT_PREFIX};
pub use tasks::{LOGS_PAGE_MAX, TASKS_PAGE_MAX};

use paapeos_core::api::pool::{AgentTiming, PoolRefusal, PoolRefusalKind};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal};
use paapeos_core::pool::{
    Attempt, AttemptKey, Changes, EnrolmentError, Machine, MachineId, PoolSettings, StoreError,
    Task, TaskId, Verdict,
};
use paapeos_core::ports::{AuditLog, Clock, PoolStore, ProviderError};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

/// How many times a change is decided again after another writer changed
/// the same records first.
const RETRIES: usize = 5;
/// Longest target text written to the audit log.
const TARGET_LIMIT: usize = 300;
/// The most tasks whose scheduler verdicts are remembered for the API.
const WHY_LIMIT: usize = 2048;

/// Audit names of the pool's actions.
pub mod actions {
    /// An operator created an enrolment token.
    pub const ENROLMENT: &str = "pool.enrolment.create";
    /// A machine joined with an enrolment token.
    pub const JOIN: &str = "pool.join";
    /// A machine's agent started and opened a session.
    pub const SESSION: &str = "pool.session";
    /// A heartbeat named attempts the agent must kill and forget.
    pub const FENCE: &str = "pool.attempt.fence";
    /// An operator drained a machine, or let it take work again.
    pub const DRAIN: &str = "pool.machine.drain";
    /// An operator replaced a machine's labels.
    pub const LABELS: &str = "pool.machine.labels";
    /// An operator removed a machine.
    pub const REMOVE: &str = "pool.machine.remove";
    /// An operator submitted a task.
    pub const SUBMIT: &str = "pool.task.submit";
    /// An operator cancelled a task.
    pub const CANCEL: &str = "pool.task.cancel";
    /// An operator let a task whose attempt is uncertain run again.
    pub const RETRY: &str = "pool.task.retry";
    /// The scheduler committed a machine's capacity to an attempt.
    pub const RESERVE: &str = "pool.attempt.reserve";
    /// Time moved an attempt: abandoned, uncertain or expired.
    pub const EXPIRE: &str = "pool.attempt.expire";
    /// A machine asked to start an attempt.
    pub const START: &str = "pool.attempt.start";
    /// A machine sent output of an attempt.
    pub const LOGS: &str = "pool.attempt.logs";
    /// A machine sent a piece of an attempt's artifact (ADR 29).
    pub const ARTIFACTS: &str = "pool.attempt.artifacts";
    /// An operator uploaded an input bundle.
    pub const BUNDLE_PUT: &str = "pool.bundle.put";
    /// An operator removed an input bundle.
    pub const BUNDLE_REMOVE: &str = "pool.bundle.remove";
    /// The server removed an input bundle nobody used any more.
    pub const BUNDLE_PRUNE: &str = "pool.bundle.prune";
    /// A machine asked for an input bundle none of its attempts names.
    pub const BUNDLES: &str = "pool.attempt.bundles";
    /// A machine reported how an attempt ended.
    pub const REPORT: &str = "pool.attempt.report";
    /// The server started again and moved the deadlines of the attempts in
    /// progress.
    pub const RECOVER: &str = "pool.recover";
    /// The server's runner stopped an attempt it runs: not current,
    /// cancelled, uncertain, waiting too long, or ended.
    pub const STOP: &str = "pool.attempt.stop";
    /// A node of the server's runner joined the pool as a machine, or a
    /// machine's node started or stopped running attempts for it.
    pub const DISCOVER: &str = "pool.machine.discover";
}

/// The actor the audit log names for what the scheduler decides alone.
pub const SCHEDULER: &str = "scheduler";

/// What [`Pool::dry_run_submit`] found: the machine the scheduler would
/// choose now, or why the task would wait.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SubmitPlan {
    /// The machine, when the task would be placed now.
    pub machine: Option<paapeos_core::pool::MachineId>,
    /// Why, in a sentence.
    pub reason: String,
    /// What the scheduler thought of every machine.
    pub verdicts: Vec<paapeos_core::pool::Verdict>,
}

/// Why a call of the pool did not do what it asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PoolError {
    /// Refused, with a word a client can act on. Nothing was changed, unless
    /// the refusal says the records changed meanwhile.
    Refused(PoolRefusal),
    /// The store or the audit log could not be used. When the request
    /// itself could not be recorded, nothing was done.
    Unavailable(String),
}

impl PoolError {
    /// The refusal's kind, `None` when the pool is unavailable.
    #[must_use]
    pub fn kind(&self) -> Option<PoolRefusalKind> {
        match self {
            PoolError::Refused(refusal) => Some(refusal.kind),
            PoolError::Unavailable(_) => None,
        }
    }
}

impl std::fmt::Display for PoolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PoolError::Refused(refusal) => f.write_str(&refusal.message),
            PoolError::Unavailable(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for PoolError {}

/// A refusal of `kind`, with a sentence for people.
pub(crate) fn refused(kind: PoolRefusalKind, message: impl Into<String>) -> PoolError {
    PoolError::Refused(PoolRefusal {
        kind,
        message: message.into(),
    })
}

fn conflict() -> PoolError {
    refused(
        PoolRefusalKind::Conflict,
        "the records kept changing while this call was decided; ask again",
    )
}

fn provider(error: ProviderError) -> PoolError {
    PoolError::Unavailable(format!("the pool's store cannot be used: {error}"))
}

fn store_error(error: StoreError) -> PoolError {
    match error {
        StoreError::Conflict(message) => refused(PoolRefusalKind::Conflict, message),
        // Only a usable token gets this far: saying why helps its holder.
        StoreError::Enrolment(EnrolmentError::ForAnotherMachine) => refused(
            PoolRefusalKind::Enrolment,
            "the enrolment token was made to enrol another machine again",
        ),
        StoreError::IdentityTaken(id) => refused(
            PoolRefusalKind::Enrolment,
            format!(
                "machine {id} already has this physical identity: join again from the \
                 directory it joined from (its credential is the proof), with a token \
                 made for it (`paapeos pool enroll --machine {id}`), or after removing it"
            ),
        ),
        StoreError::Enrolment(_) => refused(
            PoolRefusalKind::Enrolment,
            "the enrolment token is unknown, used or expired",
        ),
        StoreError::NameTaken(name) => refused(
            PoolRefusalKind::Invalid,
            format!("a machine named \"{name}\" is already in the pool"),
        ),
        StoreError::NotFound(what) => {
            refused(PoolRefusalKind::NotFound, format!("{what} does not exist"))
        }
        StoreError::Store(error) => provider(error),
        other => PoolError::Unavailable(other.to_string()),
    }
}

/// `text` cut to `max` bytes on a character boundary, with control
/// characters replaced: what the audit log may hold of text a caller sent.
fn printable(text: &str, max: usize) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if clean.len() <= max {
        return clean;
    }
    let mut end = max;
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    clean[..end].to_string()
}

/// A machine that proved who it is with its credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineCaller {
    /// The machine.
    pub id: MachineId,
    /// What the audit log names it: `machine:<name>`.
    pub actor: String,
}

/// The pool's use cases, over its store, the audit log and a clock.
///
/// Built once by the composition root when `[pool] enabled = true`, shared
/// by the web layer and the scheduler's loop.
///
/// # Examples
///
/// ```
/// use paapeos_app::pool::Pool;
/// use paapeos_core::pool::PoolSettings;
/// use paapeos_core::ports::ManualClock;
/// use paapeos_store::MemoryStore;
/// use std::sync::Arc;
///
/// let store = Arc::new(MemoryStore::default());
/// let pool = Pool::new(store.clone(), store, Arc::new(ManualClock::new(1_000)), PoolSettings::default());
/// let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
/// let machines = runtime.block_on(pool.machines()).unwrap();
/// assert!(machines.enabled && machines.machines.is_empty());
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct Pool {
    store: Arc<dyn PoolStore>,
    audit: Arc<dyn AuditLog>,
    clock: Arc<dyn Clock>,
    settings: PoolSettings,
    /// When this server started: a machine takes new work only once it
    /// reported after this moment, so the server knows what it runs.
    reconciled_since: u64,
    /// Wakes the agents waiting for work when the scheduler placed some.
    work_ready: Notify,
    /// Asks the scheduler's loop for a pass now.
    schedule_wanted: Notify,
    /// What the scheduler last thought of every machine, per task.
    why: Mutex<BTreeMap<TaskId, Vec<Verdict>>>,
    /// The executor on the server's side, when there is one.
    cluster: Option<cluster::Cluster>,
    /// Joins refused before a token was proven, counted for the audit log.
    refused_joins: Mutex<machines::RefusedJoins>,
    /// Where attempts' artifacts are kept (ADR 29); none refuses them.
    artifacts: Option<Arc<dyn paapeos_core::pool::ArtifactStore>>,
    /// Where input bundles are kept; none takes and serves none.
    bundles: Option<Arc<dyn paapeos_core::pool::BundleStore>>,
    /// When bundles were last looked at for removal.
    bundles_pruned: Mutex<Option<u64>>,
    /// Where machines' package reports are kept (ADR 34); none drops them.
    packages: Option<Arc<dyn paapeos_core::ports::StateStore>>,
    /// The one-line installers (ADR 43), when they are on.
    installers: Option<Arc<install::Installers>>,
    /// When each machine was first asked to upgrade (`[pool.upgrade]`).
    /// In memory: a restart of the server begins again.
    upgrades: Mutex<BTreeMap<MachineId, u64>>,
    /// The security updates asked of machines now (ADR 56), as the state
    /// store has them.
    maintenance: tokio::sync::Mutex<BTreeMap<MachineId, maintenance::Maintenance>>,
    /// What gives the machines their turns to measure the network (ADR 94).
    detector: Option<Arc<crate::detect::Detector>>,
}

impl Pool {
    /// The pool over `store`, recording every action in `audit`, telling
    /// the time with `clock`, under the operator's `settings` (which the
    /// configuration already checked). Its reconciliation starts now: no
    /// machine takes new work until it reported again.
    pub fn new(
        store: Arc<dyn PoolStore>,
        audit: Arc<dyn AuditLog>,
        clock: Arc<dyn Clock>,
        settings: PoolSettings,
    ) -> Pool {
        let reconciled_since = clock.now_unix();
        Pool {
            store,
            audit,
            clock,
            settings,
            reconciled_since,
            work_ready: Notify::new(),
            schedule_wanted: Notify::new(),
            why: Mutex::new(BTreeMap::new()),
            cluster: None,
            refused_joins: Mutex::new(machines::RefusedJoins::default()),
            artifacts: None,
            bundles: None,
            bundles_pruned: Mutex::new(None),
            packages: None,
            installers: None,
            upgrades: Mutex::new(BTreeMap::new()),
            maintenance: tokio::sync::Mutex::default(),
            detector: None,
        }
    }

    /// The pool, whose machines measure the network for `detector`.
    #[must_use]
    pub fn with_detector(mut self, detector: Arc<crate::detect::Detector>) -> Pool {
        self.detector = Some(detector);
        self
    }

    /// The pool, serving the one-line installers from `installers`.
    #[must_use]
    pub fn with_installers(mut self, installers: Arc<install::Installers>) -> Pool {
        self.installers = Some(installers);
        self
    }

    /// The one-line installers, when they are on.
    #[must_use]
    pub fn installers(&self) -> Option<&install::Installers> {
        self.installers.as_deref()
    }

    /// The operator's settings the pool runs with.
    #[must_use]
    pub fn settings(&self) -> &PoolSettings {
        &self.settings
    }

    /// The clocks an agent follows.
    #[must_use]
    pub fn agent_timing(&self) -> AgentTiming {
        AgentTiming::from(&self.settings.timing)
    }

    fn now(&self) -> u64 {
        self.clock.now_unix()
    }

    /// The machine whose credential is `credential`, when it is one. Only
    /// a credential with [`CREDENTIAL_PREFIX`] is looked up.
    ///
    /// # Errors
    ///
    /// [`PoolError::Unavailable`] when the store cannot be read: the caller
    /// must not take that for a revoked credential.
    pub async fn authenticate(&self, credential: &str) -> Result<Option<MachineCaller>, PoolError> {
        let credential = credential.trim();
        if !credential.starts_with(CREDENTIAL_PREFIX) {
            return Ok(None);
        }
        let Some(id) = self
            .store
            .authenticate(&hash_secret(credential))
            .await
            .map_err(provider)?
        else {
            return Ok(None);
        };
        Ok(self
            .store
            .machine(id)
            .await
            .map_err(provider)?
            .map(|machine| MachineCaller {
                id: machine.id,
                actor: machine.actor(),
            }))
    }

    /// Waits until the scheduler should make a pass: `period` has passed,
    /// or something happened that may place a task (a submit, a report, a
    /// machine that came back). What the scheduler's loop waits on.
    pub async fn idle(&self, period: Duration) {
        let _ = tokio::time::timeout(period, self.schedule_wanted.notified()).await;
    }

    /// Asks the scheduler's loop for a pass soon.
    fn wants_schedule(&self) {
        self.schedule_wanted.notify_one();
    }

    // ------------------------------------------------------------- audit

    async fn record(
        &self,
        actor: &str,
        action: &str,
        target: &str,
        outcome: AuditOutcome,
    ) -> Result<(), PoolError> {
        let event = AuditEvent {
            id: String::new(),
            via: None,
            reason: None,
            at: time::rfc3339(self.now()),
            actor: printable(actor, TARGET_LIMIT),
            action: action.to_string(),
            target: printable(target, TARGET_LIMIT),
            outcome,
            operation: None,
        };
        self.audit.record(event).await.map_err(|error| {
            PoolError::Unavailable(format!("the audit log cannot be written: {error}"))
        })
    }

    /// Records a refusal and returns it, or the audit log's failure.
    async fn refuse(&self, actor: &str, action: &str, target: &str, error: PoolError) -> PoolError {
        let outcome = AuditOutcome::Refused(error.to_string());
        match self.record(actor, action, target, outcome).await {
            Ok(()) => error,
            Err(unrecorded) => unrecorded,
        }
    }

    /// Checks that `actor` is an operator, recording the refusal when not.
    async fn operator(
        &self,
        actor: &Principal,
        action: &str,
        target: &str,
        what: &str,
    ) -> Result<(), PoolError> {
        if actor.role.may_act() {
            return Ok(());
        }
        let error = refused(
            PoolRefusalKind::Policy,
            format!("only an operator may {what}"),
        );
        Err(self.refuse(&actor.name, action, target, error).await)
    }

    // ------------------------------------------------------------- reads

    async fn known_machine(&self, id: MachineId) -> Result<Machine, PoolError> {
        self.store
            .machine(id)
            .await
            .map_err(provider)?
            .ok_or_else(|| {
                refused(
                    PoolRefusalKind::NotFound,
                    format!("machine {id} is not in the pool"),
                )
            })
    }

    async fn known_task(&self, id: TaskId) -> Result<Task, PoolError> {
        self.store.task(id).await.map_err(provider)?.ok_or_else(|| {
            refused(
                PoolRefusalKind::NotFound,
                format!("task {id} does not exist"),
            )
        })
    }

    /// A task and one of its attempts, when both exist.
    async fn task_and_attempt(
        &self,
        key: AttemptKey,
    ) -> Result<Option<(Task, Attempt)>, PoolError> {
        let Some(task) = self.store.task(key.task).await.map_err(provider)? else {
            return Ok(None);
        };
        let attempt = self
            .store
            .attempts(key.task)
            .await
            .map_err(provider)?
            .into_iter()
            .find(|attempt| attempt.generation == key.generation);
        Ok(attempt.map(|attempt| (task, attempt)))
    }

    /// The current attempt of `task`, when it has one.
    async fn current_attempt(&self, task: &Task) -> Result<Option<Attempt>, PoolError> {
        let Some(generation) = task.current else {
            return Ok(None);
        };
        Ok(self
            .store
            .attempts(task.id)
            .await
            .map_err(provider)?
            .into_iter()
            .find(|attempt| attempt.generation == generation))
    }

    /// Every attempt that is not final on `machine`, each with its task.
    async fn attempts_on(&self, machine: MachineId) -> Result<Vec<(Task, Attempt)>, PoolError> {
        let mut found = Vec::new();
        for attempt in self.store.active_attempts().await.map_err(provider)? {
            if attempt.machine != machine {
                continue;
            }
            if let Some(task) = self.store.task(attempt.task).await.map_err(provider)? {
                found.push((task, attempt));
            }
        }
        found.sort_by_key(|(_, attempt)| attempt.key());
        Ok(found)
    }

    /// Applies `change` to the attempt `key` and its task, and writes what
    /// it returns in one transaction; on a conflict, reads both again and
    /// asks `change` again. `None` when there is nothing to change.
    async fn change_attempt<F>(
        &self,
        key: AttemptKey,
        change: F,
    ) -> Result<Option<(Task, Attempt)>, PoolError>
    where
        F: Fn(&Task, &Attempt) -> Option<(Task, Attempt)>,
    {
        for _ in 0..RETRIES {
            let Some((task, attempt)) = self.task_and_attempt(key).await? else {
                return Ok(None);
            };
            let Some((next_task, next_attempt)) = change(&task, &attempt) else {
                return Ok(None);
            };
            match self
                .store
                .commit(attempt_changes(&task, &next_task, next_attempt.clone()))
                .await
            {
                Ok(()) => return Ok(Some((next_task, next_attempt))),
                Err(StoreError::Conflict(_)) => continue,
                Err(error) => return Err(store_error(error)),
            }
        }
        Err(conflict())
    }

    fn remember_why(&self, task: TaskId, verdicts: Vec<Verdict>) {
        let mut why = self
            .why
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        why.insert(task, verdicts);
        while why.len() > WHY_LIMIT {
            if why.pop_first().is_none() {
                break;
            }
        }
    }

    fn why_of(&self, task: TaskId) -> Vec<Verdict> {
        self.why
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&task)
            .cloned()
            .unwrap_or_default()
    }
}

/// The changes that write `next_attempt` and, when it moved, `next_task`
/// (which was at `task`'s version).
fn attempt_changes(task: &Task, next_task: &Task, next_attempt: Attempt) -> Changes {
    let changes = Changes::new().attempt(next_attempt);
    if next_task.version == task.version {
        changes
    } else {
        changes.task(next_task.clone(), task.version)
    }
}
