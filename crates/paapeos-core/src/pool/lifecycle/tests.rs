use super::*;
use crate::pool::testing::{machine, online, registration, task, timing, view, NOW};
use crate::pool::{
    plan, queue_order, schedule, Decision, Holding, MachineId, Plan, RefusalKind, Sample, TaskId,
};

const GIB: u64 = 1 << 30;

fn idempotent(id: u64) -> Task {
    let mut task = task(id, 1000, GIB);
    task.retry = RetryPolicy::Idempotent;
    task
}

fn never(id: u64) -> Task {
    let mut task = task(id, 1000, GIB);
    task.retry = RetryPolicy::Never;
    task
}

/// `machine` with a fresh sample at `now`.
fn fresh(machine: &Machine, now: u64) -> Machine {
    let mut sample = machine.sample.clone().unwrap_or_default();
    sample.seq += 1;
    machine.with_sample(sample, now).unwrap()
}

/// Places `task` on `machine` through the scheduler, at `now`.
fn reserve_on(task: &Task, machine: &Machine, now: u64) -> (Task, Attempt, Machine) {
    let timing = timing();
    let machine = &fresh(machine, now);
    let machines = [machine.clone()];
    let mut view = view(&machines, &[], &timing);
    view.now = now;
    let placement = match schedule(task, &view) {
        Decision::Place(placement) => placement,
        Decision::Wait(why) => panic!("{}", why.summary()),
    };
    reserve(task, machine, &placement, now, &timing).unwrap()
}

/// Reserves, dispatches and starts `task` on `machine` at `now`.
fn running(task: &Task, machine: &Machine, now: u64) -> (Task, Attempt) {
    let timing = timing();
    let (task, attempt, _) = reserve_on(task, machine, now);
    let (task, attempt) = dispatch(&task, &attempt, now, &timing).unwrap();
    match start(
        &task,
        &attempt,
        &attempt.reference(),
        machine.incarnation,
        now,
        &timing,
    ) {
        Ok(Start::Run(task, attempt)) => (task, attempt),
        other => panic!("{other:?}"),
    }
}

fn succeeded() -> Outcome {
    Outcome::Succeeded { exit_code: Some(0) }
}

#[test]
fn a_task_runs_from_reservation_to_success() {
    let timing = timing();
    let machine = online(machine(1));
    let queued = idempotent(1);
    let (task, attempt, touched) = reserve_on(&queued, &machine, NOW);
    assert_eq!(task.state, TaskState::Reserved);
    assert_eq!((task.generation, task.current), (1, Some(1)));
    assert_eq!(task.version, queued.version + 1);
    assert_eq!(attempt.state, AttemptState::Reserved);
    assert_eq!(attempt.version, 1);
    assert_eq!(attempt.incarnation, machine.incarnation);
    assert_eq!(attempt.commitment.cpu_millis, 1000);
    assert!(
        attempt.score.is_some(),
        "the score is kept: why it went there"
    );
    // One version for the fresh sample `reserve_on` adds, one for the
    // reservation itself.
    assert_eq!(touched.version, machine.version + 2);

    let (task, attempt) = dispatch(&task, &attempt, NOW + 1, &timing).unwrap();
    assert_eq!(
        (task.state, attempt.state),
        (TaskState::Dispatched, AttemptState::Dispatched)
    );
    assert_eq!(
        attempt.deadline_unix,
        NOW + 1 + timing.dispatch_timeout_seconds
    );

    let reference = attempt.reference();
    let Ok(Start::Run(task, attempt)) = start(
        &task,
        &attempt,
        &reference,
        machine.incarnation,
        NOW + 2,
        &timing,
    ) else {
        panic!("not started");
    };
    assert_eq!(task.state, TaskState::Running);
    assert_eq!(attempt.deadline_unix, NOW + 2 + timing.lease_seconds);

    let renewed = renew(&task, &attempt, &reference, 1, NOW + 12, &timing).unwrap();
    assert_eq!(renewed.deadline_unix, NOW + 12 + timing.lease_seconds);
    assert_eq!(renewed.version, attempt.version + 1);

    let (task, attempt) = finish(&task, &renewed, &reference, 1, &succeeded(), NOW + 20).unwrap();
    assert_eq!(task.state, TaskState::Succeeded);
    assert_eq!(task.current, None);
    assert_eq!(task.finished_unix, Some(NOW + 20));
    assert_eq!(attempt.state, AttemptState::Succeeded);
    assert_eq!(attempt.exit_code, Some(0));
    assert!(
        Holding::of(&attempt).is_none(),
        "a final attempt holds nothing"
    );
}

