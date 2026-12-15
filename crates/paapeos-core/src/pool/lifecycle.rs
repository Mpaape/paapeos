//! The state machine of tasks and attempts, as pure functions.
//!
//! Each function takes what the store holds and what happened, and returns
//! the records to write, or why the change is refused. The caller writes
//! them in one transaction that compares versions (the store's
//! [`TaskStore::commit`](crate::ports::TaskStore::commit)), so two changes
//! made on the same old state cannot both land.
//!
//! The rules (ADR 9):
//!
//! - A task is not an attempt. Each attempt has a generation and, while it
//!   runs, a lease its agent renews with every heartbeat.
//! - Reports about an attempt are only accepted from the task's **current**
//!   attempt, on the machine and the incarnation it was given to
//!   ([`check_current`]); anything else is refused.
//! - An attempt is never started without the server's acceptance
//!   ([`start`]), so one that was reserved or dispatched and never started
//!   has not run, and runs again whatever the policy.
//! - When the lease expires the attempt becomes `uncertain`, never failed;
//!   only after the margin that follows may another attempt start, and only
//!   for an `idempotent` task. A `never` task stops at `attempt_uncertain`
//!   and waits for an operator.

use super::attempt::{
    Attempt, AttemptKey, AttemptRef, AttemptState, Commitment, Outcome, RefusalKind,
};
use super::machine::{Machine, Sample, StaleSample};
use super::schedule::Placement;
use super::task::{MachineRefusal, RetryPolicy, Task, TaskId, TaskState};
use super::timing::Timing;
use super::validate::{limits, truncate};

/// Why a call about an attempt does not come from its current attempt.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NotCurrent {
    /// The task's current attempt is another one, or there is none.
    #[error("attempt {reference} is not the task's current attempt")]
    OtherAttempt {
        /// What the call named.
        reference: AttemptRef,
    },
    /// The attempt was given to another machine.
    #[error("attempt {reference} was given to another machine")]
    OtherMachine {
        /// What the call named.
        reference: AttemptRef,
    },
    /// The call comes from an older start of the machine's agent.
    #[error("attempt {reference} comes from incarnation {}, the machine is at {current}", reference.incarnation)]
    OldIncarnation {
        /// What the call named.
        reference: AttemptRef,
        /// The machine's incarnation now.
        current: u64,
    },
    /// The attempt is already final.
    #[error("attempt {reference} is already {state}")]
    Finished {
        /// What the call named.
        reference: AttemptRef,
        /// Its state.
        state: AttemptState,
    },
}

/// Why a change was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TransitionError {
    /// The task is not in a state that allows it.
    #[error("task {task} is {state}: cannot {action}")]
    TaskState {
        /// The task.
        task: TaskId,
        /// Its state.
        state: TaskState,
        /// What was asked.
        action: &'static str,
    },
    /// The attempt is not in a state that allows it.
    #[error("attempt {attempt} is {state}: cannot {action}")]
    AttemptState {
        /// The attempt.
        attempt: AttemptKey,
        /// Its state.
        state: AttemptState,
        /// What was asked.
        action: &'static str,
    },
    /// The call does not come from the task's current attempt. The caller
    /// refuses it and records it in the audit log.
    #[error(transparent)]
    NotCurrent(#[from] NotCurrent),
    /// The task used every attempt it had.
    #[error("task {task} has no attempts left")]
    NoAttemptsLeft {
        /// The task.
        task: TaskId,
    },
    /// The placement names another machine than the one given.
    #[error("the placement is for machine {placed}, not {given}")]
    WrongMachine {
        /// The machine of the placement.
        placed: super::MachineId,
        /// The machine given.
        given: super::MachineId,
    },
    /// The heartbeat comes from an older start of the machine's agent.
    #[error("heartbeat from incarnation {sent}, the machine is at {current}")]
    OldIncarnation {
        /// The incarnation the heartbeat named.
        sent: u64,
        /// The machine's incarnation now.
        current: u64,
    },
}

