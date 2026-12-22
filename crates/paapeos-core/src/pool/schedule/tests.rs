use super::*;
use crate::pool::availability;
use crate::pool::testing::{
    machine, online, registration, task, timing, view, with_gpus, Cases, NOW,
};
use crate::pool::{
    Allocatable, ContainerSpec, Enforcement, GpuRequest, Isolation, NetworkAccess, OnBattery,
    Origin, PhoneUse, Platform, Power, PowerScope, PowerSettings, Priority, Runner, TaskSpec,
};

const GIB: u64 = 1 << 30;

fn placed(decision: &Decision) -> MachineId {
    match decision {
        Decision::Place(placement) => placement.machine,
        Decision::Wait(why) => panic!("not placed: {}", why.summary()),
    }
}

fn waits(decision: &Decision) -> &Unschedulable {
    match decision {
        Decision::Wait(why) => why,
        Decision::Place(placement) => panic!("placed on {}", placement.machine),
    }
}

fn reasons_of(decision: &Decision, id: u64) -> Vec<Reason> {
    let verdicts = match decision {
        Decision::Place(placement) => &placement.verdicts,
        Decision::Wait(why) => &why.verdicts,
    };
    verdicts
        .iter()
        .find(|verdict| verdict.machine == MachineId(id))
        .map(|verdict| verdict.reasons.clone())
        .unwrap()
}

/// Each rule on its own: a pool of one good machine (1) and one that breaks
/// the rule (2). The task goes to 1, and 2 says why it did not get it.
#[test]
fn each_filter_rejects_with_its_reason() {
    let timing = timing();
    let good = online(machine(1));
    let base = task(10, 1000, GIB);
    let held_elsewhere = |cpu, memory| {
        vec![Holding {
            machine: MachineId(2),
            attempt: AttemptKey {
                task: TaskId(99),
                generation: 1,
            },
            commitment: Commitment {
                cpu_millis: cpu,
                memory_bytes: memory,
                disk_bytes: 0,
                gpus: Vec::new(),
            },
        }]
    };

    let mut cases: Vec<(&str, Machine, Task, Vec<Holding>, Reason)> = Vec::new();
    let mut offline = online(machine(2));
    offline.last_seen_unix = NOW - timing.offline_after_seconds - 1;
    cases.push(("offline", offline, base.clone(), vec![], Reason::Offline));
    let mut stale = online(machine(2));
    stale.sample.as_mut().unwrap().received_unix = NOW - timing.stale_after_seconds - 1;
    cases.push(("stale", stale, base.clone(), vec![], Reason::Stale));
    cases.push((
        "never sampled",
        machine(2),
        base.clone(),
        vec![],
        Reason::Stale,
    ));
    cases.push((
        "draining",
        online(machine(2)).drained(true),
        base.clone(),
        vec![],
        Reason::Draining,
    ));
    let mut arm = online(machine(2));
    arm.arch = Arch::Arm64;
    let mut amd_only = base.clone();
    amd_only.requirements.arch = Some(Arch::Amd64);
    cases.push((
        "arch",
        arm,
        amd_only,
        vec![],
        Reason::Arch {
            wanted: Arch::Amd64,
            has: Arch::Arm64,
        },
    ));
    let mut mac = online(machine(2));
    mac.os = Os::Macos;
    let mut linux_only = base.clone();
    linux_only.requirements.os = Some(Os::Linux);
    cases.push((
        "os",
        mac,
        linux_only,
        vec![],
        Reason::Os {
            wanted: Os::Linux,
            has: Os::Macos,
        },
    ));
    let mut container_only = online(machine(2));
    container_only.runners = vec![Runner {
        kind: RunnerKind::Container,
        enforces: Enforcement::all(),
        platform: None,
    }];
    cases.push((
        "runner",
        container_only,
        base.clone(),
        vec![],
        Reason::Runner,
    ));
    let mut labelled = base.clone();
    labelled
        .requirements
        .labels
        .insert("zone".into(), "attic".into());
    let mut good_labelled = good.clone();
    good_labelled.labels.insert("zone".into(), "attic".into());
    let mut elsewhere = online(machine(2));
    elsewhere.labels.insert("zone".into(), "garage".into());
    cases.push((
        "label",
        elsewhere,
        labelled,
        vec![],
        Reason::Label {
            key: "zone".into(),
            wanted: "attic".into(),
            has: Some("garage".into()),
        },
    ));
    let mut small = online(machine(2));
    small.allocatable.memory_bytes = GIB / 2;
    cases.push((
        "too small",
        small,
        base.clone(),
        vec![],
        Reason::TooSmall {
            resource: Resource::Memory,
            requested: GIB,
            allocatable: GIB / 2,
        },
    ));
    cases.push((
        "insufficient",
        online(machine(2)),
        base.clone(),
        held_elsewhere(3500, 0),
        Reason::Insufficient {
            resource: Resource::Cpu,
            requested: 1000,
            available: 500,
        },
    ));
    let mut busy = online(machine(2));
    busy.allocatable.max_tasks = 1;
    cases.push((
        "slots",
        busy,
        base.clone(),
        held_elsewhere(0, 0),
        Reason::Insufficient {
            resource: Resource::Tasks,
            requested: 1,
            available: 0,
        },
    ));

    for (name, other, task, holdings, expected) in cases {
        let good = if task.requirements.labels.is_empty() {
            good.clone()
        } else {
            good_labelled.clone()
        };
        let machines = [other, good];
        let decision = schedule(&task, &view(&machines, &holdings, &timing));
        assert_eq!(placed(&decision), MachineId(1), "{name}");
        let reasons = reasons_of(&decision, 2);
        assert!(reasons.contains(&expected), "{name}: {reasons:?}");
        assert!(reasons_of(&decision, 1).is_empty(), "{name}");

        // Alone, the broken machine leaves the task waiting, with the reason.
        let alone = [machines[0].clone()];
        let decision = schedule(&task, &view(&alone, &holdings, &timing));
        let why = waits(&decision);
        assert!(why.verdicts[0].reasons.contains(&expected), "{name}");
        assert!(why.verdicts[0].score.is_none());
    }
}