#[test]
fn only_the_current_attempt_is_heard() {
    let machine = online(machine(1));
    let (task, attempt) = running(&idempotent(1), &machine, NOW);
    let reference = attempt.reference();
    let call = |reference: AttemptRef, incarnation| {
        finish(
            &task,
            &attempt,
            &reference,
            incarnation,
            &succeeded(),
            NOW + 1,
        )
    };
    let older = AttemptRef {
        generation: 0,
        ..reference
    };
    assert!(matches!(
        call(older, 1),
        Err(TransitionError::NotCurrent(NotCurrent::OtherAttempt { .. }))
    ));
    let elsewhere = AttemptRef {
        machine: MachineId(2),
        ..reference
    };
    assert!(matches!(
        call(elsewhere, 1),
        Err(TransitionError::NotCurrent(NotCurrent::OtherMachine { .. }))
    ));
    // The agent started again: its old incarnation is refused.
    assert!(matches!(
        call(reference, 2),
        Err(TransitionError::NotCurrent(NotCurrent::OldIncarnation {
            current: 2,
            ..
        }))
    ));
    let forged = AttemptRef {
        incarnation: 2,
        ..reference
    };
    assert!(matches!(
        call(forged, 2),
        Err(TransitionError::NotCurrent(
            NotCurrent::OldIncarnation { .. }
        ))
    ));
    // Once final, nothing more is heard from it.
    let (done_task, done) = call(reference, 1).unwrap();
    assert!(matches!(
        finish(&done_task, &done, &reference, 1, &succeeded(), NOW + 2),
        Err(TransitionError::NotCurrent(_))
    ));
}

/// A1, as the pure functions see it: an agent loses the server mid-task;
/// the lease expires; the agent kills the process; the old attempt's late
/// result is refused; an idempotent task runs again elsewhere, a `never`
/// task ends uncertain.
#[test]
fn acceptance_a1_partition() {
    let timing = timing();
    for policy in [RetryPolicy::Idempotent, RetryPolicy::Never] {
        let first = online(machine(1));
        let second = online(machine(2));
        let mut queued = task(1, 1000, GIB);
        queued.retry = policy;
        let (task, attempt) = running(&queued, &first, NOW);
        let reference = attempt.reference();

        // A heartbeat sent at NOW + 9, received at NOW + 10, renews.
        let beat = heartbeat(
            &first,
            first.incarnation,
            None,
            &[reference],
            &[(task.clone(), attempt.clone())],
            NOW + 10,
            &timing,
        )
        .unwrap();
        assert_eq!(beat.fence, Vec::<AttemptRef>::new());
        let attempt = beat.renewed[0].clone();
        let server_deadline = attempt.deadline_unix;
        let agent = AgentLease::renewed((NOW + 9) * 1000, timing.lease_seconds);
        assert!(
            agent.deadline_ms() <= server_deadline * 1000,
            "the agent's lease never outlives the server's"
        );

        // The partition: no more heartbeats. The agent fences itself when
        // its lease runs out, before the server may start anything else.
        assert!(!agent.must_fence(agent.deadline_ms() - 1));
        assert!(agent.must_fence(agent.deadline_ms()));
        let retry_allowed_at = server_deadline + timing.lease_margin_seconds + 1;
        assert!(agent.deadline_ms() < retry_allowed_at * 1000);

        // The server: within the lease nothing happens; after it the
        // attempt is uncertain, never failed, and still holds its capacity.
        assert_eq!(expire(&task, &attempt, server_deadline, &timing), None);
        let (task, attempt) = expire(&task, &attempt, server_deadline + 1, &timing).unwrap();
        assert_eq!(task.state, TaskState::Uncertain);
        assert_eq!(attempt.state, AttemptState::Uncertain);
        assert!(Holding::of(&attempt).is_some());
        assert!(queue_order(std::slice::from_ref(&task), NOW, &timing).is_empty());
        assert_eq!(
            expire(&task, &attempt, retry_allowed_at - 1, &timing),
            None,
            "not before the margin"
        );

        // After the margin: expired; the policy decides.
        let (task, expired) = expire(&task, &attempt, retry_allowed_at, &timing).unwrap();
        assert_eq!(expired.state, AttemptState::Expired);
        assert!(Holding::of(&expired).is_none());

        // The partition heals: the old attempt's late result is refused.
        let late = finish(
            &task,
            &expired,
            &reference,
            1,
            &succeeded(),
            retry_allowed_at + 5,
        );
        assert!(
            matches!(late, Err(TransitionError::NotCurrent(_))),
            "{late:?}"
        );

        match policy {
            RetryPolicy::Idempotent => {
                assert_eq!(task.state, TaskState::Queued);
                // It runs again elsewhere (the first machine is gone).
                let (task, attempt) = running(&task, &second, retry_allowed_at + 1);
                assert_eq!(attempt.generation, 2);
                assert_eq!(attempt.machine, MachineId(2));
                // The first attempt's late result is still refused...
                let late = finish(
                    &task,
                    &expired,
                    &reference,
                    1,
                    &succeeded(),
                    retry_allowed_at + 9,
                );
                assert!(matches!(
                    late,
                    Err(TransitionError::NotCurrent(NotCurrent::OtherAttempt { .. }))
                ));
                // ...and a heartbeat that still holds it is told to kill it.
                let beat = heartbeat(
                    &first,
                    first.incarnation,
                    None,
                    &[reference],
                    &[],
                    retry_allowed_at + 9,
                    &timing,
                )
                .unwrap();
                assert_eq!(beat.fence, vec![reference]);
                // The current attempt's result is accepted.
                let (task, _) = finish(
                    &task,
                    &attempt,
                    &attempt.reference(),
                    second.incarnation,
                    &succeeded(),
                    retry_allowed_at + 10,
                )
                .unwrap();
                assert_eq!(task.state, TaskState::Succeeded);
            }
            _ => {
                assert_eq!(task.state, TaskState::AttemptUncertain);
                assert!(!task.state.is_final(), "it waits for an operator");
                assert!(
                    queue_order(
                        std::slice::from_ref(&task),
                        retry_allowed_at + 10_000,
                        &timing
                    )
                    .is_empty(),
                    "never run again on its own"
                );
                let machines = [second.clone()];
                let mut view = view(&machines, &[], &timing);
                view.now = retry_allowed_at + 1;
                assert_eq!(plan(std::slice::from_ref(&task), &view), Plan::default());
                // An operator may decide to run it again.
                let again = retry_uncertain(&task, retry_allowed_at + 20).unwrap();
                assert_eq!(again.state, TaskState::Queued);
            }
        }
    }
}

