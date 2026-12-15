//! The agent's side of an attempt: asking for work, starting it, sending
//! its output and reporting how it ended. Every call names the attempt
//! (task, generation, machine, incarnation) and is heard only from the
//! machine it was given to, and only while it is the task's current one.

use super::{actions, attempt_changes, conflict, refused, store_error, Pool, PoolError, RETRIES};
use paapeos_core::api::pool::{
    Dispatch, LogsRequest, LogsResponse, PoolRefusalKind, ReportRequest, ReportResponse,
    StartRequest, StartResponse, WorkRequest, WorkResponse,
};
use paapeos_core::model::AuditOutcome;
use paapeos_core::pool::lifecycle::{self, Start};
use paapeos_core::pool::{
    redact, Attempt, AttemptRef, AttemptState, Isolation, LogChunk, Machine, MachineId, NotCurrent,
    Outcome, RunnerKind, StoreError, Task, TaskSpec, TransitionError,
};
use std::time::Duration;

/// The runner the scheduler would choose for `task` on `machine`: the
/// first kind, in a stable order, that carries out the spec, is accepted by
/// the task and, for required isolation, enforces every limit it asks for.
/// `None` when the machine has no such runner (any more).
pub(super) fn fitting_runner(machine: &Machine, task: &Task) -> Option<RunnerKind> {
    let needs = &task.requirements;
    let mut fitting: Vec<_> = machine
        .runners
        .iter()
        .filter(|runner| runner.kind != RunnerKind::Unknown && runner.kind.runs(&task.spec))
        .filter(|runner| needs.runners.is_empty() || needs.runners.contains(&runner.kind))
        .collect();
    fitting.sort_by_key(|runner| runner.kind);
    let wanted = needs.wanted_limits();
    let chosen = if needs.isolation == Isolation::BestEffort {
        fitting.first()
    } else {
        fitting
            .iter()
            .find(|runner| runner.enforces.missing(&wanted).is_empty())
    };
    chosen.map(|runner| runner.kind)
}

/// The runner an attempt of `task` uses on `machine`: the
/// [fitting one](fitting_runner). When none does any more (the agent
/// started again with fewer runners), the runner of the spec's own kind:
/// the agent then refuses the attempt and it goes back to the queue.
fn runner_for(machine: &Machine, task: &Task) -> RunnerKind {
    match (fitting_runner(machine, task), &task.spec) {
        (Some(runner), _) => runner,
        (None, TaskSpec::Process(_)) => RunnerKind::Process,
        (None, _) => RunnerKind::Container,
    }
}

/// Whether the agent of `machine` may be handed an attempt of `task`: not
/// one the server runs itself (on a cluster node that runs the agent too),
/// and never with a runner the task did not accept, which the fallback of
/// [`runner_for`] could pick after the machine lost a runner.
fn for_the_agent(machine: &Machine, task: &Task) -> bool {
    let runner = runner_for(machine, task);
    runner != RunnerKind::Cluster
        && (task.requirements.runners.is_empty() || task.requirements.runners.contains(&runner))
}

/// Whether a report about an attempt that already ended is the report that
/// ended it, sent again because its answer was lost.
fn replayed(
    attempt: &Attempt,
    reference: &AttemptRef,
    incarnation: u64,
    outcome: &Outcome,
) -> bool {
    let same = attempt.reference() == *reference
        && reference.incarnation == incarnation
        && attempt.state.is_final();
    let ended = match outcome {
        Outcome::Succeeded { .. } => attempt.state == AttemptState::Succeeded,
        Outcome::Failed { .. } => attempt.state == AttemptState::Failed,
        Outcome::Refused { .. } => attempt.state == AttemptState::Refused,
        Outcome::Cancelled => matches!(
            attempt.state,
            AttemptState::Cancelled | AttemptState::Fenced
        ),
        _ => attempt.state == AttemptState::Fenced,
    };
    same && ended
}

