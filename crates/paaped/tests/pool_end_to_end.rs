//! The machine pool end to end: the real `paaped` binary with the pool on,
//! the real agent joining with a single-use enrolment token, tasks
//! submitted through the API by an operator, and the acceptance tests of
//! the pool's contracts (A1 to A4 of ADR 9), each against the running
//! server.
//!
//! The tasks run this test binary itself (see [`support::task_program`]),
//! so they need no shell and behave the same on every system.

mod support;

use clap::Parser as _;
use paapeos_cli::args::Cli;
use paapeos_cli::commands::execute;
use paapeos_cli::config::{Environment, Settings, UserConfig};
use paapeos_core::api::pool::{BundlePiece, PoolRefusalKind};
use paapeos_core::model::AuditOutcome;
use paapeos_core::pool::{
    Allocatable, AttemptState, Connectivity, Digest, Input, Reason, Resource, RetryPolicy,
    TaskRequest, TaskSpec, TaskState,
};
use sha2::{Digest as _, Sha256};
use std::time::{Duration, Instant};
use support::{
    eventually, marks, starts, success, ticks, Lab, LabOptions, Program, Proxy, RealAgent, Scripted,
};

/// What tasks run; nothing unless an agent runs it as a task.
#[test]
#[ignore = "the program of the pool's tasks, run by the agent"]
fn task_program() {
    support::task_program();
}

const SOON: Duration = Duration::from_secs(30);

/// Waits until the machine is online for the scheduler.
async fn online(lab: &Lab, machine: paapeos_core::pool::MachineId) {
    lab.until_machine(machine, "online", SOON, |view| {
        view.connectivity == Connectivity::Online
    })
    .await;
}

/// A real heartbeat supplies the map. No credentials, machine identity
/// or labels are required by the read-only topology API.
#[tokio::test(flavor = "multi_thread")]
async fn topology_reads_a_real_agent_without_inventory() {
    let lab = Lab::start("topology").await;
    let agent = RealAgent::join(&lab, &lab.url(), "map-machine", |_| {}).await;
    online(&lab, agent.machine()).await;
    let snapshot = lab.machine(agent.machine()).await;
    let map: paapeos_core::topology::Topology =
        lab.viewer.get("api/v1/infra/topology").await.unwrap();
    let machine = map
        .devices
        .iter()
        .find(|d| d.name == "map-machine")
        .unwrap();
    assert!(machine.sources.contains("pool"));
    assert_eq!(machine.health, paapeos_core::model::Health::Up);
    for nic in snapshot.machine.sample.unwrap().interfaces {
        assert!(map
            .devices
            .iter()
            .any(|d| d.kind == "interface" && d.caption == nic.name));
        assert!(map
            .devices
            .iter()
            .any(|d| d.kind == "address" && d.caption == nic.address.to_string()));
    }
    agent.stop().await.unwrap();
}

// ------------------------------------------------------------ first proofs

/// A machine joins with a single-use token, an operator submits a task, the
/// scheduler places it, the agent runs it, and its output (with the
/// sensitive value hidden) and its single successful attempt can be read.
#[tokio::test(flavor = "multi_thread")]
async fn a_machine_joins_and_runs_a_task_end_to_end() {
    let lab = Lab::start("first").await;
    let agent = RealAgent::join(&lab, &lab.url(), "first-machine", |_| {}).await;
    online(&lab, agent.machine()).await;

    // The token was spent: it cannot make a second machine.
    let machines = lab.viewer.pool_machines().await.unwrap();
    assert!(machines.enabled);
    assert_eq!(machines.machines.len(), 1);

    let mark = lab.mark("first.marks");
    let request = Program {
        mark: Some(mark.clone()),
        print: Some("hello from the pool".into()),
        secret: Some("s3cret-value-0451".into()),
        ..Program::default()
    }
    .task("hello");
    let id = lab.submit(&request).await;
    let done = lab.until_state(id, TaskState::Succeeded, SOON).await;

    assert_eq!(done.attempts.len(), 1);
    let attempt = &done.attempts[0];
    assert_eq!(attempt.state, AttemptState::Succeeded);
    assert_eq!(attempt.machine, agent.machine());
    assert_eq!(attempt.exit_code, Some(0));
    assert_eq!(starts(&mark), 1, "{:?}", marks(&mark));
    // The read API never shows a sensitive value.
    let shown = serde_json::to_string(&done.task).unwrap();
    assert!(!shown.contains("s3cret-value-0451"), "{shown}");
    // Its output, hidden where it printed the value.
    let output = lab.output(id).await;
    assert!(output.contains("hello from the pool"), "{output}");
    assert!(output.contains(&format!("done {id} 1")), "{output}");
    assert!(!output.contains("s3cret-value-0451"), "{output}");
    assert!(output.contains("[redacted]"), "{output}");
    // Who did what is in the audit log.
    let audit = lab.audit().await;
    assert!(audit
        .iter()
        .any(|event| event.action == "pool.task.submit" && event.actor == "operator"));
    assert!(audit.iter().any(|event| event.action == "pool.join"));
    // What the machine held is free again.
    let machine = lab
        .until_machine(agent.machine(), "idle", SOON, |view| view.attempts == 0)
        .await;
    assert_eq!(
        machine.available.tasks,
        machine.machine.allocatable.max_tasks
    );
    agent.stop().await.unwrap();
}