#[test]
fn a_late_report_within_the_margin_is_still_heard() {
    let timing = timing();
    let machine = online(machine(1));
    for (policy, expected) in [
        (RetryPolicy::Idempotent, TaskState::Queued),
        (RetryPolicy::Never, TaskState::AttemptUncertain),
    ] {
        let mut queued = task(1, 1000, GIB);
        queued.retry = policy;
        let (task, attempt) = running(&queued, &machine, NOW);
        let lapsed = attempt.deadline_unix + 1;
        let (task, attempt) = expire(&task, &attempt, lapsed, &timing).unwrap();
        // The agent reports that it killed the process when its lease ran
        // out: known to have stopped, outcome of its work unknown.
        let fenced = Outcome::Fenced {
            reason: "lease expired".into(),
        };
        let (task, attempt) = finish(
            &task,
            &attempt,
            &attempt.reference(),
            1,
            &fenced,
            lapsed + 1,
        )
        .unwrap();
        assert_eq!(attempt.state, AttemptState::Fenced);
        assert_eq!(task.state, expected);
    }
    // A success that finished before the lease ran out is accepted too.
    let (task, attempt) = running(&never(2), &machine, NOW);
    let lapsed = attempt.deadline_unix + 1;
    let (task, attempt) = expire(&task, &attempt, lapsed, &timing).unwrap();
    let (task, _) = finish(
        &task,
        &attempt,
        &attempt.reference(),
        1,
        &succeeded(),
        lapsed,
    )
    .unwrap();
    assert_eq!(task.state, TaskState::Succeeded);
}

/// A3, as the pure functions see it: the server stops at each crash point
/// and starts again. No task is lost, none runs twice against its policy,
/// none stays reserved forever.
#[test]
fn acceptance_a3_restart_at_each_crash_point() {
    let timing = timing();
    let machine = online(machine(1));
    let down = 10_000;

    // 1. After reserve: only the reservation was written.
    let (task, attempt, _) = reserve_on(&never(1), &machine, NOW);
    let back = NOW + down;
    let attempt = on_restart(&attempt, back, &timing).unwrap();
    assert_eq!(
        expire(&task, &attempt, back, &timing),
        None,
        "not abandoned at once"
    );
    let (task, attempt) = dispatch(&task, &attempt, back + 1, &timing).unwrap();
    let Ok(Start::Run(task, attempt)) =
        start(&task, &attempt, &attempt.reference(), 1, back + 2, &timing)
    else {
        panic!("not started");
    };
    let (task, _) = finish(
        &task,
        &attempt,
        &attempt.reference(),
        1,
        &succeeded(),
        back + 3,
    )
    .unwrap();
    assert_eq!(
        (task.state, task.generation),
        (TaskState::Succeeded, 1),
        "ran once"
    );

    // 2. After dispatch, the answer never reached the agent.
    let (task, attempt, _) = reserve_on(&never(2), &machine, NOW);
    let (task, attempt) = dispatch(&task, &attempt, NOW, &timing).unwrap();
    let attempt = on_restart(&attempt, back, &timing).unwrap();
    let deadline = attempt.deadline_unix;
    assert_eq!(expire(&task, &attempt, deadline, &timing), None);
    let (task, abandoned) = expire(&task, &attempt, deadline + 1, &timing).unwrap();
    assert_eq!(abandoned.state, AttemptState::Abandoned);
    assert!(!abandoned.state.may_have_run());
    assert_eq!(
        task.state,
        TaskState::Queued,
        "it never ran, so it runs again, even under never"
    );
    assert_eq!(task.queued_unix, NOW, "and keeps its place");
    // If the agent did get it after all, it may not start it now.
    let refused = start(
        &task,
        &abandoned,
        &abandoned.reference(),
        1,
        deadline + 2,
        &timing,
    );
    assert!(matches!(refused, Err(TransitionError::NotCurrent(_))));
    let (task, attempt) = running(&task, &machine, deadline + 3);
    let (task, _) = finish(
        &task,
        &attempt,
        &attempt.reference(),
        1,
        &succeeded(),
        deadline + 4,
    )
    .unwrap();
    assert_eq!((task.state, task.generation), (TaskState::Succeeded, 2));

    // 2b. After dispatch, the agent did get it: its start after the restart
    // is accepted, and nothing else runs.
    let (task, attempt, _) = reserve_on(&never(3), &machine, NOW);
    let (task, attempt) = dispatch(&task, &attempt, NOW, &timing).unwrap();
    let attempt = on_restart(&attempt, back, &timing).unwrap();
    assert!(matches!(
        start(&task, &attempt, &attempt.reference(), 1, back + 1, &timing),
        Ok(Start::Run(..))
    ));

    // 3. After the result was received, before it was stored: the store
    // still says it runs, with a lease long gone.
    let (task, attempt) = running(&never(4), &machine, NOW);
    let attempt = on_restart(&attempt, back, &timing).unwrap();
    assert_eq!(attempt.deadline_unix, back + timing.lease_seconds);
    assert_eq!(
        expire(&task, &attempt, back + 1, &timing),
        None,
        "the downtime does not count against the lease"
    );
    // The agent sends its result again, and it is accepted once.
    let (task, attempt) = finish(
        &task,
        &attempt,
        &attempt.reference(),
        1,
        &succeeded(),
        back + 2,
    )
    .unwrap();
    assert_eq!(task.state, TaskState::Succeeded);
    assert!(finish(
        &task,
        &attempt,
        &attempt.reference(),
        1,
        &succeeded(),
        back + 3
    )
    .is_err());

    // Never reserved forever: a machine that never comes back for its
    // reservation releases it after the timeout, and the task waits again.
    let (task, attempt, _) = reserve_on(&never(5), &machine, NOW);
    let attempt = on_restart(&attempt, back, &timing).unwrap();
    let (task, released) = expire(&task, &attempt, attempt.deadline_unix + 1, &timing).unwrap();
    assert_eq!(released.state, AttemptState::Abandoned);
    assert!(Holding::of(&released).is_none());
    assert_eq!(task.state, TaskState::Queued);
    // Final attempts are not touched by a restart.
    assert_eq!(on_restart(&released, back * 2, &timing), None);
}