#[test]
fn a_machine_that_has_not_reported_since_the_restart_takes_nothing() {
    let timing = timing();
    let machines = [online(machine(1))];
    let mut view = view(&machines, &[], &timing);
    view.reconciled_since = NOW + 1;
    let decision = schedule(&task(1, 1000, GIB), &view);
    assert_eq!(
        waits(&decision).verdicts[0].reasons,
        vec![Reason::NotReconciled]
    );
    view.reconciled_since = NOW;
    assert_eq!(placed(&schedule(&task(1, 1000, GIB), &view)), MachineId(1));
}

#[test]
fn required_isolation_only_goes_where_every_limit_is_enforced() {
    let timing = timing();
    let mut sealed = task(1, 1000, GIB);
    sealed.requirements.isolation = Isolation::Required;
    sealed.requirements.network = NetworkAccess::None;
    let mut partial = online(machine(1));
    partial.runners = vec![Runner {
        kind: RunnerKind::Process,
        enforces: Enforcement {
            cpu: true,
            memory: true,
            time: true,
            ..Enforcement::default()
        },
        platform: None,
    }];
    // No capable machine: the task waits with the reason, and never runs
    // unenforced.
    let machines = [partial.clone()];
    let decision = schedule(&sealed, &view(&machines, &[], &timing));
    assert_eq!(
        waits(&decision).verdicts[0].reasons,
        vec![Reason::Isolation {
            missing: vec![Limit::Network]
        }]
    );
    assert!(!waits(&decision).waits_for_capacity());
    // Best effort with the network allowed runs on the same machine.
    let mut relaxed = sealed.clone();
    relaxed.requirements.isolation = Isolation::BestEffort;
    relaxed.requirements.network = NetworkAccess::Allowed;
    assert_eq!(
        placed(&schedule(&relaxed, &view(&machines, &[], &timing))),
        MachineId(1)
    );
    // A machine that enforces everything takes it.
    let mut full = online(machine(2));
    full.runners = vec![Runner {
        kind: RunnerKind::Process,
        enforces: Enforcement::all(),
        platform: None,
    }];
    let machines = [partial, full];
    let decision = schedule(&sealed, &view(&machines, &[], &timing));
    assert_eq!(placed(&decision), MachineId(2));
}

/// Edge case: a task that must have no network is never run where the
/// network cannot be cut, even with `best_effort` isolation (the default):
/// it waits, with the reason.
#[test]
fn no_network_is_enforced_whatever_the_isolation() {
    use crate::pool::{Profile, TaskRequest};
    let timing = timing();
    let profile = Profile {
        commands: vec!["make".into()],
        network: Some(false),
        ..Profile::default()
    };
    let mut request = TaskRequest::new(
        "offline",
        "build",
        "sealed",
        TaskSpec::Process(crate::pool::ProcessSpec::new("make")),
    );
    request.requirements.network = NetworkAccess::None;
    let requirements = profile.admit(&request).unwrap();
    assert_eq!(requirements.isolation, Isolation::BestEffort);
    let offline = Task::new(TaskId(1), request, requirements, "operator", NOW);
    let process_only = online(machine(1));
    let machines = [process_only];
    let decision = schedule(&offline, &view(&machines, &[], &timing));
    assert_eq!(
        waits(&decision).verdicts[0].reasons,
        vec![Reason::Isolation {
            missing: vec![Limit::Network]
        }]
    );
    // A runner that cuts the network takes it.
    let mut both = online(machine(2));
    both.runners.push(Runner {
        kind: RunnerKind::Container,
        enforces: Enforcement::all(),
        platform: None,
    });
    let mut sealed_web = offline.clone();
    sealed_web.spec = TaskSpec::Container(ContainerSpec::new("registry.example.org/web:1"));
    let machines = [machines[0].clone(), both];
    assert_eq!(
        placed(&schedule(&sealed_web, &view(&machines, &[], &timing))),
        MachineId(2)
    );
}

#[test]
fn the_runner_is_chosen_to_fit_the_spec_and_the_isolation() {
    let timing = timing();
    let mut both = online(machine(1));
    both.runners = vec![
        Runner {
            kind: RunnerKind::Container,
            enforces: Enforcement::all(),
            platform: None,
        },
        Runner {
            kind: RunnerKind::Process,
            enforces: Enforcement::default(),
            platform: None,
        },
    ];
    let mut web = task(1, 1000, GIB);
    web.spec = TaskSpec::Container(ContainerSpec::new("registry.example.org/web:1"));
    let machines = [both];
    match schedule(&web, &view(&machines, &[], &timing)) {
        Decision::Place(placement) => assert_eq!(placement.runner, RunnerKind::Container),
        Decision::Wait(why) => panic!("{}", why.summary()),
    }
    match schedule(&task(2, 1000, GIB), &view(&machines, &[], &timing)) {
        Decision::Place(placement) => assert_eq!(placement.runner, RunnerKind::Process),
        Decision::Wait(why) => panic!("{}", why.summary()),
    }
}