/// Checks that a call naming `reference` comes from `task`'s current
/// attempt `attempt`, on its machine, from the agent's current
/// `machine_incarnation`, and that the attempt is not final.
///
/// # Errors
///
/// [`NotCurrent`], which the caller refuses and audits.
pub fn check_current(
    task: &Task,
    attempt: &Attempt,
    reference: &AttemptRef,
    machine_incarnation: u64,
) -> Result<(), NotCurrent> {
    let reference = *reference;
    if reference.task != task.id
        || attempt.task != task.id
        || attempt.generation != reference.generation
        || task.current != Some(reference.generation)
    {
        return Err(NotCurrent::OtherAttempt { reference });
    }
    if attempt.machine != reference.machine {
        return Err(NotCurrent::OtherMachine { reference });
    }
    if reference.incarnation != attempt.incarnation || reference.incarnation != machine_incarnation
    {
        return Err(NotCurrent::OldIncarnation {
            reference,
            current: machine_incarnation,
        });
    }
    if attempt.state.is_final() {
        return Err(NotCurrent::Finished {
            reference,
            state: attempt.state,
        });
    }
    Ok(())
}

/// `task` moved to `state` at `now`, one version higher; a final state
/// ends the current attempt and records when.
fn moved(task: &Task, state: TaskState, now: u64) -> Task {
    let mut next = task.clone();
    next.state = state;
    next.version += 1;
    next.updated_unix = now;
    if state.is_final() {
        next.finished_unix = Some(now);
        next.current = None;
    }
    next
}

fn because(mut task: Task, reason: &str) -> Task {
    task.reason = Some(truncate(reason, limits::REASON_MAX_BYTES));
    task
}

/// Back in the queue for another attempt. `keep_place` keeps the time it
/// first waited (an attempt that never ran); otherwise it waits anew.
fn requeue(task: &Task, now: u64, keep_place: bool, reason: &str) -> Task {
    let mut next = because(moved(task, TaskState::Queued, now), reason);
    next.current = None;
    if !keep_place {
        next.queued_unix = now;
    }
    next
}

/// What becomes of the task after an attempt that never ran: back in the
/// queue in its old place, since it used none of its `max_attempts`,
/// unless it already had [`limits::GENERATIONS_MAX`] attempts in all.
fn after_unstarted(task: &Task, now: u64, reason: &str) -> Task {
    if task.cancel_requested {
        because(
            moved(task, TaskState::Cancelled, now),
            "cancelled before it started",
        )
    } else if task.has_attempts_left() {
        requeue(task, now, true, reason)
    } else {
        let reason = format!(
            "{reason}; {} attempts in all, {} of them started: given up",
            task.generation, task.runs
        );
        because(moved(task, TaskState::AttemptsExhausted, now), &reason)
    }
}

/// What becomes of the task after an attempt whose outcome is not known
/// (its lease expired, or its agent killed it). `stopped` says whether the
/// attempt is known to have stopped (the agent reported it), which settles
/// a cancel.
fn after_uncertain(task: &Task, now: u64, stopped: bool, reason: &str) -> Task {
    if task.cancel_requested {
        let state = if stopped {
            TaskState::Cancelled
        } else {
            TaskState::CancelUncertain
        };
        return because(moved(task, state, now), reason);
    }
    match task.retry {
        RetryPolicy::Idempotent if task.has_attempts_left() => requeue(task, now, false, reason),
        RetryPolicy::Idempotent => because(moved(task, TaskState::AttemptsExhausted, now), reason),
        _ => because(moved(task, TaskState::AttemptUncertain, now), reason),
    }
}

