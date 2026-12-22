//! One end-to-end test per edge case the pool's design review listed,
//! each against the real `paaped` binary: a stale sample, an old
//! incarnation, draining while running, a GPU device never shared, the
//! same machine enrolled twice, cancelling during dispatch and while
//! uncertain, required isolation with no capable machine, a shared storage
//! group, priority aging, and an idempotency key sent again.

mod support;

use paapeos_core::api::pool::PoolRefusalKind;
use paapeos_core::pool::{
    Connectivity, Gpu, GpuRequest, Isolation, MachineId, Power, Priority, Reason, Resource, TaskId,
    TaskState,
};
use std::collections::BTreeMap;
use std::time::Duration;
use support::{refusal, starts, success, Clocks, Lab, LabOptions, Program, RealAgent, Scripted};

/// What tasks run; nothing unless an agent runs it as a task.
#[test]
#[ignore = "the program of the pool's tasks, run by the agent"]
fn task_program() {
    support::task_program();
}

const SOON: Duration = Duration::from_secs(30);

async fn online(lab: &Lab, machine: MachineId) {
    lab.until_machine(machine, "online", SOON, |view| {
        view.connectivity == Connectivity::Online
    })
    .await;
}

/// A scripted machine that beats in the background.
async fn beating(
    lab: &Lab,
    registration: paapeos_core::pool::Registration,
) -> (Scripted, support::Beating) {
    let machine = Scripted::join(lab, registration).await;
    let beating = machine.keep_beating();
    online(lab, machine.machine).await;
    (machine, beating)
}

/// A sample older than the one the server has is ignored: it neither
/// replaces the load the scheduler uses nor freshens it.
#[tokio::test(flavor = "multi_thread")]
async fn a_stale_heartbeat_sample_is_ignored() {
    let lab = Lab::start("stale-sample").await;
    let machine = Scripted::join(&lab, support::registration("sampled")).await;
    machine.set_free(3000, 6 << 30, 50 << 30);
    assert!(!machine.beat_with_seq(5).await.unwrap().sample_ignored);
    machine.set_free(100, 1 << 30, 1 << 30);
    let answer = machine.beat_with_seq(3).await.unwrap();
    assert!(answer.sample_ignored);
    let view = lab.machine(machine.machine).await;
    let sample = view.machine.sample.expect("a sample");
    assert_eq!(sample.seq, 5);
    assert_eq!(sample.memory_free_bytes, 6 << 30);
    // The same number again is not newer either; the next one is.
    assert!(machine.beat_with_seq(5).await.unwrap().sample_ignored);
    assert!(!machine.beat_with_seq(6).await.unwrap().sample_ignored);
    assert_eq!(
        lab.machine(machine.machine)
            .await
            .machine
            .sample
            .unwrap()
            .seq,
        6
    );
}

/// A call from an older start of the agent is refused, and what that start
/// ran becomes uncertain, never failed nor run again by itself.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_incarnation_is_refused() {
    let lab = Lab::start("old-incarnation").await;
    let (machine, _beating) = beating(&lab, support::registration("restarting")).await;
    let id = lab.submit(&Program::default().task("held")).await;
    let work = machine.next_work(SOON).await;
    assert!(machine.start(work.attempt).await.unwrap().run);
    let old = machine.incarnation();

    // The agent starts again: a new session, a new incarnation.
    let new = machine.session().await.unwrap();
    assert!(new > old);
    let uncertain = lab.until_state(id, TaskState::Uncertain, SOON).await;
    assert_eq!(uncertain.attempts.len(), 1);

    // The old start's calls are all refused.
    let late = machine.clone();
    late.pretend_incarnation(old);
    assert_eq!(refusal(late.beat().await), PoolRefusalKind::OldIncarnation);
    assert_eq!(refusal(late.work(0).await), PoolRefusalKind::OldIncarnation);
    assert_eq!(
        refusal(late.report(work.attempt, success()).await),
        PoolRefusalKind::OldIncarnation
    );
    machine.pretend_incarnation(new);
    let still = lab.task(id).await;
    assert_ne!(still.task.state, TaskState::Succeeded);
    assert_eq!(still.attempts.len(), 1);
    assert!(lab.audit().await.iter().any(|event| {
        event.action == "pool.attempt.report"
            && event.target.contains(&work.attempt.to_string())
            && matches!(event.outcome, paapeos_core::model::AuditOutcome::Refused(_))
    }));
}

