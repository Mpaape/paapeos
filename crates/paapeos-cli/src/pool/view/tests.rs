//! Fixtures shared with the terminal interface's tests, and the tests of
//! how the pool is drawn.

use super::*;
use crate::render::Paint;
use paapeos_core::api::pool::{TaskDetail, TaskList};
use paapeos_core::pool::{
    Allocatable, Arch, AttemptKey, Availability, Commitment, Enforcement, Gpu, LogChunk, Origin,
    Os, ProcessSpec, Registration, Runner, RunnerKind, Sample, TaskId, TaskRequest, Verdict,
};

/// When the fixtures were read.
pub(crate) const NOW: u64 = 1_000_100;

fn registration(name: &str) -> Registration {
    let mut registration = Registration::new(
        name,
        &format!("identity-of-{name}-000000"),
        Arch::Amd64,
        Os::Linux,
        4,
        8 << 30,
        vec![RunnerKind::Process],
    );
    registration.disk_bytes = 100 << 30;
    registration.os_version = Some("13".into());
    registration
}

/// `builder` (id 1): online, with a sample, two runners, a GPU and labels.
pub(crate) fn machine_view() -> MachineView {
    let mut registration = registration("builder");
    registration.runners = vec![
        Runner {
            kind: RunnerKind::Process,
            enforces: Enforcement {
                time: true,
                ..Enforcement::default()
            },
            platform: None,
        },
        Runner {
            kind: RunnerKind::Container,
            enforces: Enforcement {
                cpu: true,
                memory: true,
                time: true,
                network: true,
                disk: false,
            },
            platform: None,
        },
    ];
    registration.gpus = vec![Gpu {
        id: "GPU-0a1b".into(),
        name: "Example GPU".into(),
        vendor: Some("nvidia".into()),
        memory_bytes: Some(8 << 30),
    }];
    registration
        .labels
        .insert("self.zone".into(), "attic".into());
    let mut machine = Machine::new(MachineId(1), registration, Origin::Agent, 1_000_000);
    machine.labels.insert("trust".into(), "builds".into());
    machine.allocatable = Allocatable {
        cpu_millis: 4000,
        memory_bytes: 8 << 30,
        disk_bytes: 50 << 30,
        max_tasks: 4,
    };
    let machine = machine
        .with_sample(
            Sample {
                seq: 9,
                received_unix: 0,
                cpu_free_millis: 3000,
                memory_free_bytes: 6 << 30,
                disk_free_bytes: 80 << 30,
                usage: Vec::new(),
                interfaces: Vec::new(),
                power: None,
            },
            1_000_096,
        )
        .expect("a newer sample");
    MachineView {
        machine,
        connectivity: Connectivity::Online,
        available: Availability {
            cpu_millis: 2500,
            memory_bytes: 3 << 30,
            disk_bytes: 40 << 30,
            tasks: 3,
            free_gpus: vec!["GPU-0a1b".into()],
        },
        attempts: 1,
        wanted_agent_version: None,
    }
}

/// `laptop` (id 2): offline and draining, never sent a sample.
fn laptop() -> MachineView {
    let mut machine = Machine::new(MachineId(2), registration("laptop"), Origin::Agent, 999_000);
    machine.drain = true;
    MachineView {
        machine,
        connectivity: Connectivity::Offline,
        available: Availability::default(),
        attempts: 0,
        wanted_agent_version: None,
    }
}

fn task(id: u64, name: &str, state: TaskState) -> Task {
    let mut spec = ProcessSpec::new("make");
    spec.args = vec!["all".into(), "two words".into()];
    spec.env = vec![
        EnvVar::plain("MODE", "release"),
        // As a server that forgot to redact would send it.
        EnvVar {
            sensitive: true,
            ..EnvVar::plain("API_TOKEN", "hunter22-secret")
        },
        EnvVar::secret("DEPLOY_KEY", "deploy-key"),
    ];
    let mut request = TaskRequest::new(name, "build", "builds", TaskSpec::Process(spec));
    request
        .requirements
        .preferred_labels
        .insert("zone".into(), "attic".into());
    let mut task = Task::new(
        TaskId(id),
        request.clone(),
        request.requirements,
        "laptop",
        1_000_000,
    );
    task.state = state;
    task
}