/// A task's system and architecture are those of the runner that would run
/// it: a Mac whose container engine runs Linux in a virtual machine takes a
/// Linux container, never a Linux process, and a container of another
/// architecture waits.
#[test]
fn a_task_runs_on_the_platform_of_its_runner() {
    let timing = timing();
    let mut mac = online(machine(1));
    mac.os = Os::Macos;
    mac.arch = Arch::Arm64;
    mac.runners = vec![
        Runner {
            kind: RunnerKind::Process,
            enforces: Enforcement::default(),
            platform: None,
        },
        Runner {
            kind: RunnerKind::Container,
            enforces: Enforcement::all(),
            platform: Some(Platform {
                os: Os::Linux,
                arch: Arch::Arm64,
            }),
        },
    ];
    let machines = [mac];
    let pool = view(&machines, &[], &timing);
    let container = |id, os, arch| {
        let mut task = task(id, 1000, GIB);
        task.spec = TaskSpec::Container(ContainerSpec::new("registry.example.org/build:1"));
        task.requirements.os = os;
        task.requirements.arch = arch;
        task
    };
    let process = |id, os| {
        let mut task = task(id, 1000, GIB);
        task.requirements.os = os;
        task
    };

    let linux_container = schedule(&container(1, Some(Os::Linux), None), &pool);
    match &linux_container {
        Decision::Place(placement) => assert_eq!(placement.runner, RunnerKind::Container),
        Decision::Wait(why) => panic!("{}", why.summary()),
    }
    let arm_container = schedule(&container(2, Some(Os::Linux), Some(Arch::Arm64)), &pool);
    assert_eq!(placed(&arm_container), MachineId(1));
    assert_eq!(
        reasons_of(&schedule(&process(3, Some(Os::Linux)), &pool), 1),
        vec![Reason::Os {
            wanted: Os::Linux,
            has: Os::Macos,
        }]
    );
    match schedule(&process(4, Some(Os::Macos)), &pool) {
        Decision::Place(placement) => assert_eq!(placement.runner, RunnerKind::Process),
        Decision::Wait(why) => panic!("{}", why.summary()),
    }
    assert_eq!(
        reasons_of(&schedule(&container(5, Some(Os::Macos), None), &pool), 1),
        vec![Reason::Os {
            wanted: Os::Macos,
            has: Os::Linux,
        }]
    );
    assert_eq!(
        reasons_of(
            &schedule(&container(6, Some(Os::Windows), Some(Arch::Amd64)), &pool),
            1
        ),
        vec![
            Reason::Arch {
                wanted: Arch::Amd64,
                has: Arch::Arm64,
            },
            Reason::Os {
                wanted: Os::Windows,
                has: Os::Linux,
            },
        ]
    );
    assert_eq!(
        runner_for(&container(7, None, Some(Arch::Amd64)), &machines[0]),
        Err(Reason::Arch {
            wanted: Arch::Amd64,
            has: Arch::Arm64,
        })
    );
}

/// The cluster runner fetches no inputs: a task with inputs never goes to
/// a node that only has it, and waits with the reason `runner` instead of
/// being refused there again and again.
#[test]
fn the_cluster_runner_takes_no_task_with_inputs() {
    let timing = timing();
    let mut node = online(machine(1));
    node.runners = vec![Runner {
        kind: RunnerKind::Cluster,
        enforces: Enforcement::all(),
        platform: None,
    }];
    let mut job = task(1, 1000, GIB);
    job.spec = TaskSpec::Container(ContainerSpec::new("registry.example.org/build:1"));
    let machines = [node];
    assert_eq!(
        placed(&schedule(&job, &view(&machines, &[], &timing))),
        MachineId(1)
    );
    job.inputs = vec![crate::pool::Input::Git {
        url: "https://example.org/source.git".into(),
        commit: "a".repeat(40),
        path: None,
    }];
    let decision = schedule(&job, &view(&machines, &[], &timing));
    waits(&decision);
    assert_eq!(reasons_of(&decision, 1), vec![Reason::Runner]);
}

/// A machine that refused an attempt for want of something (git, a
/// bundle, a secret, a runner) is not given the task again while its agent
/// is at the same start, for a while at most: the task goes to another
/// machine, or waits saying why.
#[test]
fn a_machine_that_refused_a_task_is_not_given_it_again() {
    let timing = timing();
    let mut big = machine(1);
    big.cpu_cores = 16;
    big.allocatable.cpu_millis = 16_000;
    let big = online(big);
    let small = online(machine(2));
    let mut job = task(1, 1000, GIB);
    let machines = [big.clone(), small.clone()];
    assert_eq!(
        placed(&schedule(&job, &view(&machines, &[], &timing))),
        MachineId(1),
        "the bigger machine first"
    );
    job.remember(crate::pool::MachineRefusal {
        machine: MachineId(1),
        incarnation: big.incarnation,
        kind: crate::pool::RefusalKind::InputUnavailable,
        message: "git is not installed on this machine".into(),
        at_unix: NOW,
    });
    let decision = schedule(&job, &view(&machines, &[], &timing));
    assert_eq!(placed(&decision), MachineId(2));
    assert_eq!(
        reasons_of(&decision, 1),
        vec![Reason::Refused {
            kind: crate::pool::RefusalKind::InputUnavailable,
            message: "git is not installed on this machine".into(),
        }]
    );

    // When every machine refused it, it waits and says why.
    job.remember(crate::pool::MachineRefusal {
        machine: MachineId(2),
        incarnation: small.incarnation,
        kind: crate::pool::RefusalKind::InputUnavailable,
        message: "git is not installed on this machine".into(),
        at_unix: NOW,
    });
    let decision = schedule(&job, &view(&machines, &[], &timing));
    let why = waits(&decision);
    assert_eq!(why.summary(), "no machine fits: 2 refused");
    assert!(!why.waits_for_capacity());

    // Its agent started again (git installed): it may take it at once.
    let mut restarted = big.clone();
    restarted.incarnation += 1;
    let machines = [restarted, small.clone()];
    assert_eq!(
        placed(&schedule(&job, &view(&machines, &[], &timing))),
        MachineId(1)
    );
    // Or once the cooldown passed.
    let mut earlier = job.clone();
    for refusal in &mut earlier.refusals {
        refusal.at_unix = NOW - crate::pool::limits::REFUSAL_COOLDOWN_SECONDS;
    }
    let machines = [big, small];
    assert_eq!(
        placed(&schedule(&earlier, &view(&machines, &[], &timing))),
        MachineId(1)
    );
}