/// A machine an operator drains finishes what it runs and takes nothing
/// new, through a restart of its agent too, until it is resumed.
#[tokio::test(flavor = "multi_thread")]
async fn draining_lets_the_running_task_finish_and_takes_nothing_new() {
    let lab = Lab::start("drain").await;
    let agent = RealAgent::join(&lab, &lab.url(), "drained", |_| {}).await;
    online(&lab, agent.machine()).await;
    let mark = lab.mark("drain.marks");
    let running = lab
        .submit(
            &Program {
                mark: Some(mark.clone()),
                sleep_ms: 2500,
                ..Program::default()
            }
            .task("long"),
        )
        .await;
    lab.until_state(running, TaskState::Running, SOON).await;

    let drained = lab
        .operator
        .drain_machine(agent.machine(), true)
        .await
        .unwrap();
    assert!(drained.machine.drain);
    let waiting = lab
        .submit(
            &Program {
                mark: Some(mark.clone()),
                ..Program::default()
            }
            .task("next"),
        )
        .await;
    lab.until_state(running, TaskState::Succeeded, SOON).await;
    let detail = lab
        .until_task(waiting, "waits with a reason", SOON, |detail| {
            detail.task.waiting.is_some() && !detail.why.is_empty()
        })
        .await;
    assert_eq!(detail.task.state, TaskState::Queued);
    assert!(
        detail.why[0].reasons.contains(&Reason::Draining),
        "{detail:?}"
    );

    // The agent starts again: the machine stays drained.
    let incarnation = lab.machine(agent.machine()).await.machine.incarnation;
    let agent = agent.restart().await;
    lab.until_machine(agent.machine(), "back, still drained", SOON, |view| {
        view.machine.incarnation > incarnation && view.connectivity == Connectivity::Online
    })
    .await;
    tokio::time::sleep(Duration::from_secs(lab.clocks.heartbeat * 2)).await;
    assert!(lab.machine(agent.machine()).await.machine.drain);
    assert_eq!(lab.task(waiting).await.task.state, TaskState::Queued);
    assert_eq!(starts(&mark), 1);

    // Resumed, it takes the task.
    let resumed = lab
        .operator
        .drain_machine(agent.machine(), false)
        .await
        .unwrap();
    assert!(!resumed.machine.drain);
    let done = lab.until_state(waiting, TaskState::Succeeded, SOON).await;
    assert_eq!(done.attempts[0].machine, agent.machine());
    assert_eq!(starts(&mark), 2);
    agent.stop().await.unwrap();
}