/// Two machines that offer different capacity; a task that only fits one
/// goes there, and the API says why it did not go to the other.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_goes_to_the_only_machine_with_room_for_it() {
    let lab = Lab::start("two").await;
    let small = RealAgent::join_offering(&lab, &lab.url(), "small", |registration| {
        registration.allocatable = Some(Allocatable {
            cpu_millis: u64::from(registration.cpu_cores) * 1000,
            memory_bytes: 32 << 20,
            disk_bytes: registration.disk_bytes,
            max_tasks: 4,
        });
    })
    .await;
    let large = RealAgent::join(&lab, &lab.url(), "large", |_| {}).await;
    online(&lab, small.machine()).await;
    online(&lab, large.machine()).await;

    let mark = lab.mark("two.marks");
    let mut request = Program {
        mark: Some(mark.clone()),
        ..Program::default()
    }
    .task("needs-memory");
    request.requirements.memory_bytes = 256 << 20;
    let id = lab.submit(&request).await;
    let done = lab.until_state(id, TaskState::Succeeded, SOON).await;

    assert_eq!(done.attempts.len(), 1);
    assert_eq!(done.attempts[0].machine, large.machine());
    assert_eq!(starts(&mark), 1);
    let small_verdict = done
        .why
        .iter()
        .find(|verdict| verdict.machine == small.machine())
        .expect("a verdict on the small machine");
    assert!(
        small_verdict.reasons.iter().any(|reason| matches!(
            reason,
            Reason::TooSmall {
                resource: Resource::Memory,
                ..
            }
        )),
        "{small_verdict:?}"
    );
    let large_verdict = done
        .why
        .iter()
        .find(|verdict| verdict.machine == large.machine())
        .expect("a verdict on the large machine");
    assert!(large_verdict.reasons.is_empty() && large_verdict.score.is_some());
    small.stop().await.unwrap();
    large.stop().await.unwrap();
}

/// The operator's policy holds end to end: a program the profile does not
/// list is refused and audited; a machine that says of itself what an
/// operator's label says is not trusted by a profile that requires that
/// label, until an operator gives it the label.
#[tokio::test(flavor = "multi_thread")]
async fn the_profile_decides_what_runs_and_self_labels_are_not_trusted() {
    let lab = Lab::start_with(
        "policy",
        LabOptions {
            extra: format!(
                "[pool.profiles.trusted]\ncommands = [{}]\nmachine_labels = {{ trust = \"builds\" }}\n",
                support::toml_string(&support::program_path())
            ),
            ..LabOptions::default()
        },
    )
    .await;

    // A program the profile does not list.
    let mut other = Program::default().task("not-allowed");
    other.spec = TaskSpec::Process(paapeos_core::pool::ProcessSpec::new("rm"));
    assert_eq!(
        support::refusal(lab.operator.submit_task(&other).await),
        PoolRefusalKind::Policy
    );
    assert!(lab.audit().await.iter().any(|event| {
        event.action == "pool.task.submit" && matches!(event.outcome, AuditOutcome::Refused(_))
    }));
    // A viewer may not submit at all.
    assert!(lab
        .viewer
        .submit_task(&Program::default().task("by-a-viewer"))
        .await
        .is_err());

    // A machine that claims the label for itself.
    let mut claims = support::registration("claims-trust");
    claims.labels.insert("self.trust".into(), "builds".into());
    let machine = Scripted::join(&lab, claims).await;
    let _beating = machine.keep_beating();
    online(&lab, machine.machine).await;
    let mut request = Program::default().task("trusted-only");
    request.profile = "trusted".into();
    let id = lab.submit(&request).await;
    let waiting = lab
        .until_task(id, "waits for a trusted machine", SOON, |detail| {
            !detail.why.is_empty()
        })
        .await;
    assert!(
        waiting.why[0].reasons.iter().any(|reason| matches!(
            reason,
            Reason::Label { key, has: None, .. } if key == "trust"
        )),
        "{waiting:?}"
    );
    assert!(machine.work(1).await.unwrap().is_none());
    // An operator cannot set a label under `self.` either.
    assert!(lab
        .operator
        .set_machine_labels(
            machine.machine,
            std::collections::BTreeMap::from([("self.trust".to_string(), "builds".to_string())]),
        )
        .await
        .is_err());

    // The operator trusts it: now it takes the task.
    lab.operator
        .set_machine_labels(
            machine.machine,
            std::collections::BTreeMap::from([("trust".to_string(), "builds".to_string())]),
        )
        .await
        .unwrap();
    let work = machine.next_work(SOON).await;
    assert_eq!(work.attempt.task, id);
}

// ---------------------------------------------------------- A1: partition