/// What becomes of the task after an attempt that ran and failed.
fn after_failure(task: &Task, now: u64, reason: &str) -> Task {
    if task.cancel_requested {
        return because(moved(task, TaskState::Cancelled, now), reason);
    }
    match task.retry {
        RetryPolicy::Idempotent if task.has_attempts_left() => requeue(task, now, false, reason),
        RetryPolicy::Idempotent => because(moved(task, TaskState::AttemptsExhausted, now), reason),
        _ => because(moved(task, TaskState::Failed, now), reason),
    }
}

/// The state the task shows while its attempt is in `state`.
fn active_state(task: &Task, state: AttemptState) -> TaskState {
    if task.cancel_requested {
        return TaskState::Cancelling;
    }
    match state {
        AttemptState::Reserved => TaskState::Reserved,
        AttemptState::Dispatched => TaskState::Dispatched,
        AttemptState::Running => TaskState::Running,
        _ => TaskState::Uncertain,
    }
}

/// Commits `machine`'s capacity to a new attempt of `task`, as `placement`
/// says. Returns the task, the attempt and the machine to write: the
/// machine only moves to its next version, so a second reservation made on
/// the same view of it is refused by the store.
///
/// # Errors
///
/// [`TransitionError::TaskState`] unless the task is queued and not being
/// cancelled, [`TransitionError::NoAttemptsLeft`], and
/// [`TransitionError::WrongMachine`].
pub fn reserve(
    task: &Task,
    machine: &Machine,
    placement: &Placement,
    now: u64,
    timing: &Timing,
) -> Result<(Task, Attempt, Machine), TransitionError> {
    if task.state != TaskState::Queued || task.cancel_requested {
        return Err(TransitionError::TaskState {
            task: task.id,
            state: task.state,
            action: "reserve",
        });
    }
    if !task.has_attempts_left() {
        return Err(TransitionError::NoAttemptsLeft { task: task.id });
    }
    if placement.machine != machine.id {
        return Err(TransitionError::WrongMachine {
            placed: placement.machine,
            given: machine.id,
        });
    }
    let generation = task.generation + 1;
    let attempt = Attempt {
        task: task.id,
        generation,
        machine: machine.id,
        incarnation: machine.incarnation,
        state: AttemptState::Reserved,
        commitment: Commitment {
            cpu_millis: task.requirements.cpu_millis,
            memory_bytes: task.requirements.memory_bytes,
            disk_bytes: task.requirements.disk_bytes,
            gpus: placement.gpus.clone(),
        },
        score: Some(placement.score),
        reserved_unix: now,
        dispatched_unix: None,
        started_unix: None,
        finished_unix: None,
        deadline_unix: now + timing.reserve_timeout_seconds,
        uncertain_since_unix: None,
        exit_code: None,
        reason: None,
        version: 1,
    };
    let mut next = moved(task, TaskState::Reserved, now);
    next.generation = generation;
    next.current = Some(generation);
    next.waiting = None;
    next.reason = None;
    Ok((next, attempt, machine.touched()))
}

/// The other machines a reservation of `task` on `machine` must also move
/// to their next version, out of `machines`, each with the version it is
/// expected at: when it commits scratch disk of a storage group, every
/// other member of the group, whose free space it takes too. Written in the
/// same transaction, they make the store refuse a second reservation
/// decided on the same view of the group, even on another member (ADR 9:
/// two passes never both win).
#[must_use]
pub fn storage_peers<'a>(
    task: &Task,
    machine: &Machine,
    machines: impl IntoIterator<Item = &'a Machine>,
) -> Vec<(Machine, u64)> {
    let Some(group) = machine
        .storage_group
        .as_ref()
        .filter(|_| task.requirements.disk_bytes > 0)
    else {
        return Vec::new();
    };
    machines
        .into_iter()
        .filter(|other| other.id != machine.id && other.storage_group.as_ref() == Some(group))
        .map(|other| (other.touched(), other.version))
        .collect()
}

