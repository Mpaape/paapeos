//! The scheduler's loop: time acting on attempts, the queue placed on the
//! machines, and the recovery after the server starts again.

use super::{actions, provider, store_error, Pool, PoolError, SCHEDULER};
use paapeos_core::model::AuditOutcome;
use paapeos_core::pool::lifecycle;
use paapeos_core::pool::{
    plan, Attempt, Changes, Holding, Machine, MachineId, PoolView, StoreError, Task, TaskId,
    TaskQuery,
};
use std::collections::BTreeMap;

/// How many times one pass plans again after a reservation lost a race
/// with another writer (a heartbeat, an operator, another server).
const PLANS_PER_TICK: usize = 3;

/// What one pass of the scheduler did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TickReport {
    /// Attempts time moved: abandoned before they ran, uncertain after
    /// their lease, or expired after the margin.
    pub expired: usize,
    /// Attempts reserved on a machine.
    pub placed: usize,
    /// Tasks that still wait for a machine.
    pub waiting: usize,
}

impl Pool {
    /// One pass of the scheduler, at the clock's now.
    ///
    /// First time acts on every attempt in progress
    /// ([`lifecycle::expire`]): a reservation or a dispatch nobody took up
    /// is abandoned and its task queued again (it never ran); a running
    /// attempt whose lease expired, because its machine stopped sending
    /// heartbeats, becomes **uncertain**, never failed; an uncertain one
    /// whose margin passed too is expired, and its task runs again only
    /// when its retry policy is `idempotent`, else it waits for an
    /// operator in `attempt_uncertain`.
    ///
    /// Then the queue is placed with the pure
    /// [`plan`] over what the store holds, and
    /// each placement is reserved in one compare-and-swap transaction (the
    /// task, its new attempt and the machine's version, with every other
    /// member of its storage group when it commits scratch disk), so a placement
    /// decided on a view someone else changed meanwhile is never committed:
    /// the pass plans again instead. Tasks that wait get why.
    ///
    /// # Errors
    ///
    /// [`PoolError::Unavailable`] when the store or the audit log cannot be
    /// used. A pass that lost every race is not an error: the next one
    /// tries again.
    pub async fn tick(&self) -> Result<TickReport, PoolError> {
        let now = self.now();
        self.flush_refused_joins().await?;
        let mut report = TickReport {
            expired: self.expire(now).await?,
            ..TickReport::default()
        };
        for _ in 0..PLANS_PER_TICK {
            let (placed, waiting, lost_race) = self.place(now).await?;
            report.placed += placed;
            report.waiting = waiting;
            if !lost_race {
                break;
            }
        }
        if report.placed > 0 {
            self.work_ready.notify_waiters();
        }
        self.prune_bundles_when_due().await?;
        Ok(report)
    }

    /// Lets time act on every attempt in progress; how many it moved.
    async fn expire(&self, now: u64) -> Result<usize, PoolError> {
        let timing = self.settings.timing;
        let mut moved = 0;
        for attempt in self.store.active_attempts().await.map_err(provider)? {
            let changed = self
                .change_attempt(attempt.key(), |task, attempt| {
                    lifecycle::expire(task, attempt, now, &timing)
                })
                .await;
            let (task, attempt) = match changed {
                Ok(Some(changed)) => changed,
                Ok(None) => continue,
                // Someone else kept changing it: the next pass decides.
                Err(PoolError::Refused(_)) => continue,
                Err(error) => return Err(error),
            };
            moved += 1;
            let target = format!(
                "attempt {} of task {} on machine {}: {}, task {}{}",
                attempt.key(),
                task.name,
                attempt.machine,
                attempt.state,
                task.state,
                attempt
                    .reason
                    .as_deref()
                    .map(|reason| format!(" ({reason})"))
                    .unwrap_or_default()
            );
            self.record(SCHEDULER, actions::EXPIRE, &target, AuditOutcome::Succeeded)
                .await?;
        }
        Ok(moved)
    }