#[test]
fn the_score_prefers_slack_then_locality_then_the_lowest_id() {
    let timing = timing();
    let small = online(machine(1));
    let mut big = machine(2);
    big.cpu_cores = 16;
    big.allocatable = Allocatable {
        cpu_millis: 16_000,
        memory_bytes: 32 * GIB,
        disk_bytes: 0,
        max_tasks: 16,
    };
    let big = online(big);
    let job = task(1, 2000, 2 * GIB);
    let machines = [small.clone(), big.clone()];
    let decision = schedule(&job, &view(&machines, &[], &timing));
    assert_eq!(placed(&decision), MachineId(2), "more slack left");

    // Twins tie: the lowest id wins, unless one has a preferred label.
    let twins = [online(machine(3)), online(machine(4))];
    assert_eq!(
        placed(&schedule(&job, &view(&twins, &[], &timing))),
        MachineId(3)
    );
    let mut local = job.clone();
    local
        .requirements
        .preferred_labels
        .insert("data".into(), "photos".into());
    let mut twins = twins;
    twins[1].labels.insert("data".into(), "photos".into());
    let decision = schedule(&local, &view(&twins, &[], &timing));
    assert_eq!(placed(&decision), MachineId(4), "locality breaks the tie");
    if let Decision::Place(placement) = &decision {
        assert_eq!(placement.score.locality, 1);
        let other = placement.verdicts[0].score.unwrap();
        assert_eq!(other.total, placement.score.total, "a tie on the total");
    }

    // Locality never beats a better total.
    let mut local_small = small;
    local_small.labels.insert("data".into(), "photos".into());
    let machines = [local_small, big];
    assert_eq!(
        placed(&schedule(&local, &view(&machines, &[], &timing))),
        MachineId(2)
    );
}

#[test]
fn spread_and_the_gpu_penalty_are_part_of_the_score() {
    let timing = timing();
    let job = task(1, 500, GIB / 2);
    // Same free processor and memory, but one already runs an attempt that
    // uses nothing it asked for yet... with commitments of zero.
    let busy = online(machine(1));
    let idle = online(machine(2));
    let holdings = [Holding {
        machine: MachineId(1),
        attempt: AttemptKey {
            task: TaskId(50),
            generation: 1,
        },
        commitment: Commitment::default(),
    }];
    let machines = [busy, idle];
    let decision = schedule(&job, &view(&machines, &holdings, &timing));
    assert_eq!(placed(&decision), MachineId(2), "fewer attempts there");

    // A task without GPUs avoids a machine whose GPUs are free.
    let gpu_machine = with_gpus(online(machine(3)), 1);
    let plain = online(machine(4));
    let machines = [gpu_machine, plain];
    let decision = schedule(&job, &view(&machines, &[], &timing));
    assert_eq!(placed(&decision), MachineId(4));
    if let Decision::Place(placement) = &decision {
        let penalised = placement.verdicts[0].score.unwrap();
        assert_eq!(penalised.gpu_penalty, GPU_PENALTY);
    }
}

#[test]
fn heterogeneous_machines_take_what_fits_them() {
    let timing = timing();
    let amd = online(machine(1));
    let mut arm = machine(2);
    arm.arch = Arch::Arm64;
    let arm = online(arm);
    let gpu_box = with_gpus(online(machine(3)), 2);
    let machines = [amd, arm, gpu_box];

    let mut arm_build = task(1, 1000, GIB);
    arm_build.requirements.arch = Some(Arch::Arm64);
    assert_eq!(
        placed(&schedule(&arm_build, &view(&machines, &[], &timing))),
        MachineId(2)
    );
    let mut training = task(2, 1000, GIB);
    training.requirements.gpu = Some(GpuRequest {
        count: 2,
        vendor: Some("EXAMPLE".into()),
        min_memory_bytes: Some(8 * GIB),
    });
    let decision = schedule(&training, &view(&machines, &[], &timing));
    assert_eq!(placed(&decision), MachineId(3));
    if let Decision::Place(placement) = &decision {
        assert_eq!(placement.gpus, vec!["0", "1"]);
    }
    let mut arm_gpu = training.clone();
    arm_gpu.requirements.arch = Some(Arch::Arm64);
    let why = schedule(&arm_gpu, &view(&machines, &[], &timing));
    let why = waits(&why);
    assert_eq!(why.verdicts.len(), 3, "every machine has a verdict");
    for verdict in &why.verdicts {
        assert!(!verdict.reasons.is_empty());
    }
    assert!(why.summary().starts_with("no machine fits: "));
}

#[test]
fn a_gpu_device_is_never_shared() {
    let timing = timing();
    let machines = [with_gpus(online(machine(1)), 2)];
    let gpu_task = |id| {
        let mut task = task(id, 500, GIB / 2);
        task.requirements.gpu = Some(GpuRequest {
            count: 1,
            vendor: None,
            min_memory_bytes: None,
        });
        task
    };
    let tasks = [gpu_task(1), gpu_task(2), gpu_task(3)];
    let plan = plan(&tasks, &view(&machines, &[], &timing));
    let devices: Vec<Vec<String>> = plan
        .placements
        .iter()
        .map(|(_, placement)| placement.gpus.clone())
        .collect();
    assert_eq!(devices, vec![vec!["0".to_string()], vec!["1".to_string()]]);
    assert_eq!(plan.waiting.len(), 1);
    assert!(plan.waiting[0].1.verdicts[0]
        .reasons
        .contains(&Reason::Insufficient {
            resource: Resource::Gpus,
            requested: 1,
            available: 0
        }));
}