impl Pool {
    /// Machine `caller` asks for an attempt to run, and waits for one at
    /// most `wait_seconds` (cut to `[pool.timing] poll_seconds`). The first
    /// attempt reserved for it is handed over (dispatched); the agent then
    /// checks its inputs and asks to start it.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::OldIncarnation`] for an older start of the agent,
    /// [`PoolRefusalKind::NotFound`] for a removed machine, and
    /// [`PoolError::Unavailable`].
    pub async fn work(
        &self,
        caller: MachineId,
        request: WorkRequest,
    ) -> Result<WorkResponse, PoolError> {
        let wait = request.wait_seconds.min(self.settings.timing.poll_seconds);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(wait);
        loop {
            // Listen before looking, so a placement made in between wakes it.
            let mut notified = std::pin::pin!(self.work_ready.notified());
            notified.as_mut().enable();
            let machine = self.known_machine(caller).await?;
            if request.incarnation != machine.incarnation {
                return Err(refused(
                    PoolRefusalKind::OldIncarnation,
                    format!(
                        "incarnation {} is not the machine's current one ({}): open a new session",
                        request.incarnation, machine.incarnation
                    ),
                ));
            }
            if let Some(dispatch) = self.dispatch_next(&machine).await? {
                return Ok(WorkResponse {
                    work: Some(dispatch),
                });
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return Ok(WorkResponse { work: None });
            }
        }
    }

    /// Hands the first attempt reserved for `machine`'s current start to
    /// it, if there is one.
    async fn dispatch_next(&self, machine: &Machine) -> Result<Option<Dispatch>, PoolError> {
        let timing = self.settings.timing;
        for (task, attempt) in self.attempts_on(machine.id).await? {
            if attempt.state != AttemptState::Reserved
                || attempt.incarnation != machine.incarnation
                || !for_the_agent(machine, &task)
            {
                continue;
            }
            let now = self.now();
            let dispatched = self
                .change_attempt(attempt.key(), |task, attempt| {
                    let ours = attempt.state == AttemptState::Reserved
                        && attempt.incarnation == machine.incarnation
                        && attempt.machine == machine.id;
                    ours.then(|| lifecycle::dispatch(task, attempt, now, &timing).ok())
                        .flatten()
                })
                .await?;
            if let Some((task, attempt)) = dispatched {
                return Ok(Some(Dispatch {
                    attempt: attempt.reference(),
                    name: task.name.clone(),
                    runner: runner_for(machine, &task),
                    spec: task.spec,
                    inputs: task.inputs,
                    requirements: task.requirements,
                    gpus: attempt.commitment.gpus,
                }));
            }
        }
        Ok(None)
    }

    /// Refuses, and records, a call of `machine` about `reference` when the
    /// attempt was given to another machine.
    async fn own(
        &self,
        machine: &Machine,
        reference: &AttemptRef,
        action: &str,
    ) -> Result<(), PoolError> {
        if reference.machine == machine.id {
            return Ok(());
        }
        Err(self
            .not_current(
                machine,
                action,
                reference,
                PoolRefusalKind::NotCurrent,
                "it was given to another machine",
            )
            .await)
    }

    /// Records a call about an attempt that is not current, and returns
    /// the refusal.
    async fn not_current(
        &self,
        machine: &Machine,
        action: &str,
        reference: &AttemptRef,
        kind: PoolRefusalKind,
        why: &str,
    ) -> PoolError {
        let message = match kind {
            PoolRefusalKind::OldIncarnation => format!(
                "attempt {reference} comes from an older start of the agent ({why}): open a new session"
            ),
            _ => format!("attempt {reference} is not current ({why}): kill it and forget it"),
        };
        let target = format!("attempt {reference}");
        self.refuse(&machine.actor(), action, &target, refused(kind, message))
            .await
    }

    /// The kind of refusal for `error`: an older start of the agent opens
    /// a new session, anything else kills and forgets the attempt.
    fn kind_of(error: &NotCurrent, machine: &Machine) -> PoolRefusalKind {
        match error {
            NotCurrent::OldIncarnation { reference, .. }
                if reference.incarnation < machine.incarnation =>
            {
                PoolRefusalKind::OldIncarnation
            }
            _ => PoolRefusalKind::NotCurrent,
        }
    }