/// Hands the reserved `attempt` to its machine, which fetched it. Its agent
/// must still have it accepted as started before running anything.
///
/// # Errors
///
/// [`TransitionError::AttemptState`] unless the attempt is reserved and the
/// task's current one, and [`TransitionError::TaskState`] when the task is
/// being cancelled.
pub fn dispatch(
    task: &Task,
    attempt: &Attempt,
    now: u64,
    timing: &Timing,
) -> Result<(Task, Attempt), TransitionError> {
    if attempt.state != AttemptState::Reserved || task.current != Some(attempt.generation) {
        return Err(TransitionError::AttemptState {
            attempt: attempt.key(),
            state: attempt.state,
            action: "dispatch",
        });
    }
    if task.cancel_requested || task.state != TaskState::Reserved {
        return Err(TransitionError::TaskState {
            task: task.id,
            state: task.state,
            action: "dispatch",
        });
    }
    let mut next = attempt.moved(AttemptState::Dispatched, now);
    next.dispatched_unix = Some(now);
    next.deadline_unix = now + timing.dispatch_timeout_seconds;
    Ok((moved(task, TaskState::Dispatched, now), next))
}

/// What [`start`] decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// Run it: the lease starts now.
    Run(Task, Attempt),
    /// Do not run it: the task was cancelled meanwhile. The attempt never
    /// ran and the task is cancelled.
    Cancelled(Task, Attempt),
}

/// The agent asks to start the dispatched attempt `reference` names. Only
/// an accepted start may run; the lease runs from `now`.
///
/// # Errors
///
/// [`TransitionError::NotCurrent`] for a call that is not from the current
/// attempt, and [`TransitionError::AttemptState`] unless it is dispatched.
pub fn start(
    task: &Task,
    attempt: &Attempt,
    reference: &AttemptRef,
    machine_incarnation: u64,
    now: u64,
    timing: &Timing,
) -> Result<Start, TransitionError> {
    check_current(task, attempt, reference, machine_incarnation)?;
    if attempt.state != AttemptState::Dispatched {
        return Err(TransitionError::AttemptState {
            attempt: attempt.key(),
            state: attempt.state,
            action: "start",
        });
    }
    if task.cancel_requested {
        let stopped = attempt
            .moved(AttemptState::Cancelled, now)
            .because("cancelled before it started");
        let ended = because(
            moved(task, TaskState::Cancelled, now),
            "cancelled before it started",
        );
        return Ok(Start::Cancelled(ended, stopped));
    }
    let mut next = attempt.moved(AttemptState::Running, now);
    next.started_unix = Some(now);
    next.deadline_unix = now + timing.lease_seconds;
    let mut task = moved(task, TaskState::Running, now);
    task.runs += 1;
    Ok(Start::Run(task, next))
}

/// Renews the attempt `reference` names, from a heartbeat received at
/// `now`: a running attempt's lease, or the time a dispatched one may still
/// take to start. An agent that holds a dispatched attempt prepares it
/// (fetches its inputs, which may take longer than
/// [`Timing::dispatch_timeout_seconds`]), and keeps it while it says so in
/// every heartbeat.
///
/// # Errors
///
/// [`TransitionError::NotCurrent`], and [`TransitionError::AttemptState`]
/// unless it runs or is dispatched: an uncertain attempt's lease is not
/// renewed, because its agent must already have killed it.
pub fn renew(
    task: &Task,
    attempt: &Attempt,
    reference: &AttemptRef,
    machine_incarnation: u64,
    now: u64,
    timing: &Timing,
) -> Result<Attempt, TransitionError> {
    check_current(task, attempt, reference, machine_incarnation)?;
    let seconds = match attempt.state {
        AttemptState::Running => timing.lease_seconds,
        AttemptState::Dispatched => timing.dispatch_timeout_seconds,
        state => {
            return Err(TransitionError::AttemptState {
                attempt: attempt.key(),
                state,
                action: "renew",
            })
        }
    };
    let mut next = attempt.clone();
    next.deadline_unix = attempt.deadline_unix.max(now + seconds);
    next.version += 1;
    Ok(next)
}

