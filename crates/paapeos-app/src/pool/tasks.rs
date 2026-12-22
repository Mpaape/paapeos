//! Tasks: what operators submit, cancel and retry, and what viewers read.

use super::{
    actions, attempt_changes, conflict, printable, provider, refused, store_error, Pool, PoolError,
    SubmitPlan, RETRIES,
};
use paapeos_core::api::pool::{
    PoolRefusalKind, TaskChanged, TaskDetail, TaskList, TaskLogChunk, TaskLogs, TaskSubmitted,
    TaskSummary,
};
use paapeos_core::model::{AuditOutcome, Principal};
use paapeos_core::pool::lifecycle;
use paapeos_core::pool::{
    Attempt, Changes, LogCursor, MachineId, StoreError, Submission, Task, TaskId, TaskQuery,
    TaskRequest,
};
use std::collections::BTreeMap;

/// The most tasks one page lists.
pub const TASKS_PAGE_MAX: usize = 500;
/// The most chunks of output one page holds.
pub const LOGS_PAGE_MAX: usize = 1000;

impl Pool {
    /// An operator submits a task. It must name a profile of
    /// `[pool.profiles]` that allows it (its command or image, its sizes,
    /// its secrets, its network); the profile's machine labels and rules
    /// are added to its requirements. With an idempotency key already used
    /// by the same operator for the same request, the first task comes back
    /// and nothing is created; for another request the key is refused.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::Policy`] for a caller who is not an operator or a
    /// task its profile does not allow, [`PoolRefusalKind::Invalid`] for a
    /// request that breaks a rule, [`PoolRefusalKind::Conflict`] for an
    /// idempotency key used for another request, and
    /// [`PoolError::Unavailable`]. Every refusal is recorded.
    pub async fn submit(
        &self,
        actor: &Principal,
        request: TaskRequest,
    ) -> Result<TaskSubmitted, PoolError> {
        let target = format!(
            "task {} ({}, profile {})",
            printable(&request.name, 64),
            printable(&request.kind, 64),
            printable(&request.profile, 64)
        );
        self.operator(actor, actions::SUBMIT, &target, "submit tasks")
            .await?;
        if let Err(error) = request.validate() {
            let error = refused(PoolRefusalKind::Invalid, error.to_string());
            return Err(self
                .refuse(&actor.name, actions::SUBMIT, &target, error)
                .await);
        }
        let admitted = self
            .settings
            .profile(&request.profile)
            .and_then(|profile| profile.admit(&request));
        let requirements = match admitted {
            Ok(requirements) => requirements,
            Err(error) => {
                let error = refused(PoolRefusalKind::Policy, error.to_string());
                return Err(self
                    .refuse(&actor.name, actions::SUBMIT, &target, error)
                    .await);
            }
        };
        self.record(
            &actor.name,
            actions::SUBMIT,
            &target,
            AuditOutcome::Requested,
        )
        .await?;
        let submission = Submission {
            request,
            requirements,
            actor: actor.name.clone(),
            now: self.now(),
        };
        match self.store.submit(submission).await {
            Ok(submitted) => {
                let replay = if submitted.replayed {
                    ": the idempotency key's task, nothing new"
                } else {
                    ""
                };
                let done = format!("{target}: task {}{replay}", submitted.task.id);
                self.record(&actor.name, actions::SUBMIT, &done, AuditOutcome::Succeeded)
                    .await?;
                self.wants_schedule();
                Ok(TaskSubmitted {
                    task: submitted.task.redacted(),
                    replayed: submitted.replayed,
                })
            }
            Err(error) => {
                let error = match error {
                    StoreError::Conflict(message) => refused(PoolRefusalKind::Conflict, message),
                    other => store_error(other),
                };
                self.record(
                    &actor.name,
                    actions::SUBMIT,
                    &target,
                    AuditOutcome::Failed(error.to_string()),
                )
                .await?;
                Err(error)
            }
        }
    }