/// Two machines and two tasks: one waits for an operator, one for room.
pub(crate) fn pool_data() -> PoolData {
    let mut compile = task(7, "compile", TaskState::AttemptUncertain);
    compile.generation = 1;
    compile.reason = Some("the machine stopped answering".into());
    let mut render = task(8, "render", TaskState::Queued);
    render.waiting = Some("no machine fits: 1 insufficient".into());
    PoolData {
        screen: Vec::new(),
        machines: MachineList {
            enabled: true,
            machines: vec![machine_view(), laptop()],
        },
        tasks: TaskList {
            enabled: true,
            tasks: vec![
                TaskSummary::of(&render, None),
                TaskSummary::of(&compile, Some(MachineId(1))),
            ],
            next: None,
        },
        now: NOW,
    }
}

/// Task 7 with an expired attempt on `builder`, the verdicts that placed
/// it, and two chunks of output that make one line.
pub(crate) fn task_data() -> TaskData {
    let mut task = task(7, "compile", TaskState::AttemptUncertain);
    task.generation = 1;
    let attempt = Attempt {
        task: TaskId(7),
        generation: 1,
        machine: MachineId(1),
        incarnation: 3,
        state: AttemptState::Expired,
        commitment: Commitment {
            cpu_millis: 1000,
            memory_bytes: 512 << 20,
            disk_bytes: 0,
            gpus: Vec::new(),
        },
        score: Some(Score {
            total: 72,
            slack: 80,
            spread: 75,
            gpu_penalty: 10,
            locality: 1,
        }),
        reserved_unix: 1_000_001,
        dispatched_unix: Some(1_000_002),
        started_unix: Some(1_000_003),
        finished_unix: Some(1_000_090),
        deadline_unix: 1_000_080,
        uncertain_since_unix: Some(1_000_050),
        exit_code: None,
        reason: Some("the lease expired".into()),
        version: 4,
    };
    let why = vec![
        Verdict {
            machine: MachineId(1),
            name: "builder".into(),
            score: attempt.score,
            reasons: Vec::new(),
        },
        Verdict {
            machine: MachineId(2),
            name: "laptop".into(),
            score: None,
            reasons: vec![
                Reason::Offline,
                Reason::Insufficient {
                    resource: Resource::Memory,
                    requested: 512 << 20,
                    available: 0,
                },
            ],
        },
    ];
    let key = AttemptKey {
        task: TaskId(7),
        generation: 1,
    };
    let chunk = |seq, stream, text: &str| TaskLogChunk {
        attempt: key,
        chunk: LogChunk {
            seq,
            stream,
            received_unix: 1_000_010,
            text: text.into(),
        },
    };
    TaskData {
        detail: TaskDetail {
            task,
            attempts: vec![attempt],
            why,
        },
        names: names(&pool_data().machines),
        output: vec![
            chunk(1, LogStream::Agent, "inputs checked\n"),
            chunk(2, LogStream::Stdout, "building 1"),
            chunk(3, LogStream::Stdout, " of 2\r\n\x1b[31mred\x1b[0m\n"),
            chunk(4, LogStream::Stderr, "warning: slow\n"),
        ],
    }
}

fn text(lines: &[Line]) -> String {
    Paint { color: false }.lines(lines)
}

fn en() -> Texts {
    Texts::new(Lang::En)
}