#[test]
fn a_heartbeat_from_an_old_incarnation_is_refused() {
    let timing = timing();
    let machine = online(machine(1));
    let restarted = machine.restarted(registration(1), NOW);
    assert_eq!(restarted.incarnation, 2);
    let refused = heartbeat(&restarted, 1, None, &[], &[], NOW + 1, &timing);
    assert_eq!(
        refused,
        Err(TransitionError::OldIncarnation {
            sent: 1,
            current: 2
        })
    );
    assert!(heartbeat(&restarted, 2, None, &[], &[], NOW + 1, &timing).is_ok());
}

#[test]
fn a_restarted_agent_loses_what_it_had() {
    let timing = timing();
    let machine = online(machine(1));
    let restart = Contact::Restarted(2);

    // A reservation was never handed out: it follows the new agent.
    let (task, reserved, _) = reserve_on(&never(1), &machine, NOW);
    let (same, rebound) = lose_contact(&task, &reserved, restart, NOW + 1).unwrap();
    assert_eq!(same, task);
    assert_eq!(rebound.incarnation, 2);
    assert_eq!(rebound.state, AttemptState::Reserved);

    // A dispatched one can no longer be started by the old agent.
    let (task, dispatched) = dispatch(&task, &reserved, NOW, &timing).unwrap();
    let (task, abandoned) = lose_contact(&task, &dispatched, restart, NOW + 1).unwrap();
    assert_eq!(abandoned.state, AttemptState::Abandoned);
    assert_eq!(task.state, TaskState::Queued);

    // A running one is uncertain, and expires with its lease.
    let (task, attempt) = running(&never(2), &machine, NOW);
    let (task, lost) = lose_contact(&task, &attempt, restart, NOW + 1).unwrap();
    assert_eq!(
        (task.state, lost.state),
        (TaskState::Uncertain, AttemptState::Uncertain)
    );
    assert_eq!(lose_contact(&task, &lost, restart, NOW + 2), None);
    let gone = lost.deadline_unix + timing.lease_margin_seconds + 1;
    let (task, _) = expire(&task, &lost, gone, &timing).unwrap();
    assert_eq!(task.state, TaskState::AttemptUncertain);

    // An attempt of the current incarnation is not touched.
    let (task, attempt) = running(&never(3), &machine, NOW);
    assert_eq!(
        lose_contact(&task, &attempt, Contact::Restarted(1), NOW),
        None
    );
    // A removed machine abandons what it had not started.
    let (task, reserved, _) = reserve_on(&never(4), &machine, NOW);
    let (task, abandoned) = lose_contact(&task, &reserved, Contact::Removed, NOW).unwrap();
    assert_eq!(
        (task.state, abandoned.state),
        (TaskState::Queued, AttemptState::Abandoned)
    );
}