/// Starts a lab with a machine behind a relay that can be cut, a long task
/// running there with `retry`, and a second machine the server reaches.
async fn partitioned(
    tag: &str,
    retry: RetryPolicy,
) -> (
    Lab,
    Proxy,
    RealAgent,
    RealAgent,
    paapeos_core::pool::TaskId,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let lab = Lab::start(tag).await;
    let proxy = Proxy::to(lab.port()).await;
    let cut_off = RealAgent::join(&lab, &proxy.url(), "cut-off", |_| {}).await;
    online(&lab, cut_off.machine()).await;
    let mark = lab.mark("partition.marks");
    let tick_file = lab.mark("partition.ticks");
    let mut request = Program {
        mark: Some(mark.clone()),
        ticks: Some(tick_file.clone()),
        sleep_ms: 120_000,
        sleep_first_only: true,
        ..Program::default()
    }
    .task("partitioned");
    request.retry = retry;
    request.max_attempts = 3;
    let id = lab.submit(&request).await;
    let running = lab.until_state(id, TaskState::Running, SOON).await;
    assert_eq!(running.attempts[0].machine, cut_off.machine());
    eventually("the first attempt to tick", SOON, || async {
        (ticks(&tick_file) > 2).then_some(())
    })
    .await;
    // Only now does a machine the server reaches join.
    let reachable = RealAgent::join(&lab, &lab.url(), "reachable", |_| {}).await;
    online(&lab, reachable.machine()).await;
    (lab, proxy, cut_off, reachable, id, mark, tick_file)
}

/// Waits until a ticking program stopped ticking: it was killed.
async fn stops_ticking(file: &std::path::Path, within: Duration) {
    let deadline = Instant::now() + within;
    loop {
        let before = ticks(file);
        tokio::time::sleep(Duration::from_millis(700)).await;
        if ticks(file) == before {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the cut-off attempt still runs after {within:?}"
        );
    }
}