#[test]
fn machines_show_their_state_load_and_what_is_free() {
    let data = pool_data();
    let lines = machines_lines(&en(), &data.machines, NOW);
    let shown = text(&lines);
    let builder = shown.lines().find(|l| l.contains("builder")).unwrap();
    assert!(builder.contains("● Online"), "{builder}");
    assert!(
        builder.contains("███░░░░░░░  25%"),
        "CPU 1 of 4 in use: {builder}"
    );
    assert!(
        builder.contains("2.5 CPU · 3.0 GB · 3 slots · GPU GPU-0a1b"),
        "{builder}"
    );
    assert!(builder.contains("1/4"), "{builder}");
    assert!(builder.contains("linux/amd64"), "{builder}");
    assert!(builder.contains("4s ago"), "{builder}");
    let laptop = shown.lines().find(|l| l.contains("laptop")).unwrap();
    assert!(laptop.contains("✖ Offline · draining"), "{laptop}");
    assert!(!laptop.contains('█'), "no sample, no bar: {laptop}");
    // Every row leads to its machine.
    let actions: Vec<_> = lines.iter().filter_map(|l| l.action.clone()).collect();
    assert_eq!(
        actions,
        vec![
            LineAction::Machine(MachineId(1)),
            LineAction::Machine(MachineId(2))
        ]
    );
}

#[test]
fn a_pool_that_is_off_says_so_and_how_to_turn_it_on() {
    let list = MachineList {
        enabled: false,
        machines: Vec::new(),
    };
    let shown = text(&machines_lines(&en(), &list, NOW));
    assert!(shown.contains("○ The machine pool is off"), "{shown}");
    assert!(shown.contains("enabled = true"), "{shown}");
    let empty = MachineList {
        enabled: true,
        machines: Vec::new(),
    };
    let shown = text(&machines_lines(&en(), &empty, NOW));
    assert!(shown.contains("No machine has joined"), "{shown}");
}

#[test]
fn tasks_show_state_machine_and_why_they_wait() {
    let data = pool_data();
    let lines = tasks_lines(&en(), &data.tasks.tasks, &names(&data.machines));
    let shown = text(&lines);
    let compile = shown.lines().find(|l| l.contains("compile")).unwrap();
    assert!(compile.contains("▲ Waiting for an operator"), "{compile}");
    assert!(compile.contains("builder"), "the machine's name: {compile}");
    assert!(
        compile.contains("the machine stopped answering"),
        "{compile}"
    );
    let render = shown.lines().find(|l| l.contains("render")).unwrap();
    assert!(render.contains("○ Queued"), "{render}");
    assert!(render.contains("▲ no machine fits"), "{render}");
    assert!(lines
        .iter()
        .any(|l| l.action == Some(LineAction::Task(TaskId(8)))));
}

#[test]
fn the_summary_counts_machines_that_take_work() {
    let Block::Hero {
        health,
        headline,
        facts,
        ..
    } = summary_block(&en(), &pool_data())
    else {
        panic!("a hero");
    };
    assert_eq!(health, Health::Degraded);
    assert_eq!(headline, "1 of 2 machines take work");
    let values: Vec<&str> = facts.iter().map(|f| f.value.as_str()).collect();
    assert_eq!(values, ["0", "1", "1"], "running, waiting, uncertain");
}

#[test]
fn a_task_shows_its_attempts_the_score_parts_and_the_reasons() {
    let shown = text(&render::blocks(&task_blocks(&en(), &task_data())));
    assert!(shown.contains("#7 compile"), "{shown}");
    assert!(shown.contains("Waiting for an operator"), "{shown}");
    assert!(shown.contains("make all \"two words\""), "{shown}");
    assert!(shown.contains("MODE=release"), "{shown}");
    assert!(shown.contains("API_TOKEN=[redacted]"), "{shown}");
    assert!(
        !shown.contains("hunter22"),
        "never a sensitive value: {shown}"
    );
    assert!(
        shown.contains("DEPLOY_KEY from the machine's secret deploy-key"),
        "{shown}"
    );
    assert!(shown.contains("Prefers zone=attic"), "{shown}");
    assert!(shown.contains("Retry never"), "{shown}");
    assert!(shown.contains("▲ Expired"), "{shown}");
    assert!(shown.contains("the lease expired"), "{shown}");
    assert!(
        shown.contains("72 = slack 80, spread 75, GPU −10, locality 1"),
        "the score's parts: {shown}"
    );
    assert!(
        shown.contains("offline; memory: needs 512 MB, 0 B free"),
        "{shown}"
    );
}