#[test]
fn drain_while_running_lets_it_finish_and_takes_nothing_new() {
    let timing = timing();
    let machine = online(machine(1));
    let (task, attempt) = running(&never(1), &machine, NOW);
    let drained = machine.drained(true);
    let beat = heartbeat(
        &drained,
        1,
        Some(Sample {
            seq: 2,
            cpu_free_millis: 3000,
            memory_free_bytes: 7 * GIB,
            ..Sample::default()
        }),
        &[attempt.reference()],
        &[(task.clone(), attempt.clone())],
        NOW + 10,
        &timing,
    )
    .unwrap();
    assert_eq!(beat.renewed.len(), 1, "the running attempt keeps its lease");
    assert!(beat.fence.is_empty() && beat.cancel.is_empty());
    assert!(beat.machine.drain);
    let machines = [beat.machine.clone()];
    let holdings: Vec<Holding> = Holding::of(&beat.renewed[0]).into_iter().collect();
    let mut view = view(&machines, &holdings, &timing);
    view.now = NOW + 10;
    let plan = plan(&[never(2)], &view);
    assert!(
        plan.placements.is_empty(),
        "nothing new on a draining machine"
    );
    let (task, _) = finish(
        &task,
        &beat.renewed[0],
        &attempt.reference(),
        1,
        &succeeded(),
        NOW + 20,
    )
    .unwrap();
    assert_eq!(task.state, TaskState::Succeeded);
}

#[test]
fn a_heartbeat_ignores_a_stale_sample_and_fences_what_it_does_not_know() {
    let timing = timing();
    let machine = online(machine(1));
    let (task, attempt) = running(&never(1), &machine, NOW);
    let unknown = AttemptRef {
        task: TaskId(77),
        generation: 1,
        machine: MachineId(1),
        incarnation: 1,
    };
    let old = Sample {
        seq: 1,
        ..Sample::default()
    };
    let beat = heartbeat(
        &machine,
        1,
        Some(old),
        &[attempt.reference(), unknown],
        &[(task, attempt)],
        NOW + 5,
        &timing,
    )
    .unwrap();
    assert!(beat.ignored_sample.is_some());
    assert_eq!(beat.machine.last_seen_unix, NOW + 5, "still in contact");
    assert_eq!(
        beat.machine.sample, machine.sample,
        "the old sample is kept"
    );
    assert_eq!(beat.fence, vec![unknown]);
    assert_eq!(beat.renewed.len(), 1);
}

/// Fetching a task's inputs may take longer than the time to start it: an
/// agent that holds the dispatched attempt keeps it, while one that stops
/// saying so loses it.
#[test]
fn a_held_dispatched_attempt_is_kept_while_it_is_prepared() {
    let timing = timing();
    let machine = online(machine(1));
    let (task, attempt, _) = reserve_on(&never(1), &machine, NOW);
    let (task, mut attempt) = dispatch(&task, &attempt, NOW, &timing).unwrap();
    let reference = attempt.reference();
    let mut now = NOW;
    // Ten minutes of preparation, one heartbeat every ten seconds.
    while now < NOW + 600 {
        now += 10;
        assert_eq!(expire(&task, &attempt, now, &timing), None, "at {now}");
        let beat = heartbeat(
            &machine,
            1,
            None,
            &[reference],
            &[(task.clone(), attempt.clone())],
            now,
            &timing,
        )
        .unwrap();
        assert!(beat.fence.is_empty());
        assert_eq!(beat.renewed.len(), 1);
        attempt = beat.renewed[0].clone();
        assert_eq!(attempt.state, AttemptState::Dispatched);
        assert_eq!(attempt.deadline_unix, now + timing.dispatch_timeout_seconds);
    }
    // It still starts, with its lease.
    let Ok(Start::Run(_, running)) = start(&task, &attempt, &reference, 1, now + 1, &timing) else {
        panic!("not started");
    };
    assert_eq!(running.deadline_unix, now + 1 + timing.lease_seconds);

    // Without heartbeats it is given up once the time to start passed.
    let silent = attempt.deadline_unix;
    assert_eq!(expire(&task, &attempt, silent, &timing), None);
    let (_, abandoned) = expire(&task, &attempt, silent + 1, &timing).unwrap();
    assert_eq!(abandoned.state, AttemptState::Abandoned);
}

#[test]
fn cancel_during_dispatch_settles_three_ways() {
    let timing = timing();
    let machine = online(machine(1));
    let dispatched = || {
        let (task, attempt, _) = reserve_on(&never(1), &machine, NOW);
        dispatch(&task, &attempt, NOW, &timing).unwrap()
    };

    // The agent asks to start it: refused, nothing runs, cancelled.
    let (task, attempt) = dispatched();
    let (task, none) = cancel(&task, Some(&attempt), NOW + 1).unwrap();
    assert_eq!((task.state, none), (TaskState::Cancelling, None));
    assert!(task.cancel_requested);
    assert!(dispatch(&task, &attempt, NOW + 1, &timing).is_err());
    match start(&task, &attempt, &attempt.reference(), 1, NOW + 2, &timing).unwrap() {
        Start::Cancelled(task, attempt) => {
            assert_eq!(task.state, TaskState::Cancelled);
            assert_eq!(attempt.state, AttemptState::Cancelled);
            assert_eq!(attempt.started_unix, None);
        }
        Start::Run(..) => panic!("a cancelled attempt started"),
    }

    // The agent is told in its heartbeat and confirms.
    let (task, attempt) = dispatched();
    let (task, _) = cancel(&task, Some(&attempt), NOW + 1).unwrap();
    let beat = heartbeat(
        &machine,
        1,
        None,
        &[attempt.reference()],
        &[(task.clone(), attempt.clone())],
        NOW + 2,
        &timing,
    )
    .unwrap();
    assert_eq!(beat.cancel, vec![attempt.reference()]);
    let (task, _) = finish(
        &task,
        &attempt,
        &attempt.reference(),
        1,
        &Outcome::Cancelled,
        NOW + 3,
    )
    .unwrap();
    assert_eq!(task.state, TaskState::Cancelled);

    // The agent never answers: the dispatch runs out, it never started.
    let (task, attempt) = dispatched();
    let (task, _) = cancel(&task, Some(&attempt), NOW + 1).unwrap();
    let (task, attempt) = expire(&task, &attempt, attempt.deadline_unix + 1, &timing).unwrap();
    assert_eq!(
        (task.state, attempt.state),
        (TaskState::Cancelled, AttemptState::Abandoned)
    );
}