/// A GPU is reserved by its device id: two tasks never get the same
/// device, and a third waits for one to be free.
#[tokio::test(flavor = "multi_thread")]
async fn a_gpu_device_is_never_shared() {
    let lab = Lab::start("gpu").await;
    let mut registration = support::registration("gpus");
    registration.gpus = vec![
        Gpu {
            id: "GPU-a".into(),
            name: "Example accelerator".into(),
            vendor: Some("example".into()),
            memory_bytes: Some(8 << 30),
        },
        Gpu {
            id: "GPU-b".into(),
            name: "Example accelerator".into(),
            vendor: Some("example".into()),
            memory_bytes: Some(8 << 30),
        },
    ];
    let (machine, _beating) = beating(&lab, registration).await;
    let gpu_task = |name: &str| {
        let mut request = Program::default().task(name);
        request.requirements.gpu = Some(GpuRequest {
            count: 1,
            vendor: None,
            min_memory_bytes: None,
        });
        request
    };
    let first = lab.submit(&gpu_task("first")).await;
    let second = lab.submit(&gpu_task("second")).await;
    let third = lab.submit(&gpu_task("third")).await;

    let a = machine.next_work(SOON).await;
    let b = machine.next_work(SOON).await;
    assert_eq!(a.gpus.len(), 1);
    assert_eq!(b.gpus.len(), 1);
    assert_ne!(a.gpus, b.gpus, "two attempts share a device");
    let mut held: Vec<String> = a.gpus.iter().chain(&b.gpus).cloned().collect();
    held.sort();
    assert_eq!(held, ["GPU-a", "GPU-b"]);
    assert_eq!(
        [a.attempt.task, b.attempt.task],
        [first, second],
        "first come, first placed"
    );
    let waiting = lab
        .until_task(third, "waits for a device", SOON, |detail| {
            detail.task.waiting.is_some() && !detail.why.is_empty()
        })
        .await;
    assert!(
        waiting.why[0].reasons.iter().any(|reason| matches!(
            reason,
            Reason::Insufficient {
                resource: Resource::Gpus,
                ..
            }
        )),
        "{waiting:?}"
    );
    assert!(machine.work(0).await.unwrap().is_none());

    // One device is free again: the third task gets exactly that one.
    assert!(machine.start(a.attempt).await.unwrap().run);
    machine.report(a.attempt, success()).await.unwrap();
    let c = machine.next_work(SOON).await;
    assert_eq!(c.attempt.task, third);
    assert_eq!(c.gpus, a.gpus);
}

/// Enrolling the same physical identity again keeps the machine (its id
/// and its drain), gives it a new credential and drops the operator's
/// labels; the old credential is refused. It never makes a twin.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_enrolment_of_the_same_identity_replaces_the_first() {
    let lab = Lab::start("re-enrol").await;
    let first = Scripted::join(&lab, support::registration("twin")).await;
    first.beat().await.unwrap();
    lab.operator
        .set_machine_labels(
            first.machine,
            BTreeMap::from([("trust".to_string(), "builds".to_string())]),
        )
        .await
        .unwrap();
    lab.operator
        .drain_machine(first.machine, true)
        .await
        .unwrap();

    let mut again = support::registration("twin");
    again.name = "twin-reinstalled".into();
    // The identity alone takes nothing over: a token made for no machine
    // and no credential is refused, and the machine keeps working.
    let refused = Scripted::join_with(&lab, again.clone(), lab.enrolment().await, None).await;
    assert_eq!(refusal(refused.map(|_| ())), PoolRefusalKind::Enrolment);
    first.beat().await.unwrap();
    // A token the operator made for the machine (its credential was lost).
    let token = lab.enrolment_for(first.machine).await;
    let second = Scripted::join_with(&lab, again, token, None).await.unwrap();
    assert_eq!(second.machine, first.machine);
    assert_ne!(second.credential, first.credential);

    let machines = lab.viewer.pool_machines().await.unwrap().machines;
    assert_eq!(machines.len(), 1, "a twin was made: {machines:#?}");
    let machine = &machines[0].machine;
    assert_eq!(machine.name, "twin-reinstalled");
    assert!(machine.drain, "the drain was lost");
    assert!(machine.operator_labels().is_empty(), "{:?}", machine.labels);
    // The first credential no longer works at all.
    assert!(matches!(
        first.beat().await,
        Err(paapeos_client::ClientError::Unauthorized(_))
    ));
    assert!(second.beat().await.is_ok());
}