    /// What submitting `request` would do now, changing nothing and
    /// recording nothing: the same checks as [`Pool::submit`] (an operator,
    /// a valid request, a profile that admits it), then one pass of the
    /// pure scheduler ([`plan`](paapeos_core::pool::plan)) over the
    /// machines and the queue as the store holds them, with the request
    /// queued last. The answer names the machine it would go to, or why it
    /// would wait, with every machine's verdict.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::Policy`] for a caller who is not an operator or a
    /// profile that refuses the request, [`PoolRefusalKind::Invalid`], and
    /// [`PoolError::Unavailable`] when the store cannot be read. None is
    /// audited: a dry run changes nothing.
    pub async fn dry_run_submit(
        &self,
        actor: &Principal,
        request: TaskRequest,
    ) -> Result<SubmitPlan, PoolError> {
        use paapeos_core::pool::{plan, Holding, PoolView};
        if !actor.role.may_act() {
            return Err(refused(
                PoolRefusalKind::Policy,
                "only an operator may submit tasks",
            ));
        }
        request
            .validate()
            .map_err(|error| refused(PoolRefusalKind::Invalid, error.to_string()))?;
        let requirements = self
            .settings
            .profile(&request.profile)
            .and_then(|profile| profile.admit(&request))
            .map_err(|error| refused(PoolRefusalKind::Policy, error.to_string()))?;
        let now = self.now();
        let machines = self.store.machines().await.map_err(provider)?;
        let attempts = self.store.active_attempts().await.map_err(provider)?;
        let holdings = Holding::all(&attempts);
        let query = TaskQuery {
            active_only: true,
            before: None,
            limit: usize::MAX,
        };
        let mut tasks = self.store.tasks(query).await.map_err(provider)?;
        let id = TaskId(tasks.iter().map(|task| task.id.0).max().unwrap_or(0) + 1);
        tasks.push(Task::new(id, request, requirements, &actor.name, now));
        let timing = self.settings.timing;
        let power = self.settings.power;
        let reconciled_since = self.reconciled_since;
        let decided = tokio::task::spawn_blocking(move || {
            let view = PoolView {
                machines: &machines,
                holdings: &holdings,
                now,
                timing: &timing,
                power: &power,
                reconciled_since,
            };
            plan(&tasks, &view)
        })
        .await
        .map_err(|error| PoolError::Unavailable(format!("the scheduler's pass failed: {error}")))?;
        if let Some((_, placement)) = decided.placements.into_iter().find(|(task, _)| *task == id) {
            return Ok(SubmitPlan {
                machine: Some(placement.machine),
                reason: format!(
                    "the scheduler would place it on machine {} now",
                    placement.machine
                ),
                verdicts: placement.verdicts,
            });
        }
        let (reason, verdicts) = match decided.waiting.into_iter().find(|(task, _)| *task == id) {
            Some((_, waiting)) => (
                format!("it would wait: {}", waiting.summary()),
                waiting.verdicts,
            ),
            None => ("it would wait behind the queue".to_string(), Vec::new()),
        };
        Ok(SubmitPlan {
            machine: None,
            reason,
            verdicts,
        })
    }

    /// An operator cancels a task. One that waits, or whose attempt was
    /// not handed out yet, ends at once; one whose attempt was handed out
    /// waits for its machine to confirm (`cancelling`), and ends
    /// `cancel_uncertain` if it is never heard from again; one that waits
    /// after an uncertain attempt ends `cancel_uncertain` at once.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::Policy`] for a caller who is not an operator,
    /// [`PoolRefusalKind::NotFound`], [`PoolRefusalKind::State`] for a task
    /// that already ended, and [`PoolError::Unavailable`].
    pub async fn cancel(&self, actor: &Principal, id: TaskId) -> Result<TaskChanged, PoolError> {
        self.change_task(
            actor,
            actions::CANCEL,
            id,
            "cancel tasks",
            |task, attempt, now| {
                lifecycle::cancel(task, attempt, now)
                    .map_err(|error| refused(PoolRefusalKind::State, error.to_string()))
            },
        )
        .await
    }

    /// An operator lets a task whose last attempt is uncertain run again,
    /// knowing it may then have run twice. Only a task in
    /// `attempt_uncertain` with attempts left.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::Policy`] for a caller who is not an operator,
    /// [`PoolRefusalKind::NotFound`], [`PoolRefusalKind::State`] for a task
    /// in another state or without attempts left, and
    /// [`PoolError::Unavailable`].
    pub async fn retry(&self, actor: &Principal, id: TaskId) -> Result<TaskChanged, PoolError> {
        self.change_task(actor, actions::RETRY, id, "retry tasks", |task, _, now| {
            lifecycle::retry_uncertain(task, now)
                .map(|next| (next, None))
                .map_err(|error| refused(PoolRefusalKind::State, error.to_string()))
        })
        .await
    }