/// Records how the attempt `reference` names ended, as its machine reports
/// it, and what becomes of the task.
///
/// A refusal may come before the attempt started; every other outcome only
/// from an attempt that runs, or is uncertain and still current (a report
/// that arrives late, but before the margin after its lease ran out).
///
/// # Errors
///
/// [`TransitionError::NotCurrent`] for a report that does not come from
/// the current attempt (an old attempt's late result, an old incarnation),
/// and [`TransitionError::AttemptState`] for an outcome its state does not
/// allow.
pub fn finish(
    task: &Task,
    attempt: &Attempt,
    reference: &AttemptRef,
    machine_incarnation: u64,
    outcome: &Outcome,
    now: u64,
) -> Result<(Task, Attempt), TransitionError> {
    check_current(task, attempt, reference, machine_incarnation)?;
    let allowed = match outcome {
        Outcome::Refused { .. } | Outcome::Cancelled => matches!(
            attempt.state,
            AttemptState::Dispatched | AttemptState::Running | AttemptState::Uncertain
        ),
        _ => matches!(
            attempt.state,
            AttemptState::Running | AttemptState::Uncertain
        ),
    };
    if !allowed {
        return Err(TransitionError::AttemptState {
            attempt: attempt.key(),
            state: attempt.state,
            action: "finish",
        });
    }
    let generation = attempt.generation;
    Ok(match outcome {
        Outcome::Succeeded { exit_code } => {
            let mut ended = attempt.moved(AttemptState::Succeeded, now);
            ended.exit_code = *exit_code;
            let task = because(
                moved(task, TaskState::Succeeded, now),
                &format!("attempt {generation} succeeded"),
            );
            (task, ended)
        }
        Outcome::Failed { exit_code, reason } => {
            let mut ended = attempt.moved(AttemptState::Failed, now).because(reason);
            ended.exit_code = *exit_code;
            let task = after_failure(task, now, &format!("attempt {generation} failed: {reason}"));
            (task, ended)
        }
        Outcome::Refused { kind, reason } => {
            let ended = attempt.moved(AttemptState::Refused, now).because(reason);
            let text = format!("attempt {generation} was refused by its machine: {reason}");
            // Nothing ran: a start the server had accepted is not a run.
            let mut task = task.clone();
            if attempt.state != AttemptState::Dispatched {
                task.runs = task.runs.saturating_sub(1);
            }
            // The machine lacks something: the scheduler gives the task to
            // another, or lets it wait with why, rather than to the same
            // machine until its attempts run out.
            task.remember(MachineRefusal {
                machine: attempt.machine,
                incarnation: attempt.incarnation,
                kind: *kind,
                message: reason.clone(),
                at_unix: now,
            });
            let task = &task;
            let task = if *kind == RefusalKind::InputMismatch && !task.cancel_requested {
                // The same content would be fetched anywhere else: fail,
                // so that the mismatch is looked at, not hidden by retries.
                because(moved(task, TaskState::Failed, now), &text)
            } else {
                after_unstarted(task, now, &text)
            };
            (task, ended)
        }
        Outcome::Cancelled if task.cancel_requested => {
            let ended = attempt
                .moved(AttemptState::Cancelled, now)
                .because("cancelled");
            let task = because(moved(task, TaskState::Cancelled, now), "cancelled");
            (task, ended)
        }
        Outcome::Fenced { reason } => {
            let ended = attempt.moved(AttemptState::Fenced, now).because(reason);
            let task = after_uncertain(
                task,
                now,
                true,
                &format!("attempt {generation} was killed by its agent: {reason}"),
            );
            (task, ended)
        }
        // Stopped without being asked, or an outcome this build does not
        // know: something ran and how it ended is not known.
        _ => {
            let ended = attempt
                .moved(AttemptState::Fenced, now)
                .because("stopped without a known outcome");
            let task = after_uncertain(
                task,
                now,
                true,
                &format!("attempt {generation} stopped without a known outcome"),
            );
            (task, ended)
        }
    })
}