#[test]
fn two_tasks_never_take_the_same_free_capacity() {
    let timing = timing();
    let machines = [online(machine(1))];
    // Each fits alone (3 of 4 processors); not both.
    let tasks = [task(1, 3000, GIB), task(2, 3000, GIB)];
    let plan = plan(&tasks, &view(&machines, &[], &timing));
    assert_eq!(plan.placements.len(), 1);
    assert_eq!(plan.placements[0].0, TaskId(1));
    assert_eq!(plan.waiting[0].0, TaskId(2));
    assert!(plan.waiting[0].1.waits_for_capacity());
}

#[test]
fn a_shared_storage_group_is_not_double_counted_by_the_scheduler() {
    let timing = timing();
    let mut first = machine(1);
    first.storage_group = Some("shared".into());
    let mut second = machine(2);
    second.storage_group = Some("shared".into());
    let machines = [online(first), online(second)];
    let scratch = |id| {
        let mut task = task(id, 500, GIB);
        task.requirements.disk_bytes = 60 << 30;
        task
    };
    let plan = plan(&[scratch(1), scratch(2)], &view(&machines, &[], &timing));
    assert_eq!(plan.placements.len(), 1, "100 GiB shared, not 200");
    let why = &plan.waiting[0].1;
    for verdict in &why.verdicts {
        assert!(verdict.reasons.contains(&Reason::Insufficient {
            resource: Resource::Disk,
            requested: 60 << 30,
            available: 40 << 30,
        }));
    }
}

#[test]
fn a_draining_machine_receives_nothing_in_a_plan() {
    let timing = timing();
    let machines = [online(machine(1)).drained(true)];
    let tasks: Vec<Task> = (1..=5).map(|id| task(id, 100, 1 << 20)).collect();
    let plan = plan(&tasks, &view(&machines, &[], &timing));
    assert!(plan.placements.is_empty());
    assert_eq!(plan.waiting.len(), 5);
}

#[test]
fn priority_classes_age_so_batch_work_is_not_starved() {
    let timing = timing();
    let mut old_batch = task(1, 1000, GIB);
    old_batch.priority = Priority::Batch;
    old_batch.queued_unix = NOW - 2 * timing.aging_seconds;
    let mut new_normal = task(2, 1000, GIB);
    new_normal.priority = Priority::Normal;
    let mut new_interactive = task(3, 1000, GIB);
    new_interactive.priority = Priority::Interactive;
    let mut young_batch = task(4, 1000, GIB);
    young_batch.priority = Priority::Batch;
    young_batch.queued_unix = NOW - timing.aging_seconds;

    assert_eq!(effective_level(&old_batch, NOW, &timing), 0);
    assert_eq!(effective_level(&young_batch, NOW, &timing), 1);
    let tasks = [new_normal, young_batch, new_interactive, old_batch];
    let order: Vec<TaskId> = queue_order(&tasks, NOW, &timing)
        .into_iter()
        .map(|task| task.id)
        .collect();
    // Level 0: the old batch task waited longer than the new interactive
    // one. Level 1: the young batch task waited longer than the new normal.
    assert_eq!(order, vec![TaskId(1), TaskId(3), TaskId(4), TaskId(2)]);

    // Only one fits: the aged batch task gets it.
    let machines = [online(machine(1))];
    let mut big = tasks.clone();
    for task in &mut big {
        task.requirements.cpu_millis = 3000;
    }
    let plan = plan(&big, &view(&machines, &[], &timing));
    assert_eq!(plan.placements[0].0, TaskId(1));
}

#[test]
fn small_tasks_backfill_until_a_big_one_has_waited_too_long() {
    let timing = timing();
    let machines = [online(machine(1))];
    // Half the machine is taken by an attempt already running.
    let running = [Holding {
        machine: MachineId(1),
        attempt: AttemptKey {
            task: TaskId(90),
            generation: 1,
        },
        commitment: Commitment {
            cpu_millis: 2000,
            memory_bytes: GIB,
            disk_bytes: 0,
            gpus: Vec::new(),
        },
    }];
    let mut big = task(1, 4000, GIB);
    big.priority = Priority::Interactive;
    let small = task(2, 1000, GIB);

    // Fresh: the big task cannot fit, the small one fills the gap.
    let tasks = [big.clone(), small.clone()];
    let fresh = plan(&tasks, &view(&machines, &running, &timing));
    assert_eq!(fresh.placements.len(), 1);
    assert_eq!(fresh.placements[0].0, TaskId(2));
    assert!(fresh.holds.is_empty());

    // After waiting too long, the machine is held for it.
    big.queued_unix = NOW - timing.hold_after_seconds;
    let tasks = [big, small];
    let starving = plan(&tasks, &view(&machines, &running, &timing));
    assert!(
        starving.placements.is_empty(),
        "the small one may not take it"
    );
    assert_eq!(starving.holds, vec![(MachineId(1), TaskId(1))]);
    let small_why = &starving.waiting[1].1;
    assert!(small_why.verdicts[0]
        .reasons
        .contains(&Reason::Held { task: TaskId(1) }));
    // A machine too small for the big task still takes small work.
    let mut little = machine(2);
    little.allocatable.cpu_millis = 2000;
    let machines = [online(machine(1)), online(little)];
    let with_room = plan(&tasks, &view(&machines, &running, &timing));
    assert_eq!(with_room.holds, vec![(MachineId(1), TaskId(1))]);
    assert_eq!(with_room.placements.len(), 1);
    assert_eq!(with_room.placements[0].0, TaskId(2));
    assert_eq!(with_room.placements[0].1.machine, MachineId(2));
}