/// The agent joining again from the directory it joined from proves its
/// machine with the credential it holds, so a new token made for no
/// machine is enough; from any other directory, the same identity takes
/// nothing over.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_joins_again_from_its_directory_and_nowhere_else() {
    let lab = Lab::start("re-join").await;
    let home = support::TempDir::new("agent-home");
    let first = lab.agent_join(home.path(), "rejoining").await.unwrap();
    let again = lab.agent_join(home.path(), "rejoining").await.unwrap();
    assert_eq!(again.machine, first.machine);
    assert_ne!(again.credential, first.credential);

    let elsewhere = support::TempDir::new("agent-elsewhere");
    let refused = lab
        .agent_join(elsewhere.path(), "rejoining")
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("already has this physical identity"),
        "{refused}"
    );
    let machines = lab.viewer.pool_machines().await.unwrap().machines;
    assert_eq!(machines.len(), 1);
    // Readers see a fingerprint of the identity, not the identity.
    assert!(machines[0].machine.identity.starts_with("sha256:"));
    let operator_reads = lab.operator.pool_machines().await.unwrap().machines;
    assert_ne!(operator_reads[0].machine.identity, again.identity);
}

/// Cancelling a task whose attempt was handed to the machine but not
/// started yet: the start is refused, nothing runs, and the task ends
/// cancelled.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_during_dispatch_runs_nothing() {
    let lab = Lab::start("cancel-dispatch").await;
    let (machine, _beating) = beating(&lab, support::registration("dispatched")).await;
    let id = lab.submit(&Program::default().task("handed-out")).await;
    let work = machine.next_work(SOON).await;
    assert_eq!(lab.task(id).await.task.state, TaskState::Dispatched);

    let cancelling = lab.operator.cancel_task(id).await.unwrap();
    assert_eq!(cancelling.task.state, TaskState::Cancelling);
    let started = machine.start(work.attempt).await.unwrap();
    assert!(!started.run, "a cancelled attempt was allowed to start");
    let done = lab.until_state(id, TaskState::Cancelled, SOON).await;
    assert!(done
        .attempts
        .iter()
        .all(|attempt| attempt.started_unix.is_none()));
    assert!(machine.work(0).await.unwrap().is_none());
    lab.until_machine(machine.machine, "free again", SOON, |view| {
        view.attempts == 0
    })
    .await;
}

/// Cancelling a task whose attempt is uncertain (its machine went silent):
/// nobody knows whether it stopped, so the task ends `cancel_uncertain`
/// once the lease and its margin pass, and never runs again.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_while_uncertain_ends_cancel_uncertain() {
    let lab = Lab::start("cancel-uncertain").await;
    let machine = Scripted::join(&lab, support::registration("silent")).await;
    let beating = machine.keep_beating();
    online(&lab, machine.machine).await;
    let mut request = Program::default().task("silent");
    request.retry = paapeos_core::pool::RetryPolicy::Idempotent;
    let id = lab.submit(&request).await;
    let work = machine.next_work(SOON).await;
    assert!(machine.start(work.attempt).await.unwrap().run);

    // The machine goes silent.
    drop(beating);
    lab.until_state(id, TaskState::Uncertain, SOON).await;
    let cancelling = lab.operator.cancel_task(id).await.unwrap();
    assert_eq!(cancelling.task.state, TaskState::Cancelling);
    let ended = lab.until_state(id, TaskState::CancelUncertain, SOON).await;
    assert_eq!(
        ended.attempts.len(),
        1,
        "it ran again: {:#?}",
        ended.attempts
    );
    // Later, still the same: final.
    tokio::time::sleep(Duration::from_secs(lab.clocks.margin + 1)).await;
    let later = lab.task(id).await;
    assert_eq!(later.task.state, TaskState::CancelUncertain);
    assert_eq!(later.attempts.len(), 1);
}