    /// Machine `caller` asks whether it may run the attempt it fetched. Only
    /// an accepted start runs, and its lease starts now; an attempt that was
    /// cancelled meanwhile is never started (`run: false`). Asked again for
    /// an attempt that already runs (the answer was lost), it says `run`
    /// again and renews the lease, so the agent's deadline stays before the
    /// server's; the attempt still counts once.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::NotCurrent`] or [`PoolRefusalKind::OldIncarnation`]
    /// for an attempt that is not the task's current one on this machine and
    /// start (recorded in the audit log), [`PoolRefusalKind::State`] for one
    /// that was not fetched, and [`PoolError::Unavailable`].
    pub async fn start(
        &self,
        caller: MachineId,
        request: StartRequest,
    ) -> Result<StartResponse, PoolError> {
        let reference = request.attempt;
        let timing = self.settings.timing;
        let machine = self.known_machine(caller).await?;
        self.own(&machine, &reference, actions::START).await?;
        for _ in 0..RETRIES {
            let now = self.now();
            let machine = self.known_machine(caller).await?;
            let Some((task, attempt)) = self.task_and_attempt(reference.key()).await? else {
                return Err(self
                    .not_current(
                        &machine,
                        actions::START,
                        &reference,
                        PoolRefusalKind::NotCurrent,
                        "the server does not know it",
                    )
                    .await);
            };
            let incarnation = machine.incarnation;
            let decided =
                match lifecycle::start(&task, &attempt, &reference, incarnation, now, &timing) {
                    Ok(Start::Run(next_task, next_attempt)) => {
                        (next_task, next_attempt, true, "started")
                    }
                    Ok(Start::Cancelled(next_task, next_attempt)) => {
                        (next_task, next_attempt, false, "not started: cancelled")
                    }
                    Err(TransitionError::NotCurrent(error)) => {
                        let kind = Self::kind_of(&error, &machine);
                        return Err(self
                            .not_current(
                                &machine,
                                actions::START,
                                &reference,
                                kind,
                                &error.to_string(),
                            )
                            .await);
                    }
                    Err(TransitionError::AttemptState {
                        state: AttemptState::Running,
                        ..
                    }) => match lifecycle::renew(
                        &task,
                        &attempt,
                        &reference,
                        incarnation,
                        now,
                        &timing,
                    ) {
                        Ok(renewed) => (
                            task.clone(),
                            renewed,
                            true,
                            "started again: the answer was lost",
                        ),
                        Err(error) => {
                            return Err(refused(PoolRefusalKind::State, error.to_string()))
                        }
                    },
                    Err(error) => return Err(refused(PoolRefusalKind::State, error.to_string())),
                };
            let (next_task, next_attempt, run, what) = decided;
            match self
                .store
                .commit(attempt_changes(&task, &next_task, next_attempt))
                .await
            {
                Ok(()) => {}
                Err(StoreError::Conflict(_)) => continue,
                Err(error) => return Err(store_error(error)),
            }
            let target = format!("attempt {reference} of {}: {what}", task.name);
            self.record(
                &machine.actor(),
                actions::START,
                &target,
                AuditOutcome::Succeeded,
            )
            .await?;
            if !run {
                self.wants_schedule();
            }
            return Ok(StartResponse {
                run,
                lease_seconds: timing.lease_seconds,
            });
        }
        Err(conflict())
    }