#[test]
fn output_joins_split_lines_and_cannot_drive_the_terminal() {
    let lines = output_lines(&en(), &task_data().output);
    let shown: Vec<String> = lines.iter().map(Line::plain).collect();
    assert_eq!(
        shown,
        [
            "── attempt 1 ──",
            "[agent] inputs checked",
            "building 1 of 2",
            "\\x1B[31mred\\x1B[0m",
            "warning: slow",
        ]
    );
    assert_eq!(lines[4].spans[0].role, Role::Warn, "stderr");
}

#[test]
fn a_machine_s_power_is_part_of_its_state() {
    let texts = en();
    let mut view = machine_view();
    view.machine.phone = true;
    view.machine.sample.as_mut().unwrap().power = Some(paapeos_core::pool::Power {
        battery_percent: Some(58),
        charging: Some(false),
        temperature_millicelsius: Some(30_600),
        throttled: false,
    });
    let state = machine_state(&texts, &view);
    assert_eq!(
        state.label,
        "Online · phone · battery 58% · not plugged in · 31 °C"
    );
    assert_eq!(state.health, Health::Up);
}

#[test]
fn reasons_name_what_is_missing() {
    let texts = en();
    let arch = Reason::Arch {
        wanted: Arch::Arm64,
        has: Arch::Amd64,
    };
    assert_eq!(reason(&texts, &arch), "amd64, needs arm64");
    let label = Reason::Label {
        key: "trust".into(),
        wanted: "builds".into(),
        has: None,
    };
    assert_eq!(reason(&texts, &label), "no label trust=builds");
    let isolation = Reason::Isolation {
        missing: vec![Limit::Cpu, Limit::Memory],
    };
    assert_eq!(
        reason(&texts, &isolation),
        "cannot enforce processor, memory"
    );
    let small = Reason::TooSmall {
        resource: Resource::Cpu,
        requested: 8000,
        allocatable: 4000,
    };
    assert_eq!(
        reason(&texts, &small),
        "processor: needs 8, lends at most 4"
    );
    assert_eq!(
        reason(&texts, &Reason::Held { task: TaskId(3) }),
        "held for task 3"
    );
    assert_eq!(
        reason(&texts, &Reason::NotReconciled),
        "not heard from since the server started"
    );
    let refused = Reason::Refused {
        kind: paapeos_core::pool::RefusalKind::InputUnavailable,
        message: "git is not installed on this machine".into(),
    };
    assert_eq!(
        reason(&texts, &refused),
        "refused an earlier attempt: git is not installed on this machine"
    );
}

#[test]
fn a_machine_in_full() {
    let shown = text(&render::blocks(&machine_blocks(
        &en(),
        &machine_view(),
        NOW,
    )));
    assert!(shown.contains("● builder  #1 · agent  Online"), "{shown}");
    assert!(
        shown.contains("linux 13 · amd64 · 4 CPU · 8.0 GB · 100 GB disk"),
        "{shown}"
    );
    assert!(
        shown.contains("container  processor, memory, time, network"),
        "{shown}"
    );
    assert!(shown.contains("process    time"), "{shown}");
    assert!(shown.contains("GPU-0a1b"), "{shown}");
    assert!(shown.contains("self.zone  attic   the machine"), "{shown}");
    assert!(shown.contains("trust      builds  an operator"), "{shown}");
    assert!(shown.contains("sample #9"), "{shown}");
    assert!(!shown.contains("wanted"), "{shown}");

    let mut view = machine_view();
    view.wanted_agent_version = Some("1.2.4".into());
    let shown = text(&render::blocks(&machine_blocks(&en(), &view, NOW)));
    assert!(shown.contains("agent 1.2.4 wanted"), "{shown}");
}