/// A task that requires its limits enforced, where no runner enforces
/// them (the process runner only enforces time): it waits, with the reason,
/// and never runs unenforced.
#[tokio::test(flavor = "multi_thread")]
async fn required_isolation_with_no_capable_machine_waits_with_a_reason() {
    let lab = Lab::start("isolation").await;
    let agent = RealAgent::join(&lab, &lab.url(), "unenforced", |_| {}).await;
    online(&lab, agent.machine()).await;
    let mark = lab.mark("isolation.marks");
    let mut request = Program {
        mark: Some(mark.clone()),
        ..Program::default()
    }
    .task("sealed");
    request.requirements.isolation = Isolation::Required;
    let id = lab.submit(&request).await;
    let detail = lab
        .until_task(id, "waits with a reason", SOON, |detail| {
            detail.task.waiting.is_some() && !detail.why.is_empty()
        })
        .await;
    let why = detail.task.waiting.clone().unwrap();
    assert!(why.contains("isolation"), "{why}");
    let verdict = &detail.why[0];
    assert_eq!(verdict.machine, agent.machine());
    assert!(
        verdict.reasons.iter().any(|reason| matches!(
            reason,
            Reason::Isolation { missing } if !missing.is_empty()
        )),
        "{verdict:?}"
    );
    // Time passes and nothing runs.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let later = lab.task(id).await;
    assert_eq!(later.task.state, TaskState::Queued);
    assert!(later.attempts.is_empty());
    assert_eq!(starts(&mark), 0);
    assert_eq!(
        lab.operator.cancel_task(id).await.unwrap().task.state,
        TaskState::Cancelled
    );
    agent.stop().await.unwrap();
}

/// Two machines whose scratch space is the same storage: its free space is
/// counted once. With 10 GiB shared, an 8 GiB task on one leaves no room
/// for another 8 GiB task on the other, though each says 10 GiB is free.
#[tokio::test(flavor = "multi_thread")]
async fn a_shared_storage_group_is_not_counted_twice() {
    let lab = Lab::start("storage-group").await;
    let shared = |name: &str| {
        let mut registration = support::registration(name);
        registration.disk_bytes = 10 << 30;
        registration.storage_group = Some("shared-volume".into());
        registration
    };
    let (left, _left_beating) = beating(&lab, shared("left")).await;
    let (right, _right_beating) = beating(&lab, shared("right")).await;
    for machine in [&left, &right] {
        machine.set_free(4000, 8 << 30, 10 << 30);
    }
    let disk_task = |name: &str| {
        let mut request = Program::default().task(name);
        request.requirements.disk_bytes = 8 << 30;
        request
    };
    let first = lab.submit(&disk_task("first")).await;
    let placed = lab
        .until_task(first, "reserved", SOON, |detail| {
            !detail.attempts.is_empty()
        })
        .await;
    let on = placed.attempts[0].machine;
    let other = if on == left.machine {
        right.machine
    } else {
        left.machine
    };

    let second = lab.submit(&disk_task("second")).await;
    let detail = lab
        .until_task(second, "waits for disk", SOON, |detail| {
            detail.task.waiting.is_some() && detail.why.len() == 2
        })
        .await;
    let verdict = detail
        .why
        .iter()
        .find(|verdict| verdict.machine == other)
        .unwrap();
    assert!(
        verdict.reasons.iter().any(|reason| matches!(
            reason,
            Reason::Insufficient {
                resource: Resource::Disk,
                ..
            }
        )),
        "the other member counted the shared space again: {verdict:?}"
    );
    assert!(detail.attempts.is_empty());
    assert_eq!(lab.machine(other).await.available.disk_bytes, 2 << 30);
}