    /// Plans the queue once and reserves what it placed: how many were
    /// placed, how many wait, and whether a reservation lost a race.
    async fn place(&self, now: u64) -> Result<(usize, usize, bool), PoolError> {
        let timing = &self.settings.timing;
        let machines = self.store.machines().await.map_err(provider)?;
        let attempts = self.store.active_attempts().await.map_err(provider)?;
        let holdings = Holding::all(&attempts);
        let query = TaskQuery {
            active_only: true,
            before: None,
            limit: usize::MAX,
        };
        let tasks = self.store.tasks(query).await.map_err(provider)?;
        // The pass is pure work over the whole pool: off the threads that
        // answer heartbeats.
        let reconciled_since = self.reconciled_since;
        let clocks = *timing;
        let power = self.settings.power;
        let (machines, tasks, decided) = tokio::task::spawn_blocking(move || {
            let view = PoolView {
                machines: &machines,
                holdings: &holdings,
                now,
                timing: &clocks,
                power: &power,
                reconciled_since,
            };
            let decided = plan(&tasks, &view);
            (machines, tasks, decided)
        })
        .await
        .map_err(|error| PoolError::Unavailable(format!("the scheduler's pass failed: {error}")))?;

        let tasks: BTreeMap<TaskId, &Task> = tasks.iter().map(|task| (task.id, task)).collect();
        let mut current: BTreeMap<MachineId, Machine> = machines
            .iter()
            .map(|machine| (machine.id, machine.clone()))
            .collect();
        let held: BTreeMap<TaskId, MachineId> = decided
            .holds
            .iter()
            .map(|(machine, task)| (*task, *machine))
            .collect();
        let mut placed = 0;
        let mut lost_race = false;

        for (id, placement) in &decided.placements {
            self.remember_why(*id, placement.verdicts.clone());
            let (Some(task), Some(machine)) = (tasks.get(id), current.get(&placement.machine))
            else {
                continue;
            };
            let Ok((next_task, attempt, next_machine)) =
                lifecycle::reserve(task, machine, placement, now, timing)
            else {
                continue;
            };
            // Scratch disk of a storage group is every member's: the whole
            // group is compared, not only the machine chosen.
            let peers = lifecycle::storage_peers(task, machine, current.values());
            let mut changes = Changes::new()
                .task(next_task.clone(), task.version)
                .attempt(attempt.clone())
                .machine(next_machine.clone(), machine.version);
            for (peer, expected) in &peers {
                changes = changes.machine(peer.clone(), *expected);
            }
            match self.store.commit(changes).await {
                Ok(()) => {
                    placed += 1;
                    current.insert(next_machine.id, next_machine);
                    for (peer, _) in peers {
                        current.insert(peer.id, peer);
                    }
                    self.reserved(&next_task, &attempt, placement.runner)
                        .await?;
                }
                Err(StoreError::Conflict(_)) => lost_race = true,
                Err(error) => return Err(store_error(error)),
            }
        }

        let waiting = decided.waiting.len();
        for (id, unschedulable) in decided.waiting {
            let Some(task) = tasks.get(&id) else {
                continue;
            };
            let mut why = unschedulable.summary();
            if unschedulable.waits_for_capacity() {
                why = format!("waiting for capacity: {why}");
            }
            if let Some(machine) = held.get(&id) {
                why = format!("{why}; machine {machine} is held for it");
            }
            self.remember_why(id, unschedulable.verdicts);
            let next = task.with_waiting(Some(&why), now);
            if next.version == task.version {
                continue;
            }
            // Why it waits is only information: a task someone changed
            // meanwhile gets it on the next pass.
            match self
                .store
                .commit(Changes::new().task(next, task.version))
                .await
            {
                Ok(()) | Err(StoreError::Conflict(_)) => {}
                Err(error) => return Err(store_error(error)),
            }
        }
        Ok((placed, waiting, lost_race))
    }

    /// Records a reservation in the audit log.
    async fn reserved(
        &self,
        task: &Task,
        attempt: &Attempt,
        runner: paapeos_core::pool::RunnerKind,
    ) -> Result<(), PoolError> {
        let target = format!(
            "attempt {} of task {} on machine {} with {runner}",
            attempt.key(),
            task.name,
            attempt.machine
        );
        self.record(
            SCHEDULER,
            actions::RESERVE,
            &target,
            AuditOutcome::Succeeded,
        )
        .await
    }

    /// After the server started: moves every deadline of the attempts in
    /// progress so the time the server was down does not count against
    /// them ([`lifecycle::on_restart`]). Agents that could not renew their
    /// leases meanwhile have killed what they ran and report it; the others
    /// get a full lease to report. Call it once, before the first
    /// [`tick`](Pool::tick); returns how many attempts it moved.
    ///
    /// # Errors
    ///
    /// [`PoolError::Unavailable`] when the store or the audit log cannot be
    /// used.
    pub async fn recover(&self) -> Result<usize, PoolError> {
        let now = self.now();
        let timing = self.settings.timing;
        let mut moved = 0;
        for attempt in self.store.active_attempts().await.map_err(provider)? {
            let changed = self
                .change_attempt(attempt.key(), |task, attempt| {
                    lifecycle::on_restart(attempt, now, &timing).map(|next| (task.clone(), next))
                })
                .await;
            match changed {
                Ok(Some(_)) => moved += 1,
                Ok(None) | Err(PoolError::Refused(_)) => {}
                Err(error) => return Err(error),
            }
        }
        if moved > 0 {
            let target = format!("deadlines of {moved} attempts in progress");
            self.record(
                SCHEDULER,
                actions::RECOVER,
                &target,
                AuditOutcome::Succeeded,
            )
            .await?;
        }
        Ok(moved)
    }
}
