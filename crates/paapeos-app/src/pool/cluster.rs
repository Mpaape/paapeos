//! The executor on the server's side (ADR 9, "The orchestrator is a
//! means"): attempts placed on machines whose runner is a [`TaskRunner`]
//! of the server (the nodes of a container cluster) are started, followed
//! and reconciled here, and the runner's nodes are kept in the pool as
//! machines. The same rules hold as for an agent:
//!
//! - An attempt the server runs is given [`SERVER_INCARNATION`] when it is
//!   handed to the runner, so an agent on the same host (one machine of
//!   the pool, when its node and its agent share a physical identity) never
//!   fetches it, renews it, or loses it when it starts again.
//! - It is marked running **before** the runner is asked, in one
//!   transaction with its task: whatever the runner may have started is
//!   never taken for an attempt that never ran. Only a start the runner
//!   refuses (it then guarantees nothing runs) ends it as refused, and the
//!   task goes back to the queue.
//! - Its lease is renewed only while the runner lists it **and** its node
//!   was reported ready: a node that stops answering is a machine that
//!   stops sending heartbeats.
//! - A listed attempt that is not current, cancelled, uncertain, or waiting
//!   to run too long is stopped, and it ends only once the runner no
//!   longer lists it: a reservation is never released while its attempt
//!   may run. What the runner says ended is recorded as it says.
//! - A pass reconciles before it hands out anything, and the composition
//!   root makes one before the scheduler's first, so after a restart what
//!   runs in the cluster is known before anything is placed again.

use super::attempts::fitting_runner;
use super::{actions, provider, store_error, Pool, PoolError, RETRIES};
use paapeos_core::model::AuditOutcome;
use paapeos_core::pool::lifecycle::{self, Start};
use paapeos_core::pool::{
    limits, redact, Attempt, AttemptKey, AttemptRef, AttemptState, Changes, Gpu, Holding, LogChunk,
    LogCursor, Machine, MachineId, Origin, Outcome, RefusalKind, Registration, RunnerKind, Sample,
    StoreError, Task, TaskId, Write,
};
use paapeos_core::ports::{ProviderError, RunnerNode, RunnerState, TaskRunner};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

/// The incarnation of every attempt the server runs itself. Agents start at
/// incarnation 1, so no agent can name it.
pub const SERVER_INCARNATION: u64 = 0;

/// The actor the audit log names for what the server's runner does.
pub const RUNNER_ACTOR: &str = "runner:cluster";

/// Labels under this prefix describe the cluster node a machine is (its
/// node's name, which the runner pins attempts to) and are written by the
/// server's runner only: an agent that announces one is refused, so they
/// can be trusted to come from the cluster, and a task may not ask for one.
pub use paapeos_core::pool::CLUSTER_LABEL_PREFIX;

/// Machines of the runner's nodes are numbered from here, far from the
/// numbers the store gives machines that join.
const CLUSTER_MACHINE_IDS: u64 = 1_000_000_000;

/// Chunks read at once when looking for where an attempt's stored output
/// ends.
const LOG_PAGE: usize = 500;

/// How the server's runner is driven.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunnerOptions {
    /// How long an attempt may wait to run (pending) before it is stopped.
    pub pending_seconds: u64,
}

/// What one pass of the server's runner did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunnerReport {
    /// Attempts handed to the runner.
    pub started: usize,
    /// Attempts the runner refused to start.
    pub refused: usize,
    /// Leases renewed.
    pub renewed: usize,
    /// Attempts that ended.
    pub finished: usize,
    /// Attempts the runner was asked to stop.
    pub stopped: usize,
    /// Nodes the runner reported ready.
    pub nodes: usize,
    /// Machines added to the pool for a node.
    pub joined: usize,
}

/// The server's runner and what it remembers between passes.
pub(super) struct Cluster {
    runner: Arc<dyn TaskRunner>,
    options: RunnerOptions,
    memory: tokio::sync::Mutex<Memory>,
}