/// Waiting tasks climb one priority class every `aging_seconds`, so a batch
/// task that waited long enough goes before an interactive one submitted
/// later; a fresh batch task still goes last.
#[tokio::test(flavor = "multi_thread")]
async fn priority_ages_so_batch_work_is_never_starved() {
    let lab = Lab::start_with(
        "aging",
        LabOptions {
            clocks: Clocks {
                aging: 1,
                ..Clocks::default()
            },
            ..LabOptions::default()
        },
    )
    .await;
    let task = |name: &str, priority: Priority| {
        let mut request = Program::default().task(name);
        request.priority = priority;
        request
    };
    let old_batch = lab.submit(&task("old-batch", Priority::Batch)).await;
    // Two classes to climb: wait for it to be interactive by age.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let interactive = lab
        .submit(&task("interactive", Priority::Interactive))
        .await;
    let new_batch = lab.submit(&task("new-batch", Priority::Batch)).await;

    // A machine with one slot comes: the queue is placed in its order.
    let mut registration = support::registration("one-slot");
    registration.allocatable = Some(paapeos_core::pool::Allocatable {
        cpu_millis: 4000,
        memory_bytes: 8 << 30,
        disk_bytes: 100 << 30,
        max_tasks: 1,
    });
    let (machine, _beating) = beating(&lab, registration).await;
    let mut order: Vec<TaskId> = Vec::new();
    for _ in 0..3 {
        let work = machine.next_work(SOON).await;
        assert!(machine.start(work.attempt).await.unwrap().run);
        machine.report(work.attempt, success()).await.unwrap();
        order.push(work.attempt.task);
    }
    assert_eq!(order, [old_batch, interactive, new_batch]);
}

/// Submitting again with the same idempotency key returns the first task
/// and creates nothing; the same key with another request is refused.
#[tokio::test(flavor = "multi_thread")]
async fn an_idempotency_key_sent_again_returns_the_first_task() {
    let lab = Lab::start("idempotency").await;
    let mut request = Program::default().task("keyed");
    request.idempotency_key = Some("nightly-2026-12-15".into());
    let first = lab.operator.submit_task(&request).await.unwrap();
    let again = lab.operator.submit_task(&request).await.unwrap();
    assert!(!first.replayed);
    assert!(again.replayed);
    assert_eq!(again.task.id, first.task.id);

    let mut other = request.clone();
    other.name = "something-else".into();
    assert_eq!(
        refusal(lab.operator.submit_task(&other).await),
        PoolRefusalKind::Conflict
    );
    let tasks = lab
        .viewer
        .tasks(paapeos_client::TaskQuery::default())
        .await
        .unwrap()
        .tasks;
    assert_eq!(tasks.len(), 1, "{tasks:#?}");
}

/// A hot phone is given nothing and the task says why; once it has cooled
/// it takes the task.
#[tokio::test(flavor = "multi_thread")]
async fn a_hot_phone_waits_with_why_and_runs_once_it_is_cool() {
    let program = support::toml_string(&support::program_path());
    let options = LabOptions {
        extra: format!("[pool.profiles.small]\ncommands = [{program}]\nphones = \"allowed\"\n"),
        ..LabOptions::default()
    };
    let lab = Lab::start_with("hot-phone", options).await;
    let mut registration = support::registration("phone");
    registration.phone = true;
    let machine = Scripted::join(&lab, registration).await;
    let at = |celsius: i32| Power {
        battery_percent: Some(80),
        charging: Some(true),
        temperature_millicelsius: Some(celsius * 1000),
        throttled: false,
    };
    machine.set_power(Some(at(47)));
    let _beating = machine.keep_beating();
    online(&lab, machine.machine).await;

    let mut request = Program::default().task("small");
    request.profile = "small".into();
    let task = lab.submit(&request).await;
    let waiting = lab
        .until_task(task, "waits for the phone to cool", SOON, |detail| {
            detail.task.waiting.is_some() && !detail.why.is_empty()
        })
        .await;
    assert_eq!(
        waiting.why[0].reasons,
        [Reason::Hot {
            millicelsius: Some(47_000)
        }]
    );
    assert!(machine.work(0).await.unwrap().is_none());

    machine.set_power(Some(at(30)));
    assert_eq!(machine.next_work(SOON).await.attempt.task, task);
}