#[test]
fn cancel_while_uncertain_waits_for_the_lease() {
    let timing = timing();
    let machine = online(machine(1));
    let uncertain = || {
        let (task, attempt) = running(&idempotent(1), &machine, NOW);
        expire(&task, &attempt, attempt.deadline_unix + 1, &timing).unwrap()
    };

    // Nobody answers: whether it stopped is not known.
    let (task, attempt) = uncertain();
    let (task, _) = cancel(&task, Some(&attempt), NOW + 100).unwrap();
    assert_eq!(task.state, TaskState::Cancelling);
    let gone = attempt.deadline_unix + timing.lease_margin_seconds + 1;
    let (task, attempt) = expire(&task, &attempt, gone, &timing).unwrap();
    assert_eq!(task.state, TaskState::CancelUncertain);
    assert!(task.state.is_final());
    assert_eq!(attempt.state, AttemptState::Expired);
    assert!(
        queue_order(&[task], gone, &timing).is_empty(),
        "not retried, idempotent or not"
    );

    // The agent reports it killed it: cancelled.
    let (task, attempt) = uncertain();
    let (task, _) = cancel(&task, Some(&attempt), NOW + 100).unwrap();
    let fenced = Outcome::Fenced {
        reason: "lease expired".into(),
    };
    let (task, _) = finish(&task, &attempt, &attempt.reference(), 1, &fenced, NOW + 101).unwrap();
    assert_eq!(task.state, TaskState::Cancelled);
}

#[test]
fn cancel_elsewhere_in_the_life_of_a_task() {
    let timing = timing();
    let machine = online(machine(1));
    // Queued: at once.
    let (task, _) = cancel(&never(1), None, NOW).unwrap();
    assert_eq!(task.state, TaskState::Cancelled);
    // Final: refused.
    assert!(matches!(
        cancel(&task, None, NOW),
        Err(TransitionError::TaskState { .. })
    ));
    // Reserved: at once, and the capacity is released.
    let (task, reserved, _) = reserve_on(&never(2), &machine, NOW);
    let (task, released) = cancel(&task, Some(&reserved), NOW + 1).unwrap();
    let released = released.unwrap();
    assert_eq!(task.state, TaskState::Cancelled);
    assert!(Holding::of(&released).is_none());
    // Twice: the second changes nothing.
    let (task, attempt) = running(&never(3), &machine, NOW);
    let (once, _) = cancel(&task, Some(&attempt), NOW + 1).unwrap();
    let (twice, _) = cancel(&once, Some(&attempt), NOW + 2).unwrap();
    assert_eq!(once, twice);
    // Waiting for an operator after an uncertain attempt.
    let (task, attempt) = running(&never(4), &machine, NOW);
    let (task, attempt) = expire(&task, &attempt, attempt.deadline_unix + 1, &timing).unwrap();
    let gone = attempt.deadline_unix + timing.lease_margin_seconds + 1;
    let (task, _) = expire(&task, &attempt, gone, &timing).unwrap();
    assert_eq!(task.state, TaskState::AttemptUncertain);
    let (task, _) = cancel(&task, None, gone + 1).unwrap();
    assert_eq!(task.state, TaskState::CancelUncertain);
}

#[test]
fn failures_follow_the_policy_and_count_attempts() {
    let machine = online(machine(1));
    let failed = Outcome::Failed {
        exit_code: Some(2),
        reason: "make: *** [all] Error 2".into(),
    };
    // Never: failed at once.
    let (task, attempt) = running(&never(1), &machine, NOW);
    let (task, attempt) =
        finish(&task, &attempt, &attempt.reference(), 1, &failed, NOW + 1).unwrap();
    assert_eq!(task.state, TaskState::Failed);
    assert_eq!(attempt.exit_code, Some(2));
    assert!(task.reason.unwrap().contains("Error 2"));

    // Idempotent: again until the attempts run out.
    let mut task = idempotent(2);
    task.max_attempts = 3;
    for generation in 1..=3 {
        let (running_task, attempt) = running(&task, &machine, NOW + u64::from(generation));
        assert_eq!(attempt.generation, generation);
        let (next, _) = finish(
            &running_task,
            &attempt,
            &attempt.reference(),
            1,
            &failed,
            NOW + 10,
        )
        .unwrap();
        task = next;
    }
    assert_eq!(task.state, TaskState::AttemptsExhausted);
    assert!(matches!(
        reserve_on_result(&task, &machine),
        Err(TransitionError::TaskState { .. })
    ));
}