#[test]
fn an_empty_pool_says_so() {
    let timing = timing();
    let decision = schedule(&task(1, 1000, GIB), &view(&[], &[], &timing));
    assert_eq!(waits(&decision).summary(), "no machine in the pool");
}

/// A random pool: 1 to 6 machines of two architectures, some with GPUs,
/// some drained, offline or busy.
fn random_pool(cases: &mut Cases) -> (Vec<Machine>, Vec<Holding>) {
    let count = 1 + cases.below(6);
    let mut machines = Vec::new();
    let mut holdings = Vec::new();
    for index in 0..count {
        let id = 1 + index * 7 % 11 + index;
        let mut machine = machine(id);
        if cases.one_in(2) {
            machine.arch = Arch::Arm64;
        }
        machine.allocatable.cpu_millis = 1000 * (1 + cases.below(8));
        machine.allocatable.memory_bytes = GIB * (1 + cases.below(16));
        machine.allocatable.max_tasks = u32::try_from(1 + cases.below(4)).unwrap();
        if cases.one_in(3) {
            machine = with_gpus(machine, usize::try_from(1 + cases.below(2)).unwrap());
        }
        if cases.one_in(4) {
            machine.storage_group = Some("shared".into());
        }
        let mut machine = online(machine);
        if cases.one_in(6) {
            machine = machine.drained(true);
        }
        if cases.one_in(8) {
            machine.last_seen_unix = 0;
        }
        if cases.one_in(2) {
            holdings.push(Holding {
                machine: machine.id,
                attempt: AttemptKey {
                    task: TaskId(1000 + id),
                    generation: 1,
                },
                commitment: Commitment {
                    cpu_millis: 500 * cases.below(4),
                    memory_bytes: GIB * cases.below(3),
                    disk_bytes: GIB * cases.below(30),
                    gpus: if machine.gpus.is_empty() || cases.one_in(2) {
                        Vec::new()
                    } else {
                        vec!["0".into()]
                    },
                },
            });
        }
        machines.push(machine);
    }
    (machines, holdings)
}

fn random_task(cases: &mut Cases, id: u64) -> Task {
    let mut task = task(
        id,
        250 * (1 + cases.below(12)),
        (GIB / 2) * (1 + cases.below(8)),
    );
    if cases.one_in(3) {
        task.requirements.arch = Some(if cases.one_in(2) {
            Arch::Arm64
        } else {
            Arch::Amd64
        });
    }
    if cases.one_in(4) {
        task.requirements.gpu = Some(GpuRequest {
            count: u32::try_from(1 + cases.below(2)).unwrap(),
            vendor: None,
            min_memory_bytes: None,
        });
    }
    if cases.one_in(3) {
        task.requirements.disk_bytes = GIB * cases.below(60);
    }
    task.priority = match cases.below(3) {
        0 => Priority::Interactive,
        1 => Priority::Normal,
        _ => Priority::Batch,
    };
    task.queued_unix = NOW - cases.below(3 * 900);
    task
}

/// Generated cases: the decision does not depend on the order of the
/// machines, a chosen machine passes every rule and nothing feasible beats
/// it, and a waiting task has a reason on every machine.
#[test]
fn property_decisions_are_deterministic_feasible_and_best() {
    let timing = timing();
    let mut cases = Cases::new(7);
    for round in 0..400 {
        let (machines, holdings) = random_pool(&mut cases);
        let task = random_task(&mut cases, 1);
        let decision = schedule(&task, &view(&machines, &holdings, &timing));
        let mut reversed = machines.clone();
        reversed.reverse();
        assert_eq!(
            schedule(&task, &view(&reversed, &holdings, &timing)),
            decision,
            "round {round}: order matters"
        );
        let mut rotated = machines.clone();
        rotated.rotate_left(1);
        assert_eq!(
            schedule(&task, &view(&rotated, &holdings, &timing)),
            decision
        );

        match &decision {
            Decision::Place(placement) => {
                let machine = machines
                    .iter()
                    .find(|machine| machine.id == placement.machine)
                    .unwrap();
                assert!(machine.takes_work(NOW, &timing), "round {round}");
                let free = availability(machine, &machines, &holdings);
                assert!(free.cpu_millis >= task.requirements.cpu_millis);
                assert!(free.memory_bytes >= task.requirements.memory_bytes);
                assert!(free.disk_bytes >= task.requirements.disk_bytes);
                assert!(free.tasks >= 1);
                assert_eq!(placement.gpus.len() as u32, task.requirements.gpu_count());
                for device in &placement.gpus {
                    assert!(free.free_gpus.contains(device), "round {round}");
                }
                if let Some(arch) = task.requirements.arch {
                    assert_eq!(machine.arch, arch);
                }
                for verdict in &placement.verdicts {
                    if let Some(other) = verdict.score {
                        let better = (other.total, other.locality)
                            > (placement.score.total, placement.score.locality);
                        let tie_lower_id = (other.total, other.locality)
                            == (placement.score.total, placement.score.locality)
                            && verdict.machine < placement.machine;
                        assert!(!better && !tie_lower_id, "round {round}: not the best");
                    }
                }
            }
            Decision::Wait(why) => {
                assert_eq!(why.verdicts.len(), machines.len());
                for verdict in &why.verdicts {
                    assert!(!verdict.reasons.is_empty(), "round {round}");
                    assert!(verdict.score.is_none());
                }
            }
        }
    }
}