/// Waits for a task to reach `end`, recording every state seen on the way.
async fn states_until(
    lab: &Lab,
    id: paapeos_core::pool::TaskId,
    end: TaskState,
) -> (Vec<TaskState>, paapeos_core::api::pool::TaskDetail) {
    let mut seen = Vec::new();
    let deadline = Instant::now() + SOON;
    loop {
        let detail = lab.task(id).await;
        if seen.last() != Some(&detail.task.state) {
            seen.push(detail.task.state);
        }
        if detail.task.state == end {
            return (seen, detail);
        }
        assert!(
            Instant::now() < deadline,
            "task {id} never got to {end}; it went through {seen:?}\n{}",
            lab.server_log()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// A1, `idempotent`: the agent loses the server mid-task and kills its
/// process when its lease runs out; the server holds the attempt uncertain
/// (never failed) until the lease and its margin pass, then runs the task
/// on the other machine; the cut-off attempt's late results are refused
/// and audited.
#[tokio::test(flavor = "multi_thread")]
async fn a1_a_partition_runs_an_idempotent_task_again_elsewhere_and_refuses_the_late_result() {
    let (lab, proxy, cut_off, reachable, id, mark, tick_file) =
        partitioned("a1-idempotent", RetryPolicy::Idempotent).await;
    let first = lab.task(id).await.attempts[0].reference();

    proxy.cut();
    // The agent cannot renew the lease: it kills the whole process.
    stops_ticking(&tick_file, Duration::from_secs(lab.clocks.lease + 10)).await;
    let (seen, done) = states_until(&lab, id, TaskState::Succeeded).await;
    assert!(seen.contains(&TaskState::Uncertain), "{seen:?}");
    assert!(!seen.contains(&TaskState::Failed), "{seen:?}");
    assert_eq!(done.attempts.len(), 2);
    assert_eq!(done.attempts[0].machine, cut_off.machine());
    assert_eq!(done.attempts[0].state, AttemptState::Expired);
    assert_eq!(done.attempts[1].machine, reachable.machine());
    assert_eq!(done.attempts[1].state, AttemptState::Succeeded);
    assert_eq!(starts(&mark), 2, "{:?}", marks(&mark));

    // The partition heals: the agent reports its fenced attempt, too late.
    proxy.heal();
    let refused = eventually("the late report to be refused", SOON, || async {
        lab.audit().await.into_iter().find(|event| {
            event.action == "pool.attempt.report"
                && event.target.contains(&first.to_string())
                && matches!(event.outcome, AuditOutcome::Refused(_))
        })
    })
    .await;
    assert!(refused.actor.contains("cut-off"), "{refused:?}");
    // A late success, sent on purpose with the machine's own credential, is
    // refused as well and changes nothing.
    let late = support::machine_client(&lab, &cut_off.state.credential)
        .pool_report(&paapeos_core::api::pool::ReportRequest {
            attempt: first,
            outcome: success(),
        })
        .await;
    assert_eq!(
        support::refusal(late),
        paapeos_core::api::pool::PoolRefusalKind::NotCurrent
    );
    let after = lab.task(id).await;
    assert_eq!(after.task.state, TaskState::Succeeded);
    assert_eq!(after.attempts.len(), 2);
    assert_eq!(after.attempts[0].state, AttemptState::Expired);
    cut_off.stop().await.unwrap();
    reachable.stop().await.unwrap();
}

/// A1, `never`: the same partition leaves the task `attempt_uncertain` for
/// an operator; it never runs again by itself, the late result changes
/// nothing, and only an operator's retry runs it again.
#[tokio::test(flavor = "multi_thread")]
async fn a1_a_partition_leaves_a_never_task_uncertain_for_an_operator() {
    let (lab, proxy, cut_off, reachable, id, mark, tick_file) =
        partitioned("a1-never", RetryPolicy::Never).await;

    proxy.cut();
    stops_ticking(&tick_file, Duration::from_secs(lab.clocks.lease + 10)).await;
    let (seen, waiting) = states_until(&lab, id, TaskState::AttemptUncertain).await;
    assert!(seen.contains(&TaskState::Uncertain), "{seen:?}");
    assert_eq!(waiting.attempts.len(), 1);
    assert_eq!(waiting.attempts[0].state, AttemptState::Expired);
    // Time passes; it still waits, and the other machine stays idle.
    tokio::time::sleep(Duration::from_secs(lab.clocks.lease + lab.clocks.margin)).await;
    let still = lab.task(id).await;
    assert_eq!(still.task.state, TaskState::AttemptUncertain);
    assert_eq!(still.attempts.len(), 1);
    assert_eq!(lab.machine(reachable.machine()).await.attempts, 0);
    assert_eq!(starts(&mark), 1, "{:?}", marks(&mark));

    // The late report of the fenced attempt is refused.
    let first = still.attempts[0].reference();
    proxy.heal();
    eventually("the late report to be refused", SOON, || async {
        lab.audit().await.into_iter().find(|event| {
            event.action == "pool.attempt.report"
                && event.target.contains(&first.to_string())
                && matches!(event.outcome, AuditOutcome::Refused(_))
        })
    })
    .await;
    assert_eq!(lab.task(id).await.task.state, TaskState::AttemptUncertain);

    // The operator leaves the recovered machine drained while deciding
    // what to do with its uncertain attempt. The other machine has been
    // polling throughout the partition and can take the explicit retry.
    lab.operator
        .drain_machine(cut_off.machine(), true)
        .await
        .unwrap();
    // An operator decides to run it again, knowing it may run twice.
    lab.operator.retry_task(id).await.unwrap();
    let done = lab.until_state(id, TaskState::Succeeded, SOON).await;
    assert_eq!(done.attempts.len(), 2);
    assert_eq!(done.attempts[1].machine, reachable.machine());
    assert_eq!(starts(&mark), 2, "{:?}", marks(&mark));
    cut_off.stop().await.unwrap();
    reachable.stop().await.unwrap();
}

// ----------------------------------------------------- A2: double booking

/// A2, as `paaped` composes it: two schedulers over the same redb file (two
/// servers sharing one store, or two passes) race for one free slot, over
/// and over; exactly one reservation wins each time.
#[tokio::test(flavor = "multi_thread")]
async fn a2_two_schedulers_over_one_free_slot_book_it_once() {
    use paapeos_app::pool::Pool;
    use paapeos_core::api::pool::{
        CreateEnrolment, HeartbeatRequest, JoinRequest, ReportRequest, SessionRequest,
        StartRequest, WorkRequest,
    };
    use paapeos_core::model::{Principal, Role};
    use paapeos_core::pool::{PoolSettings, Profile, Sample};
    use paapeos_core::ports::SystemClock;
    use std::sync::Arc;

    let dir = support::TempDir::new("a2");
    let stores = paapeos_store::open(&paapeos_store::StateSettings {
        path: Some(dir.path().join("state.redb")),
        history_days: 0,
        sample_seconds: 60,
    })
    .unwrap();
    let mut settings = PoolSettings {
        enabled: true,
        ..PoolSettings::default()
    };
    settings.profiles.insert(
        support::PROFILE.into(),
        Profile {
            commands: vec![support::program_path()],
            ..Profile::default()
        },
    );
    let scheduler = |_: u8| {
        Arc::new(Pool::new(
            stores.pool.clone(),
            stores.audit.clone(),
            Arc::new(SystemClock),
            settings.clone(),
        ))
    };
    let (one, two) = (scheduler(1), scheduler(2));
    let operator = Principal {
        name: "operator".into(),
        role: Role::Operator,
    };

    // One machine with one slot.
    let token = one
        .create_enrolment(&operator, CreateEnrolment::default())
        .await
        .unwrap()
        .token;
    let mut registration = support::registration("one-slot");
    registration.allocatable = Some(Allocatable {
        cpu_millis: 4000,
        memory_bytes: 8 << 30,
        disk_bytes: 100 << 30,
        max_tasks: 1,
    });
    let joined = one
        .join(JoinRequest {
            token,
            registration: registration.clone(),
            credential: None,
        })
        .await
        .unwrap();
    let machine = joined.machine;
    let incarnation = two
        .open_session(machine, SessionRequest { registration })
        .await
        .unwrap()
        .incarnation;
    for (round, seq) in (0..10).zip(1u64..) {
        one.heartbeat(
            machine,
            HeartbeatRequest {
                incarnation,
                sample: Sample {
                    seq,
                    cpu_free_millis: 4000,
                    memory_free_bytes: 8 << 30,
                    disk_free_bytes: 100 << 30,
                    ..Sample::default()
                },
                held: Vec::new(),
                packages: None,
                maintenance: None,
                network: None,
            },
        )
        .await
        .unwrap();
        for name in ["left", "right"] {
            let request = Program::default().task(&format!("{name}-{round}"));
            one.submit(&operator, request).await.unwrap();
        }
        let (a, b) = tokio::join!(one.tick(), two.tick());
        let placed = a.unwrap().placed + b.unwrap().placed;
        assert_eq!(placed, 1, "round {round}: two schedulers booked one slot");
        let held = stores.pool.active_attempts().await.unwrap();
        assert_eq!(held.len(), 1, "round {round}: {held:?}");

        // The winner runs and frees the slot; the loser's task is placed in
        // the next round, alone.
        let work = two
            .work(
                machine,
                WorkRequest {
                    incarnation,
                    wait_seconds: 0,
                },
            )
            .await
            .unwrap()
            .work
            .expect("the reserved attempt");
        assert!(
            one.start(
                machine,
                StartRequest {
                    attempt: work.attempt
                }
            )
            .await
            .unwrap()
            .run
        );
        two.report(
            machine,
            ReportRequest {
                attempt: work.attempt,
                outcome: success(),
            },
        )
        .await
        .unwrap();
        let (a, b) = tokio::join!(one.tick(), two.tick());
        assert_eq!(a.unwrap().placed + b.unwrap().placed, 1, "round {round}");
        let work = one
            .work(
                machine,
                WorkRequest {
                    incarnation,
                    wait_seconds: 0,
                },
            )
            .await
            .unwrap()
            .work
            .expect("the other task");
        assert!(
            two.start(
                machine,
                StartRequest {
                    attempt: work.attempt
                }
            )
            .await
            .unwrap()
            .run
        );
        one.report(
            machine,
            ReportRequest {
                attempt: work.attempt,
                outcome: success(),
            },
        )
        .await
        .unwrap();
    }
    assert!(stores.pool.active_attempts().await.unwrap().is_empty());
}

/// A2 through the server: a machine with one slot, many tasks submitted at
/// once while it heartbeats, asks for work and reports; it never runs two
/// attempts at the same time, and every task runs once.
#[tokio::test(flavor = "multi_thread")]
async fn a2_a_one_slot_machine_never_runs_two_attempts_at_once() {
    let lab = Lab::start("a2-server").await;
    let agent = RealAgent::join(&lab, &lab.url(), "one-slot", |options| {
        options.max_tasks = Some(1);
    })
    .await;
    online(&lab, agent.machine()).await;
    let mark = lab.mark("a2.marks");
    let requests: Vec<_> = (0..6)
        .map(|n| {
            Program {
                mark: Some(mark.clone()),
                sleep_ms: 300,
                ..Program::default()
            }
            .task(&format!("burst-{n}"))
        })
        .collect();
    let ids = futures::future::join_all(requests.iter().map(|request| lab.submit(request))).await;
    let watcher = {
        let viewer = lab.viewer.clone();
        let machine = agent.machine();
        tokio::spawn(async move {
            let mut most = 0;
            for _ in 0..600 {
                if let Ok(view) = viewer.pool_machine(machine).await {
                    most = most.max(view.attempts);
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            most
        })
    };
    for id in &ids {
        lab.until_state(*id, TaskState::Succeeded, Duration::from_secs(60))
            .await;
    }
    watcher.abort();
    let lines = marks(&mark);
    assert_eq!(starts(&mark), ids.len(), "{lines:?}");
    // Starts and ends alternate: never two at once.
    for pair in lines.chunks(2) {
        assert!(
            pair[0].starts_with("start ") && pair[1].starts_with("end "),
            "{lines:?}"
        );
        assert_eq!(pair[0][6..], pair[1][4..], "{lines:?}");
    }
    agent.stop().await.unwrap();
}

// ------------------------------------------------------- A3: restarts

/// A machine with one slot that speaks the protocol by hand, beating in
/// the background.
async fn scripted(lab: &Lab, name: &str) -> (Scripted, support::Beating) {
    let machine = Scripted::join(lab, support::registration(name)).await;
    let beating = machine.keep_beating();
    online(lab, machine.machine).await;
    (machine, beating)
}

/// What every restart test checks at the end: the task succeeded with one
/// attempt that started, and nothing holds the machine's capacity.
async fn ran_once(
    lab: &Lab,
    id: paapeos_core::pool::TaskId,
    machine: paapeos_core::pool::MachineId,
) {
    let done = lab.task(id).await;
    assert_eq!(done.task.state, TaskState::Succeeded);
    let started: Vec<_> = done
        .attempts
        .iter()
        .filter(|attempt| attempt.started_unix.is_some())
        .collect();
    assert_eq!(started.len(), 1, "{:#?}", done.attempts);
    lab.until_machine(machine, "with nothing reserved", SOON, |view| {
        view.attempts == 0 && view.available.tasks == view.machine.allocatable.max_tasks
    })
    .await;
}

/// A3, crash point 1: the server dies after the scheduler reserved a
/// machine's capacity, before the machine fetched the attempt.
#[tokio::test(flavor = "multi_thread")]
async fn a3_a_restart_after_a_reservation_runs_the_task_once() {
    let mut lab = Lab::start("a3-reserve").await;
    let (machine, _beating) = scripted(&lab, "reserve").await;
    let id = lab.submit(&Program::default().task("reserved")).await;
    lab.until_state(id, TaskState::Reserved, SOON).await;

    lab.restart().await;

    let work = machine.next_work(SOON).await;
    assert_eq!(work.attempt.task, id);
    assert!(machine.start(work.attempt).await.unwrap().run);
    machine.report(work.attempt, success()).await.unwrap();
    ran_once(&lab, id, machine.machine).await;
}

/// A3, crash point 2: the server dies after it handed the attempt to the
/// machine, before the machine asked to start it.
#[tokio::test(flavor = "multi_thread")]
async fn a3_a_restart_after_a_dispatch_runs_the_task_once() {
    let mut lab = Lab::start("a3-dispatch").await;
    let (machine, _beating) = scripted(&lab, "dispatch").await;
    let id = lab.submit(&Program::default().task("dispatched")).await;
    let work = machine.next_work(SOON).await;
    assert_eq!(lab.task(id).await.task.state, TaskState::Dispatched);

    lab.restart().await;

    // The same attempt starts after the restart; a second fetch hands out
    // nothing new.
    assert!(machine.start(work.attempt).await.unwrap().run);
    assert!(machine.work(0).await.unwrap().is_none());
    machine.report(work.attempt, success()).await.unwrap();
    ran_once(&lab, id, machine.machine).await;
}

/// A3, crash point 3, with the real agent: the server dies while the
/// attempt runs; the attempt ends while the server is down, and its result
/// reaches the server once it is back.
#[tokio::test(flavor = "multi_thread")]
async fn a3_a_restart_while_the_attempt_runs_keeps_its_result() {
    let mut lab = Lab::start("a3-running").await;
    let agent = RealAgent::join(&lab, &lab.url(), "running", |_| {}).await;
    online(&lab, agent.machine()).await;
    let mark = lab.mark("a3-running.marks");
    let id = lab
        .submit(
            &Program {
                mark: Some(mark.clone()),
                sleep_ms: 1500,
                ..Program::default()
            }
            .task("running"),
        )
        .await;
    lab.until_state(id, TaskState::Running, SOON).await;
    eventually("the program to start", SOON, || async {
        (starts(&mark) == 1).then_some(())
    })
    .await;

    lab.kill().await;
    eventually(
        "the program to end while the server is down",
        SOON,
        || async {
            marks(&mark)
                .iter()
                .any(|line| line.starts_with("end "))
                .then_some(())
        },
    )
    .await;
    lab.restart().await;

    lab.until_state(id, TaskState::Succeeded, SOON).await;
    ran_once(&lab, id, agent.machine()).await;
    assert_eq!(starts(&mark), 1);
    assert!(lab.output(id).await.contains(&format!("done {id} 1")));
    agent.stop().await.unwrap();
}

/// A3, crash point 4, with the real agent: the result is on its way and the
/// server dies before storing it (the request is swallowed, then the
/// server is killed). The agent sends it again to the restarted server,
/// which takes it once.
#[tokio::test(flavor = "multi_thread")]
async fn a3_a_restart_before_the_result_is_stored_keeps_it() {
    let mut lab = Lab::start("a3-report").await;
    let proxy = Proxy::to(lab.port()).await;
    let agent = RealAgent::join(&lab, &proxy.url(), "reporting", |_| {}).await;
    online(&lab, agent.machine()).await;
    let mut trapped = proxy.trap("/api/v1/pool/attempts/report");
    let mark = lab.mark("a3-report.marks");
    let id = lab
        .submit(
            &Program {
                mark: Some(mark.clone()),
                sleep_ms: 200,
                ..Program::default()
            }
            .task("reporting"),
        )
        .await;
    tokio::time::timeout(SOON, async {
        while !*trapped.borrow_and_update() {
            trapped.changed().await.unwrap();
        }
    })
    .await
    .expect("the report to be sent");
    assert_eq!(lab.task(id).await.task.state, TaskState::Running);

    lab.restart().await;
    proxy.heal();

    lab.until_state(id, TaskState::Succeeded, SOON).await;
    ran_once(&lab, id, agent.machine()).await;
    assert_eq!(starts(&mark), 1);
    agent.stop().await.unwrap();
}

// ------------------------------------------------------------ A4: inputs

/// A tar archive holding one file.
fn bundle(name: &str, content: &str) -> Vec<u8> {
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(content.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    archive
        .append_data(&mut header, name, content.as_bytes())
        .unwrap();
    archive.into_inner().unwrap()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A4: the agent checks an input bundle against its digest before anything
/// runs. A tampered bundle is refused and the task fails without another
/// attempt, though it allowed three; the genuine bundle runs.
#[tokio::test(flavor = "multi_thread")]
async fn a4_a_tampered_bundle_is_refused_before_anything_runs() {
    let lab = Lab::start("a4").await;
    let agent = RealAgent::join(&lab, &lab.url(), "inputs", |_| {}).await;
    online(&lab, agent.machine()).await;
    std::fs::create_dir_all(agent.bundles()).unwrap();

    let genuine = bundle("input.txt", "the genuine input");
    let digest = sha256_hex(&genuine);
    let tampered = bundle("input.txt", "a tampered input!");
    assert_ne!(sha256_hex(&tampered), digest);
    std::fs::write(
        agent.bundles().join(format!("sha256-{digest}.tar")),
        &tampered,
    )
    .unwrap();

    let mark = lab.mark("a4.marks");
    let program = Program {
        mark: Some(mark.clone()),
        read: Some("input.txt".into()),
        ..Program::default()
    };
    let mut request = program.task("tampered");
    request.inputs = vec![Input::Bundle {
        digest: format!("sha256:{digest}").parse::<Digest>().unwrap(),
        path: None,
    }];
    request.retry = RetryPolicy::Idempotent;
    request.max_attempts = 3;
    let id = lab.submit(&request).await;
    let failed = lab.until_state(id, TaskState::Failed, SOON).await;
    assert_eq!(failed.attempts.len(), 1, "{:#?}", failed.attempts);
    assert_eq!(failed.attempts[0].state, AttemptState::Refused);
    let reason = failed.attempts[0].reason.clone().unwrap_or_default();
    assert!(reason.contains("does not match"), "{reason}");
    assert_eq!(starts(&mark), 0, "the program ran: {:?}", marks(&mark));

    // The genuine bundle under its own name runs, and the task reads it.
    std::fs::write(
        agent.bundles().join(format!("sha256-{digest}.tar")),
        &genuine,
    )
    .unwrap();
    let id = lab
        .submit(&{
            let mut again = request.clone();
            again.name = "genuine".into();
            again
        })
        .await;
    lab.until_state(id, TaskState::Succeeded, SOON).await;
    let output = lab.output(id).await;
    assert!(
        output.contains("read input.txt: the genuine input"),
        "{output}"
    );
    assert_eq!(starts(&mark), 1);
    agent.stop().await.unwrap();
}

/// A bundle the operator uploads is kept beside the state file and reaches
/// the machine whose task names it, over the real server and client.
#[tokio::test(flavor = "multi_thread")]
async fn an_uploaded_bundle_reaches_the_machine_whose_task_names_it() {
    let lab = Lab::start("bundles").await;
    let (machine, _beating) = scripted(&lab, "bundled").await;
    let archive = bundle("input.txt", "sent to the server");
    let digest: Digest = format!("sha256:{}", sha256_hex(&archive)).parse().unwrap();
    let (first, rest) = archive.split_at(archive.len() / 2);
    for (offset, piece, last) in [(0, first, false), (first.len(), rest, true)] {
        let piece_query = BundlePiece {
            offset: offset as u64,
            last,
        };
        lab.operator
            .pool_put_bundle(&digest, &piece_query, piece.to_vec())
            .await
            .unwrap();
    }
    let kept = lab.viewer.pool_bundles().await.unwrap().bundles;
    assert!(kept.len() == 1 && kept[0].complete, "{kept:#?}");

    let mut request = Program::default().task("needs-it");
    request.inputs = vec![Input::Bundle {
        digest: digest.clone(),
        path: None,
    }];
    let id = lab.submit(&request).await;
    let work = machine.next_work(SOON).await;
    assert_eq!(work.attempt.task, id);
    let mut received = Vec::new();
    machine
        .client
        .pool_get_bundle(&digest, &mut received, SOON)
        .await
        .unwrap();
    assert!(received == archive, "{} bytes came", received.len());

    assert!(lab.operator.pool_delete_bundle(&digest).await.is_err());
    assert!(machine.start(work.attempt).await.unwrap().run);
    machine.report(work.attempt, success()).await.unwrap();
    lab.operator.pool_delete_bundle(&digest).await.unwrap();
    assert!(lab.viewer.pool_bundles().await.unwrap().bundles.is_empty());
}

/// `paapeos tasks run` as the operator types it, with what `request` says
/// to run and a directory as its input; the id of the task it submitted.
async fn run_with_input_dir(
    lab: &Lab,
    request: &TaskRequest,
    input_dir: &str,
) -> paapeos_core::pool::TaskId {
    let TaskSpec::Process(process) = &request.spec else {
        panic!("a process");
    };
    let mut line: Vec<String> = [
        "paapeos",
        "--url",
        &lab.url(),
        "--token",
        support::OPERATOR_TOKEN,
        "--json",
        "tasks",
        "run",
        "--profile",
        &request.profile,
        "--name",
        &request.name,
        "--cpu",
        "10m",
        "--memory",
        "16M",
        "--disk",
        "1M",
        "--timeout",
        "2m",
        "--input-dir",
        input_dir,
    ]
    .map(String::from)
    .to_vec();
    for var in &process.env {
        let value = var.value.as_deref().unwrap_or_default();
        line.extend(["--env".into(), format!("{}={value}", var.name)]);
    }
    line.extend(["--".into(), process.command.clone()]);
    line.extend(process.args.iter().cloned());
    let cli = Cli::try_parse_from(line).expect("the arguments parse");
    let config = lab.dir.path().join("cli.toml");
    let settings = Settings::combine(
        &cli.global,
        UserConfig::load(&config).unwrap(),
        config,
        &Environment::default(),
    );
    let mut out = Vec::new();
    execute(&cli, &settings, &mut out).await.unwrap();
    let printed: serde_json::Value = serde_json::from_slice(&out).unwrap();
    paapeos_core::pool::TaskId(printed["task"]["id"].as_u64().expect("a task id"))
}

/// A directory sent with `--input-dir` reaches a machine that has no copy
/// of it: the agent downloads the bundle and the task reads it. The same
/// directory sent again is the same bundle.
#[tokio::test(flavor = "multi_thread")]
async fn a_directory_sent_with_input_dir_is_read_on_a_machine_without_a_copy() {
    let lab = Lab::start("input-dir").await;
    let agent = RealAgent::join(&lab, &lab.url(), "downloads", |_| {}).await;
    online(&lab, agent.machine()).await;
    let directory = lab.dir.path().join("project");
    std::fs::create_dir_all(directory.join("src")).unwrap();
    std::fs::write(directory.join("src/input.txt"), "sent as a directory").unwrap();
    let input_dir = format!("{}#data", directory.display());

    let program = Program {
        read: Some("data/src/input.txt".into()),
        ..Program::default()
    };
    for name in ["sent", "sent-again"] {
        let id = run_with_input_dir(&lab, &program.task(name), &input_dir).await;
        lab.until_state(id, TaskState::Succeeded, SOON).await;
        let output = lab.output(id).await;
        assert!(
            output.contains("read data/src/input.txt: sent as a directory"),
            "{output}"
        );
    }
    let kept = lab.viewer.pool_bundles().await.unwrap().bundles;
    assert_eq!(kept.len(), 1, "{kept:#?}");
    // Nothing was put in the agent's bundle directory.
    let local = std::fs::read_dir(agent.bundles()).map_or(0, |entries| entries.count());
    assert_eq!(local, 0);
    agent.stop().await.unwrap();
}

/// Uploads `archive` as the operator does, and names it in a task's inputs.
async fn uploaded(lab: &Lab, archive: &[u8]) -> (String, Vec<Input>) {
    let hex = sha256_hex(archive);
    let digest: Digest = format!("sha256:{hex}").parse().unwrap();
    let piece = BundlePiece {
        offset: 0,
        last: true,
    };
    lab.operator
        .pool_put_bundle(&digest, &piece, archive.to_vec())
        .await
        .unwrap();
    let inputs = vec![Input::Bundle { digest, path: None }];
    (hex, inputs)
}

/// A4: a downloaded bundle is checked like any other. One that the server's
/// disk has corrupted is refused before anything runs, and the task fails.
#[tokio::test(flavor = "multi_thread")]
async fn a4_a_bundle_corrupted_on_the_server_is_refused_before_anything_runs() {
    let lab = Lab::start("a4-server").await;
    let agent = RealAgent::join(&lab, &lab.url(), "downloads", |_| {}).await;
    online(&lab, agent.machine()).await;
    let (hex, inputs) = uploaded(&lab, &bundle("input.txt", "the genuine input")).await;
    let file = std::fs::read_dir(lab.dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().path().join(format!("sha256-{hex}.tar")))
        .find(|path| path.is_file())
        .expect("the bundle beside the server's state");
    std::fs::write(&file, bundle("input.txt", "a tampered input!")).unwrap();

    let mark = lab.mark("a4-server.marks");
    let mut request = Program {
        mark: Some(mark.clone()),
        read: Some("input.txt".into()),
        ..Program::default()
    }
    .task("corrupted");
    request.inputs = inputs;
    request.retry = RetryPolicy::Idempotent;
    request.max_attempts = 3;
    let id = lab.submit(&request).await;
    let failed = lab.until_state(id, TaskState::Failed, SOON).await;
    assert_eq!(failed.attempts.len(), 1, "{:#?}", failed.attempts);
    assert_eq!(failed.attempts[0].state, AttemptState::Refused);
    let reason = failed.attempts[0].reason.clone().unwrap_or_default();
    assert!(reason.contains("does not match"), "{reason}");
    assert_eq!(starts(&mark), 0, "the program ran: {:?}", marks(&mark));
    agent.stop().await.unwrap();
}

/// The server goes away while a machine downloads a bundle: nothing runs
/// and the task goes back to the queue. The agent, started again, takes it
/// and runs it.
#[tokio::test(flavor = "multi_thread")]
async fn the_server_away_during_a_download_returns_the_task_to_the_queue() {
    let lab = Lab::start("download-cut").await;
    let proxy = Proxy::to(lab.port()).await;
    let agent = RealAgent::join(&lab, &proxy.url(), "cut-download", |_| {}).await;
    online(&lab, agent.machine()).await;
    let (_, inputs) = uploaded(&lab, &bundle("input.txt", "after the cut")).await;
    let mut trapped = proxy.trap("/api/v1/pool/attempts/bundles/");

    let mark = lab.mark("download-cut.marks");
    let mut request = Program {
        mark: Some(mark.clone()),
        read: Some("input.txt".into()),
        ..Program::default()
    }
    .task("cut-download");
    request.inputs = inputs;
    let id = lab.submit(&request).await;
    tokio::time::timeout(SOON, async {
        while !*trapped.borrow_and_update() {
            trapped.changed().await.unwrap();
        }
    })
    .await
    .expect("the download to be asked for");
    proxy.heal();

    let queued = lab
        .until_task(id, "back in the queue", SOON, |detail| {
            detail.task.state == TaskState::Queued && !detail.attempts.is_empty()
        })
        .await;
    assert_eq!(queued.attempts[0].state, AttemptState::Refused);
    let reason = queued.attempts[0].reason.clone().unwrap_or_default();
    assert!(reason.contains("could not be downloaded"), "{reason}");
    assert_eq!(starts(&mark), 0, "the program ran: {:?}", marks(&mark));

    let agent = agent.restart().await;
    lab.until_state(id, TaskState::Succeeded, SOON).await;
    let output = lab.output(id).await;
    assert!(output.contains("read input.txt: after the cut"), "{output}");
    assert_eq!(starts(&mark), 1);
    agent.stop().await.unwrap();
}