#[derive(Debug, Default)]
struct Memory {
    /// Since when each listed attempt has waited to run.
    pending_since: BTreeMap<AttemptKey, u64>,
    /// The attempts asked to stop, and why.
    stopping: BTreeMap<AttemptKey, String>,
    /// How far each attempt's output was read.
    cursors: BTreeMap<AttemptKey, u64>,
    /// The machines whose node the last pass reported ready.
    ready: BTreeSet<MachineId>,
}

fn runner_error(error: &ProviderError) -> PoolError {
    PoolError::Unavailable(format!("the cluster runner cannot be used: {error}"))
}

/// The GPUs a node `offered` (the devices pods outside the pool leave it,
/// numbered from 0 per resource), renumbered so that the ids its attempts
/// hold (`held`, described in `had`) stay: per resource, the held ones,
/// then the lowest offered ids not held, as many in all as were offered;
/// only the held ones when other pods took the rest.
pub(super) fn keep_held_gpus(offered: &[Gpu], had: &[Gpu], held: &BTreeSet<String>) -> Vec<Gpu> {
    let resource = |gpu: &Gpu| {
        gpu.id
            .rsplit_once('-')
            .map_or(gpu.id.clone(), |(resource, _)| resource.to_string())
    };
    let kept: Vec<&Gpu> = had.iter().filter(|gpu| held.contains(&gpu.id)).collect();
    let resources: BTreeSet<String> = offered
        .iter()
        .chain(kept.iter().copied())
        .map(resource)
        .collect();
    let mut gpus = Vec::new();
    for of in resources {
        let wanted = offered.iter().filter(|gpu| resource(gpu) == of).count();
        let mine: Vec<Gpu> = kept
            .iter()
            .filter(|gpu| resource(gpu) == of)
            .map(|gpu| (*gpu).clone())
            .collect();
        let free = offered
            .iter()
            .filter(|gpu| resource(gpu) == of && !held.contains(&gpu.id))
            .take(wanted.saturating_sub(mine.len()))
            .cloned();
        gpus.extend(mine);
        gpus.extend(free);
    }
    gpus.truncate(limits::GPUS_MAX);
    gpus
}

/// `name`, or the first of `name-node`, `name-node-2`... that no machine
/// in `machines` has: a node whose name another host took joins under a
/// name of its own (cut to the most a name may have).
pub(super) fn free_name(name: &str, machines: &[Machine]) -> String {
    let taken = |candidate: &str| machines.iter().any(|machine| machine.name == candidate);
    if !taken(name) {
        return name.to_string();
    }
    (1..)
        .map(|n| {
            let suffix = if n == 1 {
                "-node".to_string()
            } else {
                format!("-node-{n}")
            };
            let keep = limits::NAME_MAX
                .saturating_sub(suffix.len())
                .min(name.len());
            format!("{}{suffix}", &name[..keep])
        })
        .find(|candidate| !taken(candidate))
        .unwrap_or_else(|| name.to_string())
}

/// Whether every runner of `machine` is the server's: a node without an
/// agent.
fn cluster_only(machine: &Machine) -> bool {
    machine
        .runners
        .iter()
        .all(|runner| runner.kind == RunnerKind::Cluster)
}