    /// An operator's change of task `id`, decided by `change` from the task
    /// and its current attempt, audited as `action`.
    async fn change_task<F>(
        &self,
        actor: &Principal,
        action: &str,
        id: TaskId,
        what: &str,
        change: F,
    ) -> Result<TaskChanged, PoolError>
    where
        F: Fn(&Task, Option<&Attempt>, u64) -> Result<(Task, Option<Attempt>), PoolError>,
    {
        let target = format!("task {id}");
        self.operator(actor, action, &target, what).await?;
        let task = match self.known_task(id).await {
            Ok(task) => task,
            Err(error) => return Err(self.refuse(&actor.name, action, &target, error).await),
        };
        let target = format!("task {id} {}", task.name);
        let attempt = self.current_attempt(&task).await?;
        if let Err(error) = change(&task, attempt.as_ref(), self.now()) {
            return Err(self.refuse(&actor.name, action, &target, error).await);
        }
        self.record(&actor.name, action, &target, AuditOutcome::Requested)
            .await?;
        let mut outcome = Err(conflict());
        for _ in 0..RETRIES {
            let task = match self.known_task(id).await {
                Ok(task) => task,
                Err(error) => {
                    outcome = Err(error);
                    break;
                }
            };
            let attempt = self.current_attempt(&task).await?;
            let (next, next_attempt) = match change(&task, attempt.as_ref(), self.now()) {
                Ok(next) => next,
                Err(error) => {
                    outcome = Err(error);
                    break;
                }
            };
            let changes = match next_attempt {
                Some(next_attempt) => attempt_changes(&task, &next, next_attempt),
                None if next.version == task.version => {
                    outcome = Ok(next);
                    break;
                }
                None => Changes::new().task(next.clone(), task.version),
            };
            match self.store.commit(changes).await {
                Ok(()) => {
                    outcome = Ok(next);
                    break;
                }
                Err(StoreError::Conflict(_)) => continue,
                Err(error) => {
                    outcome = Err(store_error(error));
                    break;
                }
            }
        }
        match outcome {
            Ok(task) => {
                let done = format!("{target}: {}", task.state);
                self.record(&actor.name, action, &done, AuditOutcome::Succeeded)
                    .await?;
                self.wants_schedule();
                Ok(TaskChanged {
                    task: task.redacted(),
                })
            }
            Err(error) => {
                self.record(
                    &actor.name,
                    action,
                    &target,
                    AuditOutcome::Failed(error.to_string()),
                )
                .await?;
                Err(error)
            }
        }
    }

    /// Tasks, newest first: only those that are not final when
    /// `active_only`, below `before` for the next page, at most `limit`
    /// (from 1 to [`TASKS_PAGE_MAX`]).
    ///
    /// # Errors
    ///
    /// [`PoolError::Unavailable`] when the store cannot be read.
    pub async fn tasks(
        &self,
        active_only: bool,
        before: Option<TaskId>,
        limit: usize,
    ) -> Result<TaskList, PoolError> {
        let limit = limit.clamp(1, TASKS_PAGE_MAX);
        let query = TaskQuery {
            active_only,
            before,
            limit: limit + 1,
        };
        let mut tasks = self.store.tasks(query).await.map_err(provider)?;
        let next = (tasks.len() > limit).then(|| {
            tasks.truncate(limit);
            tasks.last().map(|task| task.id)
        });
        let machines: BTreeMap<(TaskId, u32), MachineId> = self
            .store
            .active_attempts()
            .await
            .map_err(provider)?
            .into_iter()
            .map(|attempt| ((attempt.task, attempt.generation), attempt.machine))
            .collect();
        let summaries = tasks
            .iter()
            .map(|task| {
                let machine = task
                    .current
                    .and_then(|generation| machines.get(&(task.id, generation)).copied());
                TaskSummary::of(task, machine)
            })
            .collect();
        Ok(TaskList {
            enabled: true,
            tasks: summaries,
            next: next.flatten(),
        })
    }

    /// One task, redacted, with its attempts and what the scheduler last
    /// thought of every machine for it.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::NotFound`], and [`PoolError::Unavailable`].
    pub async fn task(&self, id: TaskId) -> Result<TaskDetail, PoolError> {
        let task = self.known_task(id).await?;
        let attempts = self.store.attempts(id).await.map_err(provider)?;
        Ok(TaskDetail {
            task: task.redacted(),
            attempts,
            why: self.why_of(id),
        })
    }

    /// A task's output after `after` (from the start when `None`), oldest
    /// first, at most `limit` chunks (from 1 to [`LOGS_PAGE_MAX`]), each
    /// with its attempt. The cursor returned is where the next read starts:
    /// after the last chunk returned, or `after` again when there was
    /// nothing new, so a reader can follow a task that still runs.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::NotFound`], and [`PoolError::Unavailable`].
    pub async fn task_logs(
        &self,
        id: TaskId,
        after: Option<LogCursor>,
        limit: usize,
    ) -> Result<TaskLogs, PoolError> {
        self.known_task(id).await?;
        let limit = limit.clamp(1, LOGS_PAGE_MAX);
        let mut chunks = self.store.logs(id, after, limit).await.map_err(provider)?;
        chunks.truncate(limit);
        let next = chunks
            .last()
            .map(|(attempt, chunk)| LogCursor {
                generation: attempt.generation,
                seq: chunk.seq,
            })
            .or(after);
        Ok(TaskLogs {
            chunks: chunks
                .into_iter()
                .map(|(attempt, chunk)| TaskLogChunk { attempt, chunk })
                .collect(),
            next,
        })
    }
}