/// An attempt that never started uses none of `max_attempts` (ADR 9): an
/// agent that restarts between fetching and starting it, a dispatch whose
/// answer was lost, or a start the machine then reports as never run send
/// the task back to the queue, however small `max_attempts` is.
#[test]
fn attempts_that_never_started_use_none_of_max_attempts() {
    let timing = timing();
    let machine = online(machine(1));
    let mut task = never(1);
    task.max_attempts = 1;
    for restart in 2..=4 {
        // Fetched, then the agent starts again before starting it.
        let (reserved, attempt, _) = reserve_on(&task, &machine, NOW);
        let (dispatched, attempt) = dispatch(&reserved, &attempt, NOW, &timing).unwrap();
        let (next, abandoned) =
            lose_contact(&dispatched, &attempt, Contact::Restarted(restart), NOW + 1).unwrap();
        assert_eq!(abandoned.state, AttemptState::Abandoned);
        assert_eq!(next.state, TaskState::Queued, "after restart {restart}");
        assert_eq!(next.runs, 0);
        task = next;
    }
    // The answer to the fetch was lost: given up when the time to start
    // passed, and queued again.
    let (reserved, attempt, _) = reserve_on(&task, &machine, NOW);
    let (dispatched, attempt) = dispatch(&reserved, &attempt, NOW, &timing).unwrap();
    let (next, _) = expire(&dispatched, &attempt, attempt.deadline_unix + 1, &timing).unwrap();
    assert_eq!(
        (next.state, next.generation, next.runs),
        (TaskState::Queued, 4, 0)
    );
    // Started, then reported never run (a runner that failed to launch it):
    // the start is given back.
    let (started, attempt) = running(&next, &machine, NOW);
    assert_eq!(started.runs, 1);
    let refused = Outcome::Refused {
        kind: RefusalKind::RunnerUnavailable,
        reason: "the cluster never placed it on its node".into(),
    };
    let (next, _) = finish(
        &started,
        &attempt,
        &attempt.reference(),
        1,
        &refused,
        NOW + 1,
    )
    .unwrap();
    assert_eq!((next.state, next.runs), (TaskState::Queued, 0));
    // The one attempt it may run, it runs (on another machine: this one
    // just refused it).
    let (started, attempt) = running(&next, &online(crate::pool::testing::machine(2)), NOW);
    let failed = Outcome::Failed {
        exit_code: Some(1),
        reason: "exit 1".into(),
    };
    let (ended, _) = finish(
        &started,
        &attempt,
        &attempt.reference(),
        1,
        &failed,
        NOW + 2,
    )
    .unwrap();
    assert_eq!(
        (ended.state, ended.generation, ended.runs),
        (TaskState::Failed, 6, 1)
    );
}

/// A reservation that takes scratch disk of a storage group moves every
/// member of the group, so that the store compares them all.
#[test]
fn a_reservation_of_shared_disk_moves_the_whole_storage_group() {
    let grouped = |id| {
        let mut machine = online(machine(id));
        machine.storage_group = Some("shared".into());
        machine
    };
    let (chosen, peer, alone) = (grouped(1), grouped(2), online(machine(3)));
    let pool = [chosen.clone(), peer.clone(), alone];
    let mut needs_disk = never(1);
    needs_disk.requirements.disk_bytes = GIB;
    let peers = storage_peers(&needs_disk, &chosen, &pool);
    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].0.id, peer.id);
    assert_eq!(peers[0].0.version, peer.version + 1);
    assert_eq!(peers[0].1, peer.version);
    // No disk asked for, or no group: the machine alone.
    assert!(storage_peers(&never(2), &chosen, &pool).is_empty());
    assert!(storage_peers(&needs_disk, &pool[2], &pool).is_empty());
}

/// A task no machine ever starts does not pile up attempts for ever.
#[test]
fn a_task_that_never_starts_gives_up_after_the_most_attempts_in_all() {
    let timing = timing();
    let machine = online(machine(1));
    let mut task = idempotent(1);
    task.generation = limits::GENERATIONS_MAX - 1;
    let (reserved, attempt, _) = reserve_on(&task, &machine, NOW);
    assert_eq!(attempt.generation, limits::GENERATIONS_MAX);
    let (ended, _) = expire(&reserved, &attempt, attempt.deadline_unix + 1, &timing).unwrap();
    assert_eq!(ended.state, TaskState::AttemptsExhausted);
    assert!(
        ended
            .reason
            .as_deref()
            .unwrap()
            .contains("0 of them started"),
        "{:?}",
        ended.reason
    );
}