/// The labels of `labels` only the server's runner writes.
fn cluster_labels(labels: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    labels
        .iter()
        .filter(|(key, _)| key.starts_with(CLUSTER_LABEL_PREFIX))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// Refuses what only the server's runner may say of a machine: the
/// cluster runner, and the labels under [`CLUSTER_LABEL_PREFIX`]. Without
/// this rule an agent could steer the attempts the server runs to another
/// node.
pub(super) fn agent_may_announce(registration: &Registration) -> Result<(), String> {
    if registration
        .runners
        .iter()
        .any(|runner| runner.kind == RunnerKind::Cluster)
    {
        return Err("the cluster runner is the server's: an agent cannot announce it".into());
    }
    if let Some(key) = cluster_labels(&registration.labels).keys().next() {
        return Err(format!(
            "the label {key} is written by the server's cluster runner, not by an agent"
        ));
    }
    Ok(())
}

/// `next`, the machine after its agent started again, with the cluster
/// side of `previous` (its node's runner and labels) carried over, so the
/// host stays one machine with both runners; neither is carried when the
/// labels would not fit.
pub(super) fn keep_cluster_side(previous: &Machine, mut next: Machine) -> Machine {
    let Some(runner) = previous.runner(RunnerKind::Cluster) else {
        return next;
    };
    if next.runner(RunnerKind::Cluster).is_some() {
        return next;
    }
    let mut labels = next.labels.clone();
    labels.extend(cluster_labels(&previous.labels));
    if labels.len() <= limits::LABELS_MAX {
        next.labels = labels;
        next.runners.push(*runner);
    }
    next
}

impl Pool {
    /// The pool with an executor on the server's side: the attempts placed
    /// on machines of `runner`'s kind are run by the server through it, and
    /// its nodes join the pool (see [`Pool::sync_runner`]).
    #[must_use]
    pub fn with_runner(mut self, runner: Arc<dyn TaskRunner>, options: RunnerOptions) -> Pool {
        self.cluster = Some(Cluster {
            runner,
            options,
            memory: tokio::sync::Mutex::new(Memory::default()),
        });
        self
    }

    /// Whether the server runs attempts itself.
    #[must_use]
    pub fn has_runner(&self) -> bool {
        self.cluster.is_some()
    }

    /// Waits until the runner's loop should make a pass: `period` has
    /// passed, or the scheduler placed work.
    pub async fn runner_idle(&self, period: Duration) {
        let _ = tokio::time::timeout(period, self.work_ready.notified()).await;
    }

    /// One pass of the server's runner. Passes never overlap.
    ///
    /// 1. **Reconcile**: what the runner lists is compared with the store.
    ///    What is not current, cancelled, uncertain or waiting too long is
    ///    stopped; what ended is recorded with its output; the leases of the
    ///    rest are renewed (on a node reported ready); an attempt the store
    ///    runs and the runner no longer lists ends as fenced (cancelled when
    ///    it was), its outcome not known.
    /// 2. **Start** what the scheduler reserved for the runner.
    /// 3. **Discover**: every node the runner reports is a machine of the
    ///    pool, kept up to date with a new sample each pass; a host whose
    ///    agent joined and that is a node is one machine with both runners.
    ///
    /// When the store cannot be read, the runner is not asked: what it runs
    /// is then left to end with its leases.
    ///
    /// # Errors
    ///
    /// [`PoolError::Unavailable`] when the store, the audit log or the
    /// runner cannot be used. A pass that fails is made again by the next.
    pub async fn sync_runner(&self) -> Result<RunnerReport, PoolError> {
        let Some(cluster) = &self.cluster else {
            return Ok(RunnerReport::default());
        };
        let mut memory = cluster.memory.lock().await;
        let mut report = RunnerReport::default();
        self.store.active_attempts().await.map_err(provider)?;
        let listed = cluster
            .runner
            .attempts()
            .await
            .map_err(|error| runner_error(&error))?;
        self.reconcile(cluster, &mut memory, &listed, &mut report)
            .await?;
        self.start_reserved(cluster, &mut memory, &mut report)
            .await?;
        self.discover(cluster, &mut memory, &mut report).await?;
        Ok(report)
    }

    // --------------------------------------------------------- reconcile

    async fn reconcile(
        &self,
        cluster: &Cluster,
        memory: &mut Memory,
        listed: &[(AttemptRef, RunnerState)],
        report: &mut RunnerReport,
    ) -> Result<(), PoolError> {
        let timing = self.settings.timing;
        let mut seen = BTreeSet::new();
        for (reference, state) in listed {
            let key = reference.key();
            seen.insert(key);
            let now = self.now();
            let found = self.task_and_attempt(key).await?;
            let current = found.filter(|(task, attempt)| {
                attempt.reference() == *reference
                    && attempt.incarnation == SERVER_INCARNATION
                    && !attempt.state.is_final()
                    && task.current == Some(attempt.generation)
            });
            let Some((task, attempt)) = current else {
                self.stop(
                    cluster,
                    memory,
                    reference,
                    "it is not a current attempt",
                    report,
                )
                .await?;
                continue;
            };
            match state {
                RunnerState::Finished(outcome) => {
                    self.collect_output(cluster, memory, &task, &attempt)
                        .await?;
                    if self.end(&task, reference, outcome.clone()).await? {
                        report.finished += 1;
                    }
                    self.stop(cluster, memory, reference, "it ended", report)
                        .await?;
                }
                RunnerState::Pending | RunnerState::Running => {
                    let since = *memory.pending_since.entry(key).or_insert(now);
                    if *state == RunnerState::Running {
                        memory.pending_since.remove(&key);
                    }
                    let why = if task.cancel_requested {
                        Some("it was cancelled".to_string())
                    } else if attempt.state == AttemptState::Uncertain {
                        Some("its lease ran out".to_string())
                    } else if *state == RunnerState::Pending
                        && now.saturating_sub(since) > cluster.options.pending_seconds
                    {
                        Some(format!(
                            "it waited more than {} s to run",
                            cluster.options.pending_seconds
                        ))
                    } else {
                        None
                    };
                    if let Some(why) = why {
                        self.stop(cluster, memory, reference, &why, report).await?;
                        continue;
                    }
                    let renewable = attempt.state == AttemptState::Running
                        && memory.ready.contains(&attempt.machine)
                        && !memory.stopping.contains_key(&key);
                    if renewable {
                        let renewed = self
                            .change_attempt(key, |task, attempt| {
                                lifecycle::renew(
                                    task,
                                    attempt,
                                    reference,
                                    SERVER_INCARNATION,
                                    now,
                                    &timing,
                                )
                                .ok()
                                .map(|next| (task.clone(), next))
                            })
                            .await;
                        match renewed {
                            Ok(Some(_)) => report.renewed += 1,
                            Ok(None) | Err(PoolError::Refused(_)) => {}
                            Err(error) => return Err(error),
                        }
                    }
                    if *state == RunnerState::Running {
                        self.collect_output(cluster, memory, &task, &attempt)
                            .await?;
                    }
                }
                // A state this build does not know: nothing is decided.
                _ => {}
            }
        }
        // What the store runs on the runner and the runner no longer has.
        for attempt in self.store.active_attempts().await.map_err(provider)? {
            let key = attempt.key();
            let gone = attempt.incarnation == SERVER_INCARNATION
                && matches!(
                    attempt.state,
                    AttemptState::Running | AttemptState::Uncertain
                )
                && !seen.contains(&key);
            if !gone {
                continue;
            }
            let Some(task) = self.store.task(attempt.task).await.map_err(provider)? else {
                continue;
            };
            let outcome = if task.cancel_requested {
                Outcome::Cancelled
            } else {
                let reason = match memory.stopping.get(&key) {
                    Some(why) => format!("stopped on the cluster: {why}"),
                    None => "the cluster runner no longer has it".to_string(),
                };
                Outcome::Fenced { reason }
            };
            if self.end(&task, &attempt.reference(), outcome).await? {
                report.finished += 1;
            }
            seen.insert(key);
        }
        memory.pending_since.retain(|key, _| seen.contains(key));
        memory.stopping.retain(|key, _| seen.contains(key));
        memory.cursors.retain(|key, _| seen.contains(key));
        Ok(())
    }

    /// Asks the runner to stop `reference`, recording it the first time.
    async fn stop(
        &self,
        cluster: &Cluster,
        memory: &mut Memory,
        reference: &AttemptRef,
        why: &str,
        report: &mut RunnerReport,
    ) -> Result<(), PoolError> {
        let key = reference.key();
        let first = !memory.stopping.contains_key(&key);
        memory
            .stopping
            .entry(key)
            .or_insert_with(|| why.to_string());
        let stopped = cluster.runner.stop(reference).await;
        if first {
            report.stopped += 1;
            let target = format!("attempt {reference}: {why}");
            let outcome = match &stopped {
                Ok(()) => AuditOutcome::Succeeded,
                Err(error) => AuditOutcome::Failed(error.to_string()),
            };
            self.record(RUNNER_ACTOR, actions::STOP, &target, outcome)
                .await?;
        }
        Ok(())
    }

    /// Records how the current attempt `reference` ended; `false` when it
    /// was not current any more.
    async fn end(
        &self,
        task: &Task,
        reference: &AttemptRef,
        outcome: Outcome,
    ) -> Result<bool, PoolError> {
        let now = self.now();
        let ended = self
            .change_attempt(reference.key(), |task, attempt| {
                lifecycle::finish(task, attempt, reference, SERVER_INCARNATION, &outcome, now).ok()
            })
            .await;
        let (next_task, next_attempt) = match ended {
            Ok(Some(ended)) => ended,
            Ok(None) | Err(PoolError::Refused(_)) => return Ok(false),
            Err(error) => return Err(error),
        };
        let target = format!(
            "attempt {reference} of {}: {}, task {}{}",
            task.name,
            next_attempt.state,
            next_task.state,
            next_attempt
                .reason
                .as_deref()
                .map(|reason| format!(" ({reason})"))
                .unwrap_or_default()
        );
        self.record(
            RUNNER_ACTOR,
            actions::REPORT,
            &target,
            AuditOutcome::Succeeded,
        )
        .await?;
        self.wants_schedule();
        Ok(true)
    }

    /// Where the stored output of attempt `generation` of `task` ends.
    async fn stored_mark(&self, task: TaskId, generation: u32) -> Result<u64, PoolError> {
        let mut after = LogCursor { generation, seq: 0 };
        let mut mark = 0;
        loop {
            let page = self
                .store
                .logs(task, Some(after), LOG_PAGE)
                .await
                .map_err(provider)?;
            let full = page.len() == LOG_PAGE;
            for (key, chunk) in &page {
                if key.generation != generation {
                    return Ok(mark);
                }
                mark = mark.max(chunk.seq);
                after = LogCursor {
                    generation,
                    seq: chunk.seq,
                };
            }
            if !full {
                return Ok(mark);
            }
        }
    }

    /// Reads the attempt's new output from the runner and keeps it,
    /// redacted of the task's sensitive values. Output that cannot be read
    /// now is read on a later pass.
    async fn collect_output(
        &self,
        cluster: &Cluster,
        memory: &mut Memory,
        task: &Task,
        attempt: &Attempt,
    ) -> Result<(), PoolError> {
        let key = attempt.key();
        let cursor = match memory.cursors.get(&key) {
            Some(cursor) => *cursor,
            None => self.stored_mark(task.id, attempt.generation).await?,
        };
        let Ok(chunks) = cluster.runner.logs(&attempt.reference(), cursor).await else {
            memory.cursors.insert(key, cursor);
            return Ok(());
        };
        let secrets = task.spec.sensitive_values();
        let now = self.now();
        let mut mark = cursor;
        for chunk in chunks {
            mark = mark.max(chunk.seq);
            let chunk = LogChunk {
                text: redact(&chunk.text, &secrets),
                received_unix: now,
                ..chunk
            };
            self.store
                .append_log(key, chunk, self.settings.task_log_bytes)
                .await
                .map_err(store_error)?;
        }
        memory.cursors.insert(key, mark);
        Ok(())
    }

    // ------------------------------------------------------------- start

    /// Hands every attempt the scheduler reserved for the runner to it.
    async fn start_reserved(
        &self,
        cluster: &Cluster,
        memory: &mut Memory,
        report: &mut RunnerReport,
    ) -> Result<(), PoolError> {
        let machines: BTreeMap<MachineId, Machine> = self
            .store
            .machines()
            .await
            .map_err(provider)?
            .into_iter()
            .map(|machine| (machine.id, machine))
            .collect();
        let kind = cluster.runner.kind();
        for attempt in self.store.active_attempts().await.map_err(provider)? {
            if attempt.state != AttemptState::Reserved {
                continue;
            }
            let Some(machine) = machines.get(&attempt.machine) else {
                continue;
            };
            let Some(task) = self.store.task(attempt.task).await.map_err(provider)? else {
                continue;
            };
            if fitting_runner(machine, &task) != Some(kind) {
                continue;
            }
            let Some((task, attempt, run)) = self.hand_over(attempt.key()).await? else {
                continue;
            };
            let reference = attempt.reference();
            let what = if run {
                "handed to the cluster runner"
            } else {
                "not started: cancelled"
            };
            let target = format!(
                "attempt {reference} of {} on machine {} {}: {what}",
                task.name, machine.id, machine.name
            );
            self.record(
                RUNNER_ACTOR,
                actions::START,
                &target,
                AuditOutcome::Succeeded,
            )
            .await?;
            if !run {
                self.wants_schedule();
                continue;
            }
            let now = self.now();
            match cluster
                .runner
                .start(&task, &reference, machine, &attempt.commitment.gpus)
                .await
            {
                Ok(()) => {
                    report.started += 1;
                    memory.pending_since.insert(attempt.key(), now);
                }
                Err(error) => {
                    report.refused += 1;
                    let kind = match error {
                        ProviderError::Unsupported(_) => RefusalKind::Unsupported,
                        ProviderError::NotFound(_) => RefusalKind::InputUnavailable,
                        _ => RefusalKind::RunnerUnavailable,
                    };
                    let outcome = Outcome::Refused {
                        kind,
                        reason: error.to_string(),
                    };
                    self.end(&task, &reference, outcome).await?;
                }
            }
        }
        Ok(())
    }

    /// Marks the reserved attempt `key` handed over and started, in one
    /// transaction, with the server's incarnation: from now on it may run.
    /// `None` when it is no longer reserved (someone else moved it); the
    /// flag is `false` when the task was cancelled meanwhile.
    async fn hand_over(&self, key: AttemptKey) -> Result<Option<(Task, Attempt, bool)>, PoolError> {
        let timing = self.settings.timing;
        for _ in 0..RETRIES {
            let now = self.now();
            let Some((task, attempt)) = self.task_and_attempt(key).await? else {
                return Ok(None);
            };
            if attempt.state != AttemptState::Reserved {
                return Ok(None);
            }
            let Ok((dispatched_task, mut dispatched)) =
                lifecycle::dispatch(&task, &attempt, now, &timing)
            else {
                return Ok(None);
            };
            dispatched.incarnation = SERVER_INCARNATION;
            let reference = dispatched.reference();
            let (next_task, next_attempt, run) = match lifecycle::start(
                &dispatched_task,
                &dispatched,
                &reference,
                SERVER_INCARNATION,
                now,
                &timing,
            ) {
                Ok(Start::Run(next_task, next_attempt)) => (next_task, next_attempt, true),
                Ok(Start::Cancelled(next_task, next_attempt)) => (next_task, next_attempt, false),
                Err(_) => return Ok(None),
            };
            let mut changes = Changes::new().task(next_task.clone(), task.version);
            changes
                .attempts
                .push(Write::update(next_attempt.clone(), attempt.version));
            match self.store.commit(changes).await {
                Ok(()) => return Ok(Some((next_task, next_attempt, run))),
                Err(StoreError::Conflict(_)) => continue,
                Err(error) => return Err(store_error(error)),
            }
        }
        Ok(None)
    }

    // ---------------------------------------------------------- discover

    /// Keeps the runner's nodes in the pool.
    async fn discover(
        &self,
        cluster: &Cluster,
        memory: &mut Memory,
        report: &mut RunnerReport,
    ) -> Result<(), PoolError> {
        let nodes = match cluster.runner.nodes().await {
            Ok(nodes) => nodes,
            Err(error) => {
                // Without word of the nodes, no lease is renewed.
                memory.ready.clear();
                return Err(runner_error(&error));
            }
        };
        let mut ready = BTreeSet::new();
        for node in nodes {
            if node.registration.validate().is_err() {
                continue;
            }
            if let Some(id) = self.keep_node(&node, report).await? {
                ready.insert(id);
                report.nodes += 1;
            }
        }
        // A host whose node is no longer reported keeps its agent's runners.
        for machine in self.store.machines().await.map_err(provider)? {
            let merged = machine.runner(RunnerKind::Cluster).is_some() && !cluster_only(&machine);
            if !merged || ready.contains(&machine.id) {
                continue;
            }
            let mut next = machine.clone();
            next.runners
                .retain(|runner| runner.kind != RunnerKind::Cluster);
            next.version += 1;
            if self
                .commit_machine(Write::update(next, machine.version))
                .await?
            {
                let target = format!(
                    "machine {} {}: its node no longer runs attempts",
                    machine.id, machine.name
                );
                self.record(
                    RUNNER_ACTOR,
                    actions::DISCOVER,
                    &target,
                    AuditOutcome::Succeeded,
                )
                .await?;
            }
        }
        memory.ready = ready;
        Ok(())
    }

    /// Writes one machine; `false` when another writer was first.
    async fn commit_machine(&self, write: Write<Machine>) -> Result<bool, PoolError> {
        let mut changes = Changes::new();
        changes.machines.push(write);
        match self.store.commit(changes).await {
            Ok(()) => Ok(true),
            Err(StoreError::Conflict(_) | StoreError::NameTaken(_)) => Ok(false),
            Err(error) => Err(store_error(error)),
        }
    }

    /// The GPU ids the attempts on `machine` hold.
    async fn held_gpus(&self, machine: MachineId) -> Result<BTreeSet<String>, PoolError> {
        let attempts = self.store.active_attempts().await.map_err(provider)?;
        Ok(Holding::all(&attempts)
            .into_iter()
            .filter(|holding| holding.machine == machine)
            .flat_map(|holding| holding.commitment.gpus)
            .collect())
    }

    /// Adds `node` to the pool, refreshes it, or gives its runner to the
    /// machine of the same host; returns the machine.
    async fn keep_node(
        &self,
        node: &RunnerNode,
        report: &mut RunnerReport,
    ) -> Result<Option<MachineId>, PoolError> {
        let registration = &node.registration;
        for _ in 0..RETRIES {
            let now = self.now();
            let machines = self.store.machines().await.map_err(provider)?;
            // Only the physical identity says two are the same host: a name
            // is anyone's to give, so a node never joins a machine by it.
            let found = machines
                .iter()
                .find(|machine| machine.identity == registration.identity);
            match found {
                None => {
                    let id = MachineId(
                        machines
                            .iter()
                            .map(|machine| machine.id.0 + 1)
                            .max()
                            .unwrap_or(0)
                            .max(CLUSTER_MACHINE_IDS),
                    );
                    let mut registration = registration.clone();
                    registration.name = free_name(&registration.name, &machines);
                    let fresh = Machine::new(id, registration, Origin::Cluster, now);
                    let sample = Sample {
                        seq: 1,
                        ..node.sample.clone()
                    };
                    let mut machine = fresh.with_sample(sample, now).unwrap_or(fresh);
                    machine.version = 1;
                    if !self.commit_machine(Write::create(machine.clone())).await? {
                        continue;
                    }
                    report.joined += 1;
                    let target = format!(
                        "machine {} {} ({}/{}) joined as a node of the cluster runner",
                        machine.id, machine.name, machine.arch, machine.os
                    );
                    self.record(
                        RUNNER_ACTOR,
                        actions::DISCOVER,
                        &target,
                        AuditOutcome::Succeeded,
                    )
                    .await?;
                    self.wants_schedule();
                    return Ok(Some(machine.id));
                }
                Some(machine) if cluster_only(machine) => {
                    let mut registration = registration.clone();
                    if !(registration.gpus.is_empty() && machine.gpus.is_empty()) {
                        let held = self.held_gpus(machine.id).await?;
                        registration.gpus =
                            keep_held_gpus(&registration.gpus, &machine.gpus, &held);
                    }
                    let mut next = Machine::new(
                        machine.id,
                        registration,
                        Origin::Cluster,
                        machine.joined_unix,
                    );
                    next.name.clone_from(&machine.name);
                    next.labels.extend(machine.operator_labels());
                    next.drain = machine.drain;
                    next.incarnation = machine.incarnation;
                    next.last_seen_unix = machine.last_seen_unix;
                    next.sample.clone_from(&machine.sample);
                    next.version = machine.version;
                    let seq = machine.sample.as_ref().map_or(0, |sample| sample.seq) + 1;
                    let sample = Sample {
                        seq,
                        ..node.sample.clone()
                    };
                    let next = next
                        .with_sample(sample, now)
                        .unwrap_or_else(|_| next.seen(now));
                    let was_ready = self.takes_new_work(machine, now);
                    if !self
                        .commit_machine(Write::update(next.clone(), machine.version))
                        .await?
                    {
                        continue;
                    }
                    if !was_ready && self.takes_new_work(&next, now) {
                        self.wants_schedule();
                    }
                    return Ok(Some(machine.id));
                }
                Some(machine) => {
                    // The same host runs an agent: one machine, both runners.
                    // Its load comes from its agent's heartbeats.
                    let runners: Vec<_> = registration
                        .runners
                        .iter()
                        .filter(|runner| runner.kind == RunnerKind::Cluster)
                        .copied()
                        .collect();
                    let node_labels = cluster_labels(&registration.labels);
                    let has_runners = runners
                        .iter()
                        .all(|runner| machine.runners.contains(runner));
                    let has_labels = cluster_labels(&machine.labels) == node_labels;
                    if has_runners && has_labels {
                        return Ok(Some(machine.id));
                    }
                    let mut next = machine.clone();
                    next.runners
                        .retain(|runner| runner.kind != RunnerKind::Cluster);
                    next.runners.extend(runners);
                    next.labels
                        .retain(|key, _| !key.starts_with(CLUSTER_LABEL_PREFIX));
                    next.labels.extend(node_labels);
                    if next.labels.len() > limits::LABELS_MAX {
                        // Without the node's name the runner cannot pin an
                        // attempt to it: the host keeps its agent's runners.
                        return Ok(None);
                    }
                    next.origin = Origin::Agent;
                    next.version += 1;
                    if !self
                        .commit_machine(Write::update(next, machine.version))
                        .await?
                    {
                        continue;
                    }
                    let target = format!(
                        "machine {} {}: its node runs attempts of the cluster runner too",
                        machine.id, machine.name
                    );
                    self.record(
                        RUNNER_ACTOR,
                        actions::DISCOVER,
                        &target,
                        AuditOutcome::Succeeded,
                    )
                    .await?;
                    self.wants_schedule();
                    return Ok(Some(machine.id));
                }
            }
        }
        Ok(None)
    }

    /// Whether the scheduler would place work on `machine` at `now`.
    fn takes_new_work(&self, machine: &Machine, now: u64) -> bool {
        machine.takes_work(now, &self.settings.timing)
            && machine
                .sample
                .as_ref()
                .is_some_and(|sample| sample.received_unix >= self.reconciled_since)
    }
}