/// Generated cases: a whole pass never commits more than a machine has
/// free, nor a GPU device twice, and every queued task is either placed or
/// waiting.
#[test]
fn property_a_plan_never_overcommits() {
    let timing = timing();
    let mut cases = Cases::new(11);
    for round in 0..200 {
        let (machines, holdings) = random_pool(&mut cases);
        let tasks: Vec<Task> = (1..=1 + cases.below(10))
            .map(|id| random_task(&mut cases, id))
            .collect();
        let plan = plan(&tasks, &view(&machines, &holdings, &timing));
        assert_eq!(
            plan.placements.len() + plan.waiting.len(),
            tasks.len(),
            "round {round}"
        );
        for machine in &machines {
            let free = availability(machine, &machines, &holdings);
            let mine: Vec<&Task> = plan
                .placements
                .iter()
                .filter(|(_, placement)| placement.machine == machine.id)
                .map(|(id, _)| tasks.iter().find(|task| task.id == *id).unwrap())
                .collect();
            let cpu: u64 = mine.iter().map(|task| task.requirements.cpu_millis).sum();
            let memory: u64 = mine.iter().map(|task| task.requirements.memory_bytes).sum();
            assert!(cpu <= free.cpu_millis, "round {round}: processor");
            assert!(memory <= free.memory_bytes, "round {round}: memory");
            assert!(mine.len() <= free.tasks as usize, "round {round}: slots");
            let mut devices: Vec<&String> = plan
                .placements
                .iter()
                .filter(|(_, placement)| placement.machine == machine.id)
                .flat_map(|(_, placement)| &placement.gpus)
                .collect();
            let count = devices.len();
            devices.sort();
            devices.dedup();
            assert_eq!(devices.len(), count, "round {round}: a device given twice");
            for device in devices {
                assert!(
                    free.free_gpus.contains(device),
                    "round {round}: a held device"
                );
            }
        }
        // Disk is shared by the group: its placements fit what it had free.
        let group: Vec<&Machine> = machines
            .iter()
            .filter(|machine| machine.storage_group.is_some())
            .collect();
        if let Some(first) = group.first() {
            let free = availability(first, &machines, &holdings).disk_bytes;
            let used: u64 = plan
                .placements
                .iter()
                .filter(|(_, placement)| group.iter().any(|m| m.id == placement.machine))
                .map(|(id, _)| {
                    tasks
                        .iter()
                        .find(|task| task.id == *id)
                        .unwrap()
                        .requirements
                        .disk_bytes
                })
                .sum();
            assert!(used <= free, "round {round}: shared disk");
        }
        // The same pass on the same view gives the same plan.
        assert_eq!(
            plan,
            super::plan(&tasks, &view(&machines, &holdings, &timing))
        );
    }
}

/// Generated cases: what the pass keeps of every machine, updated after
/// each placement, is what [`availability`] works out from scratch.
#[test]
fn property_the_ledger_follows_every_placement() {
    let mut cases = Cases::new(23);
    for round in 0..200 {
        let (machines, holdings) = random_pool(&mut cases);
        let mut ledger = Ledger::new(&machines, &holdings);
        let mut all = holdings.clone();
        for step in 0..4 {
            for machine in &machines {
                assert_eq!(
                    ledger.free(machine.id),
                    &availability(machine, &machines, &all),
                    "round {round}, step {step}, machine {}",
                    machine.id
                );
            }
            let machine = &machines[cases.below(machines.len() as u64) as usize];
            let holding = Holding {
                machine: machine.id,
                attempt: AttemptKey {
                    task: TaskId(5000 + step),
                    generation: 1,
                },
                commitment: Commitment {
                    cpu_millis: 250 * cases.below(4),
                    memory_bytes: GIB * cases.below(2),
                    disk_bytes: GIB * cases.below(20),
                    gpus: Vec::new(),
                },
            };
            all.push(holding.clone());
            ledger.hold(holding);
        }
    }
}

/// The pool must scale: a pass over 100 machines, a third of them in
/// storage groups, 2000 waiting tasks and 2000 attempts holding capacity
/// costs about tasks times machines, not times the attempts as well. The
/// limit is loose for an unoptimised build (it takes well under a second);
/// the pass it replaces took half a minute.
#[test]
fn a_pass_over_a_large_pool_is_quick() {
    let timing = timing();
    let machines: Vec<Machine> = (1..=100)
        .map(|id| {
            let mut machine = machine(id);
            machine.allocatable.max_tasks = 64;
            if id % 3 == 0 {
                machine.storage_group = Some(format!("group-{}", id % 4));
            }
            online(machine)
        })
        .collect();
    let holdings: Vec<Holding> = (0..2000u64)
        .map(|index| Holding {
            machine: MachineId(1 + index % 100),
            attempt: AttemptKey {
                task: TaskId(100_000 + index),
                generation: 1,
            },
            commitment: Commitment {
                cpu_millis: 100,
                memory_bytes: 64 << 20,
                disk_bytes: 1 << 20,
                gpus: Vec::new(),
            },
        })
        .collect();
    // Every task waits: each is judged against every machine.
    let tasks: Vec<Task> = (1..=2000).map(|id| task(id, 64_000, GIB)).collect();
    let started = std::time::Instant::now();
    let plan = plan(&tasks, &view(&machines, &holdings, &timing));
    let took = started.elapsed();
    assert_eq!(plan.waiting.len(), 2000);
    assert!(
        took < std::time::Duration::from_secs(10),
        "a pass took {took:?}"
    );
}

/// A phone, online, whose newest sample reports `power`.
fn phone(id: u64, power: Option<Power>) -> Machine {
    let mut machine = online(machine(id));
    machine.phone = true;
    machine.sample.as_mut().unwrap().power = power;
    machine
}