/// What time does to `attempt` at `now`: a reservation or a dispatch that
/// waited too long is abandoned (it never ran) and the task goes back to
/// the queue; a running attempt whose lease expired becomes uncertain; an
/// uncertain one whose margin passed too is expired, and the task follows
/// its retry policy. `None` when nothing changes.
#[must_use]
pub fn expire(
    task: &Task,
    attempt: &Attempt,
    now: u64,
    timing: &Timing,
) -> Option<(Task, Attempt)> {
    if task.current != Some(attempt.generation) || attempt.task != task.id {
        return None;
    }
    let generation = attempt.generation;
    match attempt.state {
        AttemptState::Reserved | AttemptState::Dispatched if now > attempt.deadline_unix => {
            let what = if attempt.state == AttemptState::Reserved {
                "was not fetched by its machine in time"
            } else {
                "was not started by its machine in time"
            };
            let ended = attempt.moved(AttemptState::Abandoned, now).because(what);
            let task = after_unstarted(task, now, &format!("attempt {generation} {what}"));
            Some((task, ended))
        }
        AttemptState::Running if now > attempt.deadline_unix => {
            let mut lost = attempt.moved(AttemptState::Uncertain, now);
            lost.uncertain_since_unix = Some(now);
            let lost = lost.because("its lease expired without a heartbeat");
            let next = moved(task, active_state(task, AttemptState::Uncertain), now);
            Some((next, lost))
        }
        AttemptState::Uncertain
            if now
                > attempt
                    .deadline_unix
                    .saturating_add(timing.lease_margin_seconds) =>
        {
            let ended = attempt
                .moved(AttemptState::Expired, now)
                .because("no word from its machine until the lease and its margin ran out");
            let task = after_uncertain(
                task,
                now,
                false,
                &format!("the outcome of attempt {generation} is not known: its lease expired"),
            );
            Some((task, ended))
        }
        _ => None,
    }
}

/// Why the server lost the agent an attempt was given to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Contact {
    /// The machine's agent started again, at this incarnation.
    Restarted(u64),
    /// The machine left the pool: an operator removed it.
    Removed,
}

/// What losing the agent does to `attempt`: a reservation follows a
/// restarted agent (nothing was handed out) or is abandoned with a removed
/// machine; a dispatched attempt is abandoned (the old agent can no longer
/// have it accepted as started); a running one becomes uncertain and
/// expires with its lease. `None` when nothing changes.
#[must_use]
pub fn lose_contact(
    task: &Task,
    attempt: &Attempt,
    contact: Contact,
    now: u64,
) -> Option<(Task, Attempt)> {
    if task.current != Some(attempt.generation) || attempt.task != task.id {
        return None;
    }
    if let Contact::Restarted(incarnation) = contact {
        if attempt.incarnation >= incarnation {
            return None;
        }
    }
    let generation = attempt.generation;
    match (attempt.state, contact) {
        (AttemptState::Reserved, Contact::Restarted(incarnation)) => {
            let mut next = attempt.clone();
            next.incarnation = incarnation;
            next.version += 1;
            Some((task.clone(), next))
        }
        (AttemptState::Reserved | AttemptState::Dispatched, _) => {
            let ended = attempt
                .moved(AttemptState::Abandoned, now)
                .because("its machine's agent went away before starting it");
            let task = after_unstarted(
                task,
                now,
                &format!("attempt {generation} was never started: its machine went away"),
            );
            Some((task, ended))
        }
        (AttemptState::Running, _) => {
            let mut lost = attempt.moved(AttemptState::Uncertain, now);
            lost.uncertain_since_unix = Some(now);
            let lost = lost.because("its machine's agent went away while it ran");
            let next = moved(task, active_state(task, AttemptState::Uncertain), now);
            Some((next, lost))
        }
        _ => None,
    }
}