    /// Machine `caller` sends output of its current attempt. Each piece is
    /// redacted of the task's sensitive values (best effort: a value split
    /// across pieces, encoded or shorter than four bytes is not caught) and
    /// kept, up to `[pool] task_log_bytes` per task, the oldest dropped
    /// first; a piece whose number was seen is a resend and is ignored.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::Invalid`] for pieces too long or too many,
    /// [`PoolRefusalKind::NotCurrent`] or [`PoolRefusalKind::OldIncarnation`]
    /// for an attempt that is not current (recorded), and
    /// [`PoolError::Unavailable`].
    pub async fn append_logs(
        &self,
        caller: MachineId,
        request: LogsRequest,
    ) -> Result<LogsResponse, PoolError> {
        request
            .validate()
            .map_err(|error| refused(PoolRefusalKind::Invalid, error.to_string()))?;
        let reference = request.attempt;
        let machine = self.known_machine(caller).await?;
        self.own(&machine, &reference, actions::LOGS).await?;
        let Some((task, attempt)) = self.task_and_attempt(reference.key()).await? else {
            return Err(self
                .not_current(
                    &machine,
                    actions::LOGS,
                    &reference,
                    PoolRefusalKind::NotCurrent,
                    "the server does not know it",
                )
                .await);
        };
        if let Err(error) =
            lifecycle::check_current(&task, &attempt, &reference, machine.incarnation)
        {
            let kind = Self::kind_of(&error, &machine);
            return Err(self
                .not_current(
                    &machine,
                    actions::LOGS,
                    &reference,
                    kind,
                    &error.to_string(),
                )
                .await);
        }
        let secrets = task.spec.sensitive_values();
        let now = self.now();
        let mut accepted = 0u32;
        for piece in request.pieces {
            let chunk = LogChunk {
                seq: piece.seq,
                stream: piece.stream,
                received_unix: now,
                text: redact(&piece.text, &secrets),
            };
            let added = self
                .store
                .append_log(attempt.key(), chunk, self.settings.task_log_bytes)
                .await
                .map_err(store_error)?;
            if added {
                accepted += 1;
            }
        }
        Ok(LogsResponse { accepted })
    }

    /// Machine `caller` reports how its attempt ended. Only the task's
    /// current attempt, from the machine and start it was given to, is
    /// heard: a late result of an older attempt changes nothing and is
    /// refused and recorded. The same report sent again (its answer was
    /// lost) gets the task's state, and changes nothing.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::NotCurrent`] or [`PoolRefusalKind::OldIncarnation`]
    /// for a report that is not from the current attempt,
    /// [`PoolRefusalKind::State`] for an outcome the attempt's state does
    /// not allow, and [`PoolError::Unavailable`].
    pub async fn report(
        &self,
        caller: MachineId,
        request: ReportRequest,
    ) -> Result<ReportResponse, PoolError> {
        let reference = request.attempt;
        let machine = self.known_machine(caller).await?;
        self.own(&machine, &reference, actions::REPORT).await?;
        for _ in 0..RETRIES {
            let now = self.now();
            let machine = self.known_machine(caller).await?;
            let Some((task, attempt)) = self.task_and_attempt(reference.key()).await? else {
                return Err(self
                    .not_current(
                        &machine,
                        actions::REPORT,
                        &reference,
                        PoolRefusalKind::NotCurrent,
                        "the server does not know it",
                    )
                    .await);
            };
            if replayed(&attempt, &reference, machine.incarnation, &request.outcome) {
                return Ok(ReportResponse { task: task.state });
            }
            let (next_task, next_attempt) = match lifecycle::finish(
                &task,
                &attempt,
                &reference,
                machine.incarnation,
                &request.outcome,
                now,
            ) {
                Ok(next) => next,
                Err(TransitionError::NotCurrent(error)) => {
                    let kind = Self::kind_of(&error, &machine);
                    return Err(self
                        .not_current(
                            &machine,
                            actions::REPORT,
                            &reference,
                            kind,
                            &error.to_string(),
                        )
                        .await);
                }
                Err(error) => return Err(refused(PoolRefusalKind::State, error.to_string())),
            };
            let target = format!(
                "attempt {reference} of {}: {}, task {}",
                task.name, next_attempt.state, next_task.state
            );
            match self
                .store
                .commit(attempt_changes(&task, &next_task, next_attempt))
                .await
            {
                Ok(()) => {}
                Err(StoreError::Conflict(_)) => continue,
                Err(error) => return Err(store_error(error)),
            }
            self.record(
                &machine.actor(),
                actions::REPORT,
                &target,
                AuditOutcome::Succeeded,
            )
            .await?;
            self.wants_schedule();
            return Ok(ReportResponse {
                task: next_task.state,
            });
        }
        Err(conflict())
    }
}