/// A phone's report: `percent`, plugged in or not, at `celsius`.
fn power(percent: u8, charging: bool, celsius: i32) -> Option<Power> {
    Some(Power {
        battery_percent: Some(percent),
        charging: Some(charging),
        temperature_millicelsius: Some(celsius * 1000),
        throttled: false,
    })
}

/// A task whose profile allows phones.
fn for_phones(id: u64) -> Task {
    let mut task = task(id, 1000, GIB);
    task.requirements.phones = PhoneUse::Allowed;
    task
}

#[test]
fn a_phone_that_is_unplugged_hot_or_silent_takes_nothing_new() {
    let timing = timing();
    let mut throttled = power(80, true, 30);
    throttled.as_mut().unwrap().throttled = true;
    let machines = vec![
        phone(1, power(80, true, 30)),
        phone(2, power(61, false, 30)),
        phone(3, power(80, true, 47)),
        phone(4, throttled),
        phone(5, power(10, true, 30)),
        phone(6, None),
    ];
    let decision = schedule(&for_phones(1), &view(&machines, &[], &timing));
    assert_eq!(placed(&decision), MachineId(1));
    assert_eq!(
        reasons_of(&decision, 2),
        [Reason::OnBattery { percent: Some(61) }]
    );
    assert_eq!(
        reasons_of(&decision, 3),
        [Reason::Hot {
            millicelsius: Some(47_000)
        }]
    );
    assert_eq!(
        reasons_of(&decision, 4),
        [Reason::Hot {
            millicelsius: Some(30_000)
        }]
    );
    assert_eq!(
        reasons_of(&decision, 5),
        [Reason::LowBattery {
            percent: 10,
            min: 25
        }]
    );
    assert_eq!(reasons_of(&decision, 6), [Reason::PowerUnknown]);

    // Over the least but not by the margin yet, it says the charge it
    // really takes work from.
    let mut charging = vec![phone(1, power(22, true, 30))];
    charging[0].resting.low = true;
    let decision = schedule(&for_phones(1), &view(&charging, &[], &timing));
    assert_eq!(
        reasons_of(&decision, 1),
        [Reason::LowBattery {
            percent: 22,
            min: 25
        }]
    );

    // A machine that stopped reporting says why it is left out, not what
    // its battery read back then.
    let gone = PoolView {
        now: NOW + timing.offline_after_seconds + 1,
        ..view(&machines, &[], &timing)
    };
    let decision = schedule(&for_phones(1), &gone);
    assert_eq!(reasons_of(&decision, 2), [Reason::Offline]);
}

/// A Linux program does not run on Android: a task that names no system
/// goes there only when its profile allows phones.
#[test]
fn a_task_that_names_no_system_needs_its_profile_to_reach_android() {
    let timing = timing();
    let mut registration = registration(1);
    registration.os = Os::Android;
    let mut android = online(Machine::new(MachineId(1), registration, Origin::Agent, NOW));
    android.sample.as_mut().unwrap().power = power(80, true, 30);
    let machines = [android];
    let pool = view(&machines, &[], &timing);
    let mut any = task(1, 1000, GIB);
    any.requirements.os = None;
    assert_eq!(reasons_of(&schedule(&any, &pool), 1), [Reason::Phone]);
    any.requirements.phones = PhoneUse::Allowed;
    assert_eq!(placed(&schedule(&any, &pool)), MachineId(1));
    any.requirements.os = Some(Os::Linux);
    assert_eq!(
        reasons_of(&schedule(&any, &pool), 1),
        [Reason::Os {
            wanted: Os::Linux,
            has: Os::Android,
        }]
    );
}

#[test]
fn a_laptop_is_ruled_only_when_the_operator_says() {
    let timing = timing();
    let mut laptop = phone(1, power(10, false, 50));
    laptop.phone = false;
    let machines = vec![laptop];
    let decision = schedule(&task(1, 1000, GIB), &view(&machines, &[], &timing));
    assert_eq!(placed(&decision), MachineId(1));
    let rules = PowerSettings {
        apply_to: PowerScope::Battery,
        ..PowerSettings::default()
    };
    let ruled = PoolView {
        power: &rules,
        ..view(&machines, &[], &timing)
    };
    assert_eq!(
        waits(&schedule(&task(1, 1000, GIB), &ruled)).verdicts[0]
            .reasons
            .len(),
        3
    );
    // Allowed on its battery, down to the least charge.
    let rules = PowerSettings {
        apply_to: PowerScope::Battery,
        on_battery: OnBattery::Allow,
        ..PowerSettings::default()
    };
    let machines = vec![phone(1, power(50, false, 30))];
    let allowed = PoolView {
        power: &rules,
        ..view(&machines, &[], &timing)
    };
    assert_eq!(placed(&schedule(&for_phones(1), &allowed)), MachineId(1));
}

#[test]
fn a_profile_keeps_phones_out_lets_them_in_or_takes_only_them() {
    let timing = timing();
    let machines = vec![phone(1, power(80, true, 30)), online(machine(2))];
    let decide = |phones| {
        let mut task = task(1, 1000, GIB);
        task.requirements.phones = phones;
        schedule(&task, &view(&machines, &[], &timing))
    };
    let never = decide(PhoneUse::Never);
    assert_eq!(placed(&never), MachineId(2));
    assert_eq!(reasons_of(&never, 1), [Reason::Phone]);
    assert!(reasons_of(&decide(PhoneUse::Allowed), 1).is_empty());
    let only = decide(PhoneUse::Only);
    assert_eq!(placed(&only), MachineId(1));
    assert_eq!(reasons_of(&only, 2), [Reason::NotPhone]);
}