/// An operator cancels `task`, whose current attempt is `attempt`. A task
/// that waits, or whose attempt was not handed out, is cancelled at once;
/// one whose attempt was handed out waits for its machine to confirm
/// (`cancelling`) or for the lease to run out (`cancel_uncertain`); one
/// waiting after an uncertain attempt ends `cancel_uncertain`.
///
/// # Errors
///
/// [`TransitionError::TaskState`] for a final task.
pub fn cancel(
    task: &Task,
    attempt: Option<&Attempt>,
    now: u64,
) -> Result<(Task, Option<Attempt>), TransitionError> {
    if task.state.is_final() || task.state == TaskState::Unknown {
        return Err(TransitionError::TaskState {
            task: task.id,
            state: task.state,
            action: "cancel",
        });
    }
    if task.cancel_requested {
        return Ok((task.clone(), None));
    }
    let current = attempt
        .filter(|attempt| task.current == Some(attempt.generation) && !attempt.state.is_final());
    Ok(match (task.state, current) {
        (TaskState::AttemptUncertain, _) => (
            because(
                moved(task, TaskState::CancelUncertain, now),
                "cancelled after an attempt whose outcome is not known",
            ),
            None,
        ),
        (_, Some(attempt)) if attempt.state == AttemptState::Reserved => (
            because(moved(task, TaskState::Cancelled, now), "cancelled"),
            Some(
                attempt
                    .moved(AttemptState::Cancelled, now)
                    .because("cancelled before it was handed out"),
            ),
        ),
        (_, Some(_)) => {
            let mut next = moved(task, TaskState::Cancelling, now);
            next.cancel_requested = true;
            (next, None)
        }
        (_, None) => (
            because(moved(task, TaskState::Cancelled, now), "cancelled"),
            None,
        ),
    })
}

/// An operator lets a task that waits after an uncertain attempt run
/// again, knowing it may run twice.
///
/// # Errors
///
/// [`TransitionError::TaskState`] unless the task is `attempt_uncertain`,
/// and [`TransitionError::NoAttemptsLeft`].
pub fn retry_uncertain(task: &Task, now: u64) -> Result<Task, TransitionError> {
    if task.state != TaskState::AttemptUncertain {
        return Err(TransitionError::TaskState {
            task: task.id,
            state: task.state,
            action: "retry",
        });
    }
    if !task.has_attempts_left() {
        return Err(TransitionError::NoAttemptsLeft { task: task.id });
    }
    Ok(requeue(
        task,
        now,
        false,
        "an operator asked to run it again",
    ))
}

/// After the server starts again: every deadline of `attempt` is moved so
/// that the time the server was down does not count against it. Agents
/// that could not renew their leases meanwhile have killed what they ran
/// and report it; the others get a full lease to report. `None` when
/// nothing changes.
#[must_use]
pub fn on_restart(attempt: &Attempt, now: u64, timing: &Timing) -> Option<Attempt> {
    let floor = match attempt.state {
        AttemptState::Reserved => now + timing.reserve_timeout_seconds,
        AttemptState::Dispatched => now + timing.dispatch_timeout_seconds,
        AttemptState::Running => now + timing.lease_seconds,
        AttemptState::Uncertain => now,
        _ => return None,
    };
    (attempt.deadline_unix < floor).then(|| {
        let mut next = attempt.clone();
        next.deadline_unix = floor;
        next.version += 1;
        next
    })
}

/// What a heartbeat changes, and what the agent is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heartbeat {
    /// The machine to write.
    pub machine: Machine,
    /// The sample that was not newer than the one kept, and was ignored.
    pub ignored_sample: Option<StaleSample>,
    /// The attempts that were renewed, to write: running ones keep their
    /// lease, dispatched ones still being prepared their time to start
    /// ([`renew`]).
    pub renewed: Vec<Attempt>,
    /// The attempts the agent holds that it must kill and forget: the
    /// server does not know them, or they are no longer current.
    pub fence: Vec<AttemptRef>,
    /// The attempts the agent must stop because they were cancelled.
    pub cancel: Vec<AttemptRef>,
}