/// A runner whose tasks run on another platform than the machine (Linux
/// containers on a Mac) says which.
#[test]
fn a_runner_on_another_platform_says_which() {
    let mut view = machine_view();
    view.machine.os = paapeos_core::pool::Os::Macos;
    view.machine.arch = paapeos_core::pool::Arch::Arm64;
    view.machine.runners[1].platform = Some(paapeos_core::pool::Platform {
        os: paapeos_core::pool::Os::Linux,
        arch: paapeos_core::pool::Arch::Arm64,
    });
    let shown = text(&render::blocks(&machine_blocks(&en(), &view, NOW)));
    assert!(
        shown.contains("container linux/arm64  processor, memory, time, network"),
        "{shown}"
    );
    assert!(shown.contains("process                time"), "{shown}");
}

#[test]
fn numbers_for_people() {
    assert_eq!(cpus(Lang::En, 2500), "2.5");
    assert_eq!(cpus(Lang::Pt, 250), "0,25");
    assert_eq!(cpus(Lang::En, 3000), "3");
    assert_eq!(span(59), "59s");
    assert_eq!(span(61), "1m");
    assert_eq!(span(7200), "2h");
    assert_eq!(span(200_000), "2d");
    assert_eq!(ago(&en(), 10, 0), "–", "never");
    assert_eq!(
        ago(&en(), 5, 10),
        "0s ago",
        "a clock behind is not negative"
    );
}

#[test]
fn every_text_of_the_pool_exists_in_every_language() {
    let source = concat!(
        include_str!("../view.rs"),
        include_str!("../commands.rs"),
        include_str!("../../tui/app.rs"),
        include_str!("../../tui/view.rs"),
    );
    let mut keys: Vec<String> = Vec::new();
    for piece in source.split('"').skip(1).step_by(2) {
        if (piece.starts_with("cli.pool.")
            || piece.starts_with("cli.tasks.")
            || piece.starts_with("tui."))
            && !piece.ends_with('.')
            && !piece.contains(['{', ' '])
        {
            keys.push(piece.to_string());
        }
    }
    // Keys made from a slug.
    for state in [
        "queued",
        "reserved",
        "dispatched",
        "running",
        "uncertain",
        "cancelling",
        "attempt_uncertain",
        "succeeded",
        "failed",
        "attempts_exhausted",
        "cancelled",
        "cancel_uncertain",
        "unknown",
    ] {
        keys.push(format!("cli.task_state.{state}"));
    }
    for state in [
        "reserved",
        "dispatched",
        "running",
        "uncertain",
        "succeeded",
        "failed",
        "refused",
        "fenced",
        "expired",
        "cancelled",
        "abandoned",
        "unknown",
    ] {
        keys.push(format!("cli.attempt_state.{state}"));
    }
    for slug in ["online", "stale", "offline", "unknown"] {
        keys.push(format!("cli.connectivity.{slug}"));
    }
    for slug in [
        "offline",
        "stale",
        "not_reconciled",
        "draining",
        "on_battery",
        "low_battery",
        "hot",
        "throttled",
        "power_unknown",
        "phone",
        "not_phone",
        "runner",
        "unknown",
    ] {
        keys.push(format!("cli.pool.reason.{slug}"));
    }
    for slug in ["cpu", "memory", "disk", "tasks", "gpus", "unknown"] {
        keys.push(format!("cli.pool.resource.{slug}"));
    }
    for slug in ["cpu", "memory", "disk", "time", "network", "unknown"] {
        keys.push(format!("cli.pool.limit.{slug}"));
    }
    for slug in ["agent", "cluster", "unknown"] {
        keys.push(format!("cli.pool.origin.{slug}"));
    }
    for slug in ["never", "idempotent"] {
        keys.push(format!("cli.pool.retry.{slug}"));
    }
    for slug in ["required", "best_effort"] {
        keys.push(format!("cli.pool.isolation.{slug}"));
    }
    for slug in ["machine", "operator"] {
        keys.push(format!("cli.pool.label_from.{slug}"));
    }
    for form in ["one", "other"] {
        keys.push(format!("cli.pool.slots.{form}"));
    }
    for lang in [Lang::En, Lang::Es, Lang::Pt] {
        let texts = Texts::new(lang);
        for key in &keys {
            if key == "cli.pool.slots" {
                continue;
            }
            assert!(texts.has(key), "{key} is missing in {lang:?}");
        }
    }
}