fn reserve_on_result(
    task: &Task,
    machine: &Machine,
) -> Result<(Task, Attempt, Machine), TransitionError> {
    let timing = timing();
    let machines = [machine.clone()];
    let mut queued = task.clone();
    queued.state = TaskState::Queued;
    let placement = match schedule(&queued, &view(&machines, &[], &timing)) {
        Decision::Place(placement) => placement,
        Decision::Wait(why) => panic!("{}", why.summary()),
    };
    reserve(task, machine, &placement, NOW, &timing)
}

#[test]
fn refusals_before_running_depend_on_why() {
    let machine = online(machine(1));
    // A4, on the server's side: a tampered input fails the task, which is
    // not run again anywhere.
    let mut task = idempotent(1);
    task.max_attempts = 5;
    let (reserved, attempt, _) = reserve_on(&task, &machine, NOW);
    let (reserved, attempt) = dispatch(&reserved, &attempt, NOW, &timing()).unwrap();
    let mismatch = Outcome::Refused {
        kind: RefusalKind::InputMismatch,
        reason: "inputs[0]: the content does not match".into(),
    };
    let (failed, refused) = finish(
        &reserved,
        &attempt,
        &attempt.reference(),
        1,
        &mismatch,
        NOW + 1,
    )
    .unwrap();
    assert_eq!(failed.state, TaskState::Failed);
    assert_eq!(refused.state, AttemptState::Refused);
    assert_eq!(refused.started_unix, None, "nothing ran");

    // A missing runner: nothing ran, so it waits again, even under never.
    let (reserved, attempt, _) = reserve_on(&never(2), &machine, NOW);
    let (reserved, attempt) = dispatch(&reserved, &attempt, NOW, &timing()).unwrap();
    let missing = Outcome::Refused {
        kind: RefusalKind::RunnerUnavailable,
        reason: "no container engine".into(),
    };
    let (queued, _) = finish(
        &reserved,
        &attempt,
        &attempt.reference(),
        1,
        &missing,
        NOW + 1,
    )
    .unwrap();
    assert_eq!(queued.state, TaskState::Queued);
    // The machine is remembered as lacking something: not given the task
    // again while its agent is at the same start.
    assert_eq!(
        queued.refusals,
        vec![MachineRefusal {
            machine: machine.id,
            incarnation: machine.incarnation,
            kind: RefusalKind::RunnerUnavailable,
            message: "no container engine".into(),
            at_unix: NOW + 1,
        }]
    );
    assert!(queued.refused_by(&machine, NOW + 2).is_some());
    let mut restarted = machine.clone();
    restarted.incarnation += 1;
    assert!(queued.refused_by(&restarted, NOW + 2).is_none());
    // Only a refusal may come before the start.
    let (reserved, attempt, _) = reserve_on(&never(3), &machine, NOW);
    let (reserved, attempt) = dispatch(&reserved, &attempt, NOW, &timing()).unwrap();
    assert!(matches!(
        finish(
            &reserved,
            &attempt,
            &attempt.reference(),
            1,
            &succeeded(),
            NOW + 1
        ),
        Err(TransitionError::AttemptState { .. })
    ));
}

#[test]
fn an_unknown_or_unrequested_stop_is_treated_as_uncertain() {
    let machine = online(machine(1));
    for outcome in [Outcome::Unknown, Outcome::Cancelled] {
        let (task, attempt) = running(&never(1), &machine, NOW);
        let (task, attempt) =
            finish(&task, &attempt, &attempt.reference(), 1, &outcome, NOW + 1).unwrap();
        assert_eq!(attempt.state, AttemptState::Fenced);
        assert_eq!(task.state, TaskState::AttemptUncertain);
    }
}

#[test]
fn reserve_checks_the_task_and_the_placement() {
    let timing = timing();
    let machine = online(machine(1));
    let other = online(crate::pool::testing::machine(2));
    let machines = [other.clone()];
    let Decision::Place(elsewhere) = schedule(&never(1), &view(&machines, &[], &timing)) else {
        panic!("not placed");
    };
    assert!(matches!(
        reserve(&never(1), &machine, &elsewhere, NOW, &timing),
        Err(TransitionError::WrongMachine { .. })
    ));
    let mut cancelling = never(2);
    cancelling.cancel_requested = true;
    assert!(reserve(&cancelling, &other, &elsewhere, NOW, &timing).is_err());
    // Out of attempts: as many started as it may have, or the most in all.
    let mut spent = never(3);
    spent.generation = spent.max_attempts;
    spent.runs = spent.max_attempts;
    assert_eq!(
        reserve(&spent, &other, &elsewhere, NOW, &timing),
        Err(TransitionError::NoAttemptsLeft { task: TaskId(3) })
    );
    let mut never_started = never(3);
    never_started.generation = limits::GENERATIONS_MAX;
    assert_eq!(
        reserve(&never_started, &other, &elsewhere, NOW, &timing),
        Err(TransitionError::NoAttemptsLeft { task: TaskId(3) })
    );
    // Attempts that never started leave its attempts to it.
    let mut unstarted = never(3);
    unstarted.generation = unstarted.max_attempts;
    assert!(reserve(&unstarted, &other, &elsewhere, NOW, &timing).is_ok());
}