/// A heartbeat from `machine`'s agent at `incarnation`, received at `now`,
/// with a sample of its load and the attempts it holds. `attempts` are the
/// store's attempts on that machine that are not final, each with its
/// task.
///
/// # Errors
///
/// [`TransitionError::OldIncarnation`] when the heartbeat comes from an
/// older start of the agent: nothing is renewed, and that agent will fence
/// itself.
pub fn heartbeat(
    machine: &Machine,
    incarnation: u64,
    sample: Option<Sample>,
    held: &[AttemptRef],
    attempts: &[(Task, Attempt)],
    now: u64,
    timing: &Timing,
) -> Result<Heartbeat, TransitionError> {
    if incarnation != machine.incarnation {
        return Err(TransitionError::OldIncarnation {
            sent: incarnation,
            current: machine.incarnation,
        });
    }
    let (next, ignored_sample) = match sample {
        Some(sample) => match machine.with_sample(sample, now) {
            Ok(next) => (next, None),
            Err(stale) => (machine.seen(now), Some(stale)),
        },
        None => (machine.seen(now), None),
    };
    let mut renewed = Vec::new();
    let mut fence = Vec::new();
    for reference in held {
        let known = attempts
            .iter()
            .find(|(_, attempt)| attempt.key() == reference.key());
        let verdict = known.map(|(task, attempt)| {
            (
                attempt.state,
                renew(task, attempt, reference, machine.incarnation, now, timing),
            )
        });
        match verdict {
            // Running, or fetched and still being prepared.
            Some((_, Ok(attempt))) => renewed.push(attempt),
            _ => fence.push(*reference),
        }
    }
    let cancel = attempts
        .iter()
        .filter(|(task, attempt)| {
            task.cancel_requested
                && attempt.machine == machine.id
                && attempt.incarnation == incarnation
                && matches!(
                    attempt.state,
                    AttemptState::Dispatched | AttemptState::Running
                )
        })
        .map(|(_, attempt)| attempt.reference())
        .collect();
    Ok(Heartbeat {
        machine: next,
        ignored_sample,
        renewed,
        fence,
        cancel,
    })
}

/// The agent's side of a lease, in milliseconds of the agent's own
/// monotonic clock.
///
/// The agent counts the lease from when it **sent** the heartbeat that
/// renewed it, which is never later than when the server received it, so
/// the agent's deadline never falls after the server's. When it passes, the
/// agent kills the attempt's process group and reports it fenced, never as
/// a success; the server waits a margin more before another attempt may
/// start.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::AgentLease;
///
/// let lease = AgentLease::renewed(10_000, 45);
/// assert_eq!(lease.deadline_ms(), 55_000);
/// assert!(!lease.must_fence(54_999));
/// assert!(lease.must_fence(55_000));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentLease {
    sent_ms: u64,
    seconds: u64,
}

impl AgentLease {
    /// A lease renewed by a heartbeat sent at `sent_ms`, for `seconds`.
    #[must_use]
    pub fn renewed(sent_ms: u64, seconds: u64) -> AgentLease {
        AgentLease { sent_ms, seconds }
    }

    /// When it runs out.
    #[must_use]
    pub fn deadline_ms(&self) -> u64 {
        self.sent_ms
            .saturating_add(self.seconds.saturating_mul(1000))
    }

    /// Whether the agent must kill the attempt at `now_ms`.
    #[must_use]
    pub fn must_fence(&self, now_ms: u64) -> bool {
        now_ms >= self.deadline_ms()
    }
}

#[cfg(test)]
mod tests;
