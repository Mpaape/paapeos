//! The pool drawn as screen blocks: machines with their load, tasks with
//! their state, a task's attempts and why the scheduler placed it (or why
//! it waits), its output. The command line prints these blocks; the
//! terminal interface draws the same lines in its Pool tab.
//!
//! Everything shown comes from the server's answer. A machine with no
//! sample of its load shows a dash, never a made-up bar; a pool that is off
//! says so. Sensitive environment values are shown as `[redacted]` even if
//! a server sent one by mistake.

use super::{PoolData, TaskData};
use crate::render::{self, Line, LineAction, Role, Span};
use crate::text::{clean, clean_document};
use crate::Texts;
use paapeos_core::api::pool::{MachineList, MachineView, TaskLogChunk, TaskSummary};
use paapeos_core::model::time::rfc3339;
use paapeos_core::model::Health;
use paapeos_core::pool::{
    Attempt, AttemptState, Connectivity, EnvVar, Input, Limit, LogStream, Machine, MachineId,
    Power, Reason, Requirements, Resource, Score, Task, TaskSpec, TaskState, REDACTED,
};
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::{
    self, Block, Card, CardStyle, Cell, Column, Fact, Meter, Status, Tone,
};
use std::collections::BTreeMap;

/// Machine names by id, to show a name where the API gives an id.
pub type Names = BTreeMap<MachineId, String>;

/// The names of every machine of a list.
#[must_use]
pub fn names(list: &MachineList) -> Names {
    list.machines
        .iter()
        .map(|view| (view.machine.id, view.machine.name.clone()))
        .collect()
}

fn machine_name(names: &Names, id: MachineId) -> String {
    names
        .get(&id)
        .map_or_else(|| format!("#{id}"), |name| clean(name))
}

/// How a task's state looks: `●` running or done, `○` waiting or
/// cancelled, `▲` not known or waiting for an operator, `✖` failed.
#[must_use]
pub fn task_health(state: TaskState) -> Health {
    match state {
        TaskState::Running | TaskState::Succeeded => Health::Up,
        TaskState::Uncertain
        | TaskState::Cancelling
        | TaskState::AttemptUncertain
        | TaskState::CancelUncertain => Health::Degraded,
        TaskState::Failed | TaskState::AttemptsExhausted => Health::Down,
        _ => Health::Unknown,
    }
}

/// How an attempt's state looks, as [`task_health`].
#[must_use]
pub fn attempt_health(state: AttemptState) -> Health {
    match state {
        AttemptState::Running | AttemptState::Succeeded => Health::Up,
        AttemptState::Uncertain | AttemptState::Fenced | AttemptState::Expired => Health::Degraded,
        AttemptState::Failed | AttemptState::Refused => Health::Down,
        _ => Health::Unknown,
    }
}

/// A task's state as a cell, translated.
#[must_use]
pub fn task_state(texts: &Texts, state: TaskState) -> Cell {
    Cell::Status {
        health: task_health(state),
        label: texts.t(&format!("cli.task_state.{}", state.slug())),
    }
}

fn attempt_state(texts: &Texts, state: AttemptState) -> Cell {
    Cell::Status {
        health: attempt_health(state),
        label: texts.t(&format!("cli.attempt_state.{}", state.slug())),
    }
}

/// Whether the server hears from a machine and whether it drains, as one
/// state: online is `●`, stale or draining `▲`, offline `✖`; followed by
/// what the machine says of its power.
#[must_use]
pub fn machine_state(texts: &Texts, view: &MachineView) -> Status {
    let mut health = match view.connectivity {
        Connectivity::Online => Health::Up,
        Connectivity::Stale => Health::Degraded,
        Connectivity::Offline => Health::Down,
        _ => Health::Unknown,
    };
    let mut parts = vec![texts.t(&format!("cli.connectivity.{}", view.connectivity.slug()))];
    if view.machine.drain {
        if health == Health::Up {
            health = Health::Degraded;
        }
        parts.push(texts.t("cli.pool.draining"));
    }
    if view.machine.phone {
        parts.push(texts.t("cli.pool.phone"));
    }
    if let Some(power) = view.machine.power() {
        if let Some(percent) = power.battery_percent {
            parts.push(texts.fill("cli.pool.battery", &[("percent", &percent.to_string())]));
        }
        if let Some(charging) = power.charging {
            parts.push(texts.t(if charging {
                "cli.pool.plugged"
            } else {
                "cli.pool.unplugged"
            }));
        }
        if let Some(millicelsius) = power.temperature_millicelsius {
            parts.push(format!("{} °C", Power::celsius(millicelsius)));
        }
        if power.throttled {
            parts.push(texts.t("cli.pool.reason.throttled"));
        }
    }
    Status {
        health,
        label: parts.join(" · "),
    }
}

/// Whether a machine takes new work now: online and not draining.
#[must_use]
pub fn takes_work(view: &MachineView) -> bool {
    view.connectivity == Connectivity::Online && !view.machine.drain
}

/// Processors from thousandths: `2.5`, `1`, `0,25` in Portuguese.
#[must_use]
pub fn cpus(lang: Lang, millis: u64) -> String {
    let whole = millis / 1000;
    let rest = millis % 1000;
    if rest == 0 {
        return whole.to_string();
    }
    let fraction = format!("{rest:03}");
    let fraction = fraction.trim_end_matches('0');
    let separator = match lang {
        Lang::Es | Lang::Pt => ',',
        _ => '.',
    };
    format!("{whole}{separator}{fraction}")
}

/// A duration as its largest unit: `45s`, `3m`, `2h`, `5d`.
#[must_use]
pub fn span(seconds: u64) -> String {
    match seconds {
        0..=59 => format!("{seconds}s"),
        60..=3599 => format!("{}m", seconds / 60),
        3600..=86_399 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86_400),
    }
}

/// How long ago `then` was, by the clock of this computer at `now`; a dash
/// for a time that was never set.
#[must_use]
pub fn ago(texts: &Texts, now: u64, then: u64) -> String {
    if then == 0 {
        return "–".to_string();
    }
    texts.fill("cli.pool.ago", &[("time", &span(now.saturating_sub(then)))])
}

/// A moment, shortened to the minute, in the one form the server sends.
fn when(unix: u64) -> String {
    format::timestamp(&rfc3339(unix))
}

fn used_percent(total: u64, free: u64) -> Option<f64> {
    if total == 0 {
        return None;
    }
    // Precision lost above 2^53 does not show in a whole percentage.
    #[allow(clippy::cast_precision_loss)]
    let percent = total.saturating_sub(free) as f64 / total as f64 * 100.0;
    Some(percent)
}

/// The share of a machine's processors in use, by its newest sample.
#[must_use]
pub fn cpu_used(machine: &Machine) -> Option<f64> {
    let sample = machine.sample.as_ref()?;
    used_percent(u64::from(machine.cpu_cores) * 1000, sample.cpu_free_millis)
}

/// The share of a machine's memory in use, by its newest sample.
#[must_use]
pub fn memory_used(machine: &Machine) -> Option<f64> {
    let sample = machine.sample.as_ref()?;
    used_percent(machine.memory_bytes, sample.memory_free_bytes)
}

fn disk_used(machine: &Machine) -> Option<f64> {
    let sample = machine.sample.as_ref()?;
    used_percent(machine.disk_bytes, sample.disk_free_bytes)
}

fn meter_cell(texts: &Texts, label: &str, percent: Option<f64>, limit: f64) -> Cell {
    match percent {
        Some(percent) if percent.is_finite() => Cell::Meter {
            percent: percent.clamp(0.0, 100.0),
            label: texts.t(label),
            limit: Some(limit),
            usual: None,
        },
        _ => Cell::Empty,
    }
}

/// What a machine still has free for a new attempt:
/// `2.5 CPU · 3.1 GB · 2 slots · GPU 0`.
#[must_use]
pub fn free_text(texts: &Texts, view: &MachineView) -> String {
    let available = &view.available;
    let mut text = format!(
        "{} CPU · {} · {}",
        cpus(texts.lang, available.cpu_millis),
        format::bytes(texts.lang, available.memory_bytes),
        texts.count("cli.pool.slots", u64::from(available.tasks)),
    );
    if !available.free_gpus.is_empty() {
        let gpus: Vec<String> = available.free_gpus.iter().map(|id| clean(id)).collect();
        text = format!("{text} · GPU {}", gpus.join(", "));
    }
    text
}

/// The notice for a pool that is off.
#[must_use]
pub fn pool_off(texts: &Texts) -> Block {
    Block::Notice {
        title: texts.t("tui.pool"),
        tone: Tone::NotConfigured,
        text: texts.t("cli.pool.off"),
        detail: Some(texts.t("state.not_configured_hint")),
        code: Some("[pool]\nenabled = true".into()),
    }
}

fn empty(title: String, text: String) -> Block {
    Block::Notice {
        title,
        tone: Tone::Empty,
        text,
        detail: None,
        code: None,
    }
}

fn columns(texts: &Texts, headings: &[(&str, bool)]) -> Vec<Column> {
    headings
        .iter()
        .map(|(key, numeric)| Column {
            label: texts.t(key),
            numeric: *numeric,
        })
        .collect()
}

/// The machines of the pool as a table, one row per machine, in the
/// list's order; a notice when there is none.
#[must_use]
pub fn machines_block(texts: &Texts, list: &MachineList, now: u64) -> Block {
    if list.machines.is_empty() {
        return empty(
            texts.t("cli.pool.machines"),
            texts.t("cli.pool.no_machines"),
        );
    }
    let rows = list
        .machines
        .iter()
        .map(|view| {
            let machine = &view.machine;
            let state = machine_state(texts, view);
            vec![
                Cell::text(machine.id.to_string()),
                Cell::code(&machine.name),
                Cell::Status {
                    health: state.health,
                    label: state.label,
                },
                meter_cell(
                    texts,
                    "cli.pool.cpu",
                    cpu_used(machine),
                    ui::PROCESSOR_LIMIT,
                ),
                meter_cell(
                    texts,
                    "cli.pool.memory",
                    memory_used(machine),
                    ui::MEMORY_LIMIT,
                ),
                Cell::text(free_text(texts, view)),
                Cell::text(format!(
                    "{}/{}",
                    view.attempts, machine.allocatable.max_tasks
                )),
                Cell::text(format!("{}/{}", machine.os, machine.arch)),
                Cell::text(ago(texts, now, machine.last_seen_unix)),
            ]
        })
        .collect();
    Block::Table {
        title: texts.t("cli.pool.machines"),
        note: None,
        columns: columns(
            texts,
            &[
                ("cli.pool.col.id", true),
                ("cli.col.name", false),
                ("cli.pool.col.state", false),
                ("cli.pool.cpu", false),
                ("cli.pool.memory", false),
                ("cli.pool.col.free", false),
                ("cli.pool.col.attempts", true),
                ("cli.col.os", false),
                ("cli.pool.col.last_seen", false),
            ],
        ),
        rows,
    }
}

/// The machines' lines, each row leading to its machine; the notice of a
/// pool that is off.
#[must_use]
pub fn machines_lines(texts: &Texts, list: &MachineList, now: u64) -> Vec<Line> {
    if !list.enabled {
        return render::blocks(&[pool_off(texts)]);
    }
    let actions = list
        .machines
        .iter()
        .map(|view| Some(LineAction::Machine(view.machine.id)))
        .collect();
    render::table_with_actions(&machines_block(texts, list, now), actions)
}

/// Why a task ended as it did, or waits: its reason, else why it is in the
/// queue.
fn task_why(reason: Option<&str>, waiting: Option<&str>) -> Cell {
    match (reason, waiting) {
        (Some(reason), _) => Cell::text(reason),
        (None, Some(waiting)) => Cell::Warning {
            text: waiting.to_string(),
        },
        (None, None) => Cell::Empty,
    }
}

/// Tasks as a table, newest first as the server lists them.
#[must_use]
pub fn tasks_block(texts: &Texts, tasks: &[TaskSummary], names: &Names) -> Block {
    if tasks.is_empty() {
        return empty(texts.t("cli.pool.tasks"), texts.t("cli.pool.no_tasks"));
    }
    let rows = tasks
        .iter()
        .map(|task| {
            vec![
                Cell::text(task.id.to_string()),
                Cell::code(&task.name),
                task_state(texts, task.state),
                Cell::text(task.generation.to_string()),
                task.machine
                    .map_or(Cell::Empty, |id| Cell::code(machine_name(names, id))),
                Cell::text(&task.profile),
                Cell::text(format::timestamp(&task.submitted_at)),
                task_why(task.reason.as_deref(), task.waiting.as_deref()),
            ]
        })
        .collect();
    Block::Table {
        title: texts.t("cli.pool.tasks"),
        note: None,
        columns: columns(
            texts,
            &[
                ("cli.pool.col.id", true),
                ("cli.col.name", false),
                ("cli.pool.col.state", false),
                ("cli.pool.col.attempt", true),
                ("cli.pool.col.machine", false),
                ("cli.pool.col.profile", false),
                ("cli.pool.col.submitted", false),
                ("cli.pool.col.why", false),
            ],
        ),
        rows,
    }
}

/// The tasks' lines, each row leading to its task.
#[must_use]
pub fn tasks_lines(texts: &Texts, tasks: &[TaskSummary], names: &Names) -> Vec<Line> {
    let actions = tasks
        .iter()
        .map(|task| Some(LineAction::Task(task.id)))
        .collect();
    render::table_with_actions(&tasks_block(texts, tasks, names), actions)
}

/// The pool in one block: how many machines take work, and how many tasks
/// run, wait or need an operator.
#[must_use]
pub fn summary_block(texts: &Texts, data: &PoolData) -> Block {
    let machines = &data.machines.machines;
    let ready = machines.iter().filter(|view| takes_work(view)).count();
    let (health, headline) = if machines.is_empty() {
        (Health::Unknown, texts.t("cli.pool.no_machines"))
    } else {
        let health = if ready == machines.len() {
            Health::Up
        } else if ready > 0 {
            Health::Degraded
        } else {
            Health::Down
        };
        let headline = texts.fill(
            "cli.pool.taking_work",
            &[
                ("ready", &ready.to_string()),
                ("total", &machines.len().to_string()),
            ],
        );
        (health, headline)
    };
    let count = |states: &[TaskState]| {
        data.tasks
            .tasks
            .iter()
            .filter(|task| states.contains(&task.state))
            .count()
            .to_string()
    };
    let facts = vec![
        Fact {
            value: count(&[TaskState::Running]),
            label: texts.t("cli.pool.fact.running"),
        },
        Fact {
            value: count(&[
                TaskState::Queued,
                TaskState::Reserved,
                TaskState::Dispatched,
            ]),
            label: texts.t("cli.pool.fact.waiting"),
        },
        Fact {
            value: count(&[TaskState::AttemptUncertain, TaskState::Uncertain]),
            label: texts.t("cli.pool.fact.uncertain"),
        },
    ];
    Block::Hero {
        eyebrow: texts.t("tui.pool"),
        headline,
        health,
        facts,
    }
}

/// The Pool tab of the terminal interface: the summary, the machines and
/// the newest tasks, each row leading to its own view.
#[must_use]
pub fn overview_lines(texts: &Texts, data: &PoolData) -> Vec<Line> {
    if !data.machines.enabled {
        return render::blocks(&[pool_off(texts)]);
    }
    let names = names(&data.machines);
    let mut lines = render::blocks(&[summary_block(texts, data)]);
    lines.push(Line::blank());
    lines.extend(machines_lines(texts, &data.machines, data.now));
    lines.push(Line::blank());
    lines.extend(tasks_lines(texts, &data.tasks.tasks, &names));
    lines
}

// ------------------------------------------------------------------ machine

fn limits_text(texts: &Texts, limits: &[Limit]) -> String {
    if limits.is_empty() {
        return texts.t("cli.pool.none");
    }
    limits
        .iter()
        .map(|limit| texts.t(&format!("cli.pool.limit.{}", limit.slug())))
        .collect::<Vec<_>>()
        .join(", ")
}

/// One machine in full: what it is, what it lends the pool and what is
/// free, its load, its runners and the limits each enforces, its GPUs and
/// its labels (an operator's, and the ones it announces itself).
#[must_use]
pub fn machine_blocks(texts: &Texts, view: &MachineView, now: u64) -> Vec<Block> {
    let machine = &view.machine;
    let lang = texts.lang;
    let system = match &machine.os_version {
        Some(version) => format!("{} {version}", machine.os),
        None => machine.os.to_string(),
    };
    let mut lines = vec![
        format!(
            "{system} · {} · {} CPU · {} · {}",
            machine.arch,
            machine.cpu_cores,
            format::bytes(lang, machine.memory_bytes),
            texts.fill(
                "cli.pool.disk_of",
                &[("size", &format::bytes(lang, machine.disk_bytes))]
            ),
        ),
        texts.fill(
            "cli.pool.lends",
            &[
                ("cpu", &cpus(lang, machine.allocatable.cpu_millis)),
                (
                    "memory",
                    &format::bytes(lang, machine.allocatable.memory_bytes),
                ),
                ("disk", &format::bytes(lang, machine.allocatable.disk_bytes)),
                (
                    "tasks",
                    &texts.count("cli.pool.slots", u64::from(machine.allocatable.max_tasks)),
                ),
            ],
        ),
        texts.fill("cli.pool.free_now", &[("free", &free_text(texts, view))]),
        texts.fill("cli.pool.holding", &[("count", &view.attempts.to_string())]),
    ];
    if let Some(group) = &machine.storage_group {
        lines.push(texts.fill("cli.pool.storage_group", &[("group", group)]));
    }
    if let Some(version) = &view.wanted_agent_version {
        lines.push(texts.fill("cli.pool.wanted_version", &[("version", version)]));
    }
    lines.push(match &machine.sample {
        Some(sample) => texts.fill(
            "cli.pool.sample",
            &[
                ("seq", &sample.seq.to_string()),
                ("ago", &ago(texts, now, sample.received_unix)),
            ],
        ),
        None => texts.t("cli.pool.no_sample"),
    });
    let card = Card {
        title: machine.name.clone(),
        eyebrow: Some(format!(
            "#{} · {}",
            machine.id,
            texts.t(&format!("cli.pool.origin.{}", machine.origin.slug()))
        )),
        subtitle: None,
        lines,
        status: Some(machine_state(texts, view)),
        meters: vec![
            Meter {
                label: texts.t("cli.pool.cpu"),
                percent: cpu_used(machine),
                limit: Some(ui::PROCESSOR_LIMIT),
                ..Meter::default()
            },
            Meter {
                label: texts.t("cli.pool.memory"),
                percent: memory_used(machine),
                limit: Some(ui::MEMORY_LIMIT),
                ..Meter::default()
            },
            Meter {
                label: texts.t("cli.pool.disk"),
                percent: disk_used(machine),
                limit: Some(ui::DISK_LIMIT),
                ..Meter::default()
            },
        ],
        footer: Some(texts.fill(
            "cli.pool.seen",
            &[
                ("joined", &when(machine.joined_unix)),
                ("ago", &ago(texts, now, machine.last_seen_unix)),
                ("incarnation", &machine.incarnation.to_string()),
                ("agent", machine.agent_version.as_deref().unwrap_or("–")),
            ],
        )),
        ..Card::default()
    };
    let mut blocks = vec![Block::Cards {
        title: String::new(),
        style: CardStyle::Panel,
        cards: vec![card],
    }];
    let runners = machine
        .runners
        .iter()
        .map(|runner| {
            let enforces = runner.enforces;
            let enforced: Vec<Limit> = [
                (enforces.cpu, Limit::Cpu),
                (enforces.memory, Limit::Memory),
                (enforces.disk, Limit::Disk),
                (enforces.time, Limit::Time),
                (enforces.network, Limit::Network),
            ]
            .into_iter()
            .filter_map(|(yes, limit)| yes.then_some(limit))
            .collect();
            // A runner whose tasks run on another platform than the
            // machine's (Linux containers on a Mac) says which.
            let kind = match runner.platform {
                Some(platform) => format!("{} {platform}", runner.kind.slug()),
                None => runner.kind.slug().to_string(),
            };
            vec![Cell::code(kind), Cell::text(limits_text(texts, &enforced))]
        })
        .collect();
    blocks.push(Block::Table {
        title: texts.t("cli.pool.runners"),
        note: None,
        columns: columns(
            texts,
            &[
                ("cli.pool.col.runner", false),
                ("cli.pool.col.enforces", false),
            ],
        ),
        rows: runners,
    });
    if !machine.gpus.is_empty() {
        let rows = machine
            .gpus
            .iter()
            .map(|gpu| {
                let free = view.available.free_gpus.contains(&gpu.id);
                vec![
                    Cell::code(&gpu.id),
                    Cell::text(&gpu.name),
                    Cell::optional(gpu.vendor.as_deref()),
                    gpu.memory_bytes
                        .map_or(Cell::Empty, |bytes| Cell::text(format::bytes(lang, bytes))),
                    Cell::Status {
                        health: if free { Health::Up } else { Health::Unknown },
                        label: texts.t(if free {
                            "cli.pool.gpu_free"
                        } else {
                            "cli.pool.gpu_held"
                        }),
                    },
                ]
            })
            .collect();
        blocks.push(Block::Table {
            title: texts.t("cli.pool.gpus"),
            note: None,
            columns: columns(
                texts,
                &[
                    ("cli.pool.col.device", false),
                    ("cli.col.name", false),
                    ("cli.pool.col.vendor", false),
                    ("cli.pool.memory", true),
                    ("cli.pool.col.state", false),
                ],
            ),
            rows,
        });
    }
    let labels: Vec<Vec<Cell>> = machine
        .labels
        .iter()
        .map(|(key, value)| {
            let from = if paapeos_core::pool::is_self_label(key) {
                "cli.pool.label_from.machine"
            } else {
                "cli.pool.label_from.operator"
            };
            vec![
                Cell::code(key),
                Cell::text(value),
                Cell::text(texts.t(from)),
            ]
        })
        .collect();
    let labels_block = Block::Table {
        title: texts.t("cli.pool.labels"),
        note: Some(texts.t("cli.pool.labels_note")),
        columns: columns(
            texts,
            &[
                ("cli.pool.col.key", false),
                ("cli.pool.col.value", false),
                ("cli.pool.col.from", false),
            ],
        ),
        rows: labels,
    };
    let no_labels = machine.labels.is_empty();
    blocks.push(if no_labels {
        empty(texts.t("cli.pool.labels"), texts.t("cli.pool.no_labels"))
    } else {
        labels_block
    });
    blocks
}

// --------------------------------------------------------------------- task

/// Why the scheduler left a machine out, in words.
#[must_use]
pub fn reason(texts: &Texts, reason: &Reason) -> String {
    match reason {
        Reason::Arch { wanted, has } => texts.fill(
            "cli.pool.reason.arch",
            &[("wanted", wanted.slug()), ("has", has.slug())],
        ),
        Reason::LowBattery { percent, min } => texts.fill(
            "cli.pool.reason.low_battery",
            &[("percent", &percent.to_string()), ("min", &min.to_string())],
        ),
        Reason::Hot {
            millicelsius: Some(millicelsius),
        } => texts.fill(
            "cli.pool.reason.hot",
            &[("degrees", &Power::celsius(*millicelsius).to_string())],
        ),
        Reason::Hot { .. } => texts.t("cli.pool.reason.throttled"),
        Reason::Os { wanted, has } => texts.fill(
            "cli.pool.reason.os",
            &[("wanted", wanted.slug()), ("has", has.slug())],
        ),
        Reason::Isolation { missing } => texts.fill(
            "cli.pool.reason.isolation",
            &[("limits", &limits_text(texts, missing))],
        ),
        Reason::Label { key, wanted, has } => match has {
            Some(has) => texts.fill(
                "cli.pool.reason.label_differs",
                &[("key", key), ("wanted", wanted), ("has", has)],
            ),
            None => texts.fill(
                "cli.pool.reason.label_missing",
                &[("key", key), ("wanted", wanted)],
            ),
        },
        Reason::TooSmall {
            resource,
            requested,
            allocatable,
        } => texts.fill(
            "cli.pool.reason.too_small",
            &[
                ("resource", &resource_name(texts, *resource)),
                ("requested", &amount(texts, *resource, *requested)),
                ("most", &amount(texts, *resource, *allocatable)),
            ],
        ),
        Reason::Insufficient {
            resource,
            requested,
            available,
        } => texts.fill(
            "cli.pool.reason.insufficient",
            &[
                ("resource", &resource_name(texts, *resource)),
                ("requested", &amount(texts, *resource, *requested)),
                ("free", &amount(texts, *resource, *available)),
            ],
        ),
        Reason::Held { task } => texts.fill("cli.pool.reason.held", &[("task", &task.to_string())]),
        Reason::Refused { message, .. } => {
            texts.fill("cli.pool.reason.refused", &[("message", message)])
        }
        other => texts.t(&format!("cli.pool.reason.{}", other.slug())),
    }
}

fn resource_name(texts: &Texts, resource: Resource) -> String {
    texts.t(&format!("cli.pool.resource.{}", resource.slug()))
}

fn amount(texts: &Texts, resource: Resource, value: u64) -> String {
    match resource {
        Resource::Cpu => cpus(texts.lang, value),
        Resource::Memory | Resource::Disk => format::bytes(texts.lang, value),
        _ => value.to_string(),
    }
}

/// A score's parts: `total 72 = slack 80, spread 75, GPU −0, locality 1`.
#[must_use]
pub fn score(texts: &Texts, score: &Score) -> String {
    texts.fill(
        "cli.pool.score",
        &[
            ("total", &score.total.to_string()),
            ("slack", &score.slack.to_string()),
            ("spread", &score.spread.to_string()),
            ("gpu", &score.gpu_penalty.to_string()),
            ("locality", &score.locality.to_string()),
        ],
    )
}

fn env_text(texts: &Texts, var: &EnvVar) -> String {
    let name = clean(&var.name);
    match (&var.secret, &var.value, var.sensitive) {
        (Some(secret), _, _) => texts.fill(
            "cli.pool.env_secret",
            &[("name", &name), ("secret", &clean(secret))],
        ),
        (None, Some(_), true) => format!("{name}={REDACTED}"),
        (None, Some(value), false) => format!("{name}={}", clean(value)),
        (None, None, _) => name,
    }
}

/// Words as one line, each that needs it in quotes; for reading, never for
/// a shell.
fn words<'a>(words: impl IntoIterator<Item = &'a str>) -> String {
    words
        .into_iter()
        .map(|word| {
            if word.is_empty() || word.contains(char::is_whitespace) {
                format!("{word:?}")
            } else {
                word.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn spec_lines(texts: &Texts, spec: &TaskSpec) -> Vec<String> {
    let mut lines = Vec::new();
    let env = match spec {
        TaskSpec::Process(process) => {
            let line = words(
                std::iter::once(process.command.as_str())
                    .chain(process.args.iter().map(String::as_str)),
            );
            lines.push(texts.fill("cli.pool.runs", &[("command", &line)]));
            if let Some(workdir) = &process.workdir {
                lines.push(texts.fill("cli.pool.workdir", &[("path", workdir)]));
            }
            &process.env
        }
        TaskSpec::Container(container) => {
            let program: Vec<&str> = container
                .command
                .iter()
                .map(String::as_str)
                .chain(container.args.iter().map(String::as_str))
                .collect();
            let command = if program.is_empty() {
                texts.t("cli.pool.image_program")
            } else {
                words(program)
            };
            lines.push(texts.fill(
                "cli.pool.runs_image",
                &[("image", &container.image), ("command", &command)],
            ));
            &container.env
        }
        TaskSpec::VirtualMachine(vm) => {
            let line = words(
                std::iter::once(vm.command.as_str()).chain(vm.args.iter().map(String::as_str)),
            );
            lines.push(texts.fill(
                "cli.pool.runs_vm",
                &[("image", &vm.image.to_string()), ("command", &line)],
            ));
            &vm.env
        }
        _ => {
            lines.push(texts.t("cli.pool.spec_unknown"));
            return lines;
        }
    };
    if !env.is_empty() {
        let vars: Vec<String> = env.iter().map(|var| env_text(texts, var)).collect();
        lines.push(texts.fill("cli.pool.env", &[("vars", &vars.join(", "))]));
    }
    lines
}

fn input_text(texts: &Texts, input: &Input) -> String {
    match input {
        Input::Bundle { digest, path } => texts.fill(
            "cli.pool.input_bundle",
            &[
                ("digest", &digest.to_string()),
                ("path", path.as_deref().unwrap_or(".")),
            ],
        ),
        Input::Git { url, commit, path } => texts.fill(
            "cli.pool.input_git",
            &[
                ("url", url),
                ("commit", commit),
                ("path", path.as_deref().unwrap_or(".")),
            ],
        ),
        _ => texts.t("cli.pool.input_unknown"),
    }
}

fn labels_text(labels: &BTreeMap<String, String>) -> String {
    labels
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a task needs, in one line.
#[must_use]
pub fn needs_text(texts: &Texts, requirements: &Requirements) -> String {
    let lang = texts.lang;
    let mut parts = vec![
        format!("{} CPU", cpus(lang, requirements.cpu_millis)),
        format::bytes(lang, requirements.memory_bytes),
    ];
    if requirements.disk_bytes > 0 {
        parts.push(texts.fill(
            "cli.pool.disk_of",
            &[("size", &format::bytes(lang, requirements.disk_bytes))],
        ));
    }
    parts.push(texts.fill(
        "cli.pool.at_most",
        &[("time", &span(requirements.timeout_seconds))],
    ));
    match (requirements.os, requirements.arch) {
        (Some(os), Some(arch)) => parts.push(format!("{os}/{arch}")),
        (Some(os), None) => parts.push(os.to_string()),
        (None, Some(arch)) => parts.push(arch.to_string()),
        (None, None) => {}
    }
    if let Some(gpu) = &requirements.gpu {
        let mut text = format!("{} GPU", gpu.count);
        if let Some(vendor) = &gpu.vendor {
            text = format!("{text} {vendor}");
        }
        if let Some(memory) = gpu.min_memory_bytes {
            text = format!("{text} ≥ {}", format::bytes(lang, memory));
        }
        parts.push(text);
    }
    if !requirements.runners.is_empty() {
        let runners: Vec<&str> = requirements.runners.iter().map(|r| r.slug()).collect();
        parts.push(runners.join("|"));
    }
    parts.push(texts.t(&format!(
        "cli.pool.isolation.{}",
        match requirements.isolation {
            paapeos_core::pool::Isolation::Required => "required",
            _ => "best_effort",
        }
    )));
    if requirements.network == paapeos_core::pool::NetworkAccess::None {
        parts.push(texts.t("cli.pool.no_network"));
    }
    parts.join(" · ")
}

fn attempt_row(texts: &Texts, attempt: &Attempt, names: &Names) -> Vec<Cell> {
    let ended = attempt
        .finished_unix
        .map_or(Cell::Empty, |unix| Cell::text(when(unix)));
    vec![
        Cell::text(attempt.generation.to_string()),
        Cell::code(machine_name(names, attempt.machine)),
        attempt_state(texts, attempt.state),
        attempt
            .exit_code
            .map_or(Cell::Empty, |code| Cell::text(code.to_string())),
        attempt
            .started_unix
            .map_or(Cell::Empty, |unix| Cell::text(when(unix))),
        ended,
        attempt
            .score
            .as_ref()
            .map_or(Cell::Empty, |s| Cell::text(score(texts, s))),
        Cell::optional(attempt.reason.as_deref()),
    ]
}

/// One task in full: what it runs and needs, where it stands and why, its
/// attempts, and what the scheduler thought of every machine (the parts of
/// each score, or the reasons it was left out).
#[must_use]
pub fn task_blocks(texts: &Texts, data: &TaskData) -> Vec<Block> {
    let task: &Task = &data.detail.task;
    let names = &data.names;
    let mut lines = spec_lines(texts, &task.spec);
    for input in &task.inputs {
        lines.push(input_text(texts, input));
    }
    lines.push(texts.fill(
        "cli.pool.needs",
        &[("needs", &needs_text(texts, &task.requirements))],
    ));
    if !task.requirements.labels.is_empty() {
        lines.push(texts.fill(
            "cli.pool.needs_labels",
            &[("labels", &labels_text(&task.requirements.labels))],
        ));
    }
    if !task.requirements.preferred_labels.is_empty() {
        lines.push(texts.fill(
            "cli.pool.prefers_labels",
            &[("labels", &labels_text(&task.requirements.preferred_labels))],
        ));
    }
    lines.push(texts.fill(
        "cli.pool.policy",
        &[
            (
                "retry",
                &texts.t(&format!(
                    "cli.pool.retry.{}",
                    match task.retry {
                        paapeos_core::pool::RetryPolicy::Idempotent => "idempotent",
                        _ => "never",
                    }
                )),
            ),
            ("runs", &task.runs.to_string()),
            ("max", &task.max_attempts.to_string()),
            ("priority", task.priority.slug()),
        ],
    ));
    if let Some(current) = task.current {
        let attempt = data
            .detail
            .attempts
            .iter()
            .find(|attempt| attempt.generation == current);
        let machine = attempt.map_or_else(|| "–".to_string(), |a| machine_name(names, a.machine));
        lines.push(texts.fill(
            "cli.pool.current",
            &[("generation", &current.to_string()), ("machine", &machine)],
        ));
    }
    if let Some(waiting) = &task.waiting {
        lines.push(texts.fill("cli.pool.waiting", &[("why", waiting)]));
    }
    if let Some(reason) = &task.reason {
        lines.push(texts.fill("cli.pool.reason", &[("why", reason)]));
    }
    if task.cancel_requested && !task.state.is_final() {
        lines.push(texts.t("cli.pool.cancel_requested"));
    }
    let mut footer = texts.fill(
        "cli.pool.submitted",
        &[
            ("who", &task.submitted_by),
            ("when", &when(task.submitted_unix)),
        ],
    );
    if let Some(finished) = task.finished_unix {
        footer = format!(
            "{footer} · {}",
            texts.fill("cli.pool.finished", &[("when", &when(finished))])
        );
    }
    let state = task_health(task.state);
    let card = Card {
        title: format!("#{} {}", task.id, task.name),
        eyebrow: Some(format!("{} · {}", task.kind, task.profile)),
        lines,
        status: Some(Status {
            health: state,
            label: texts.t(&format!("cli.task_state.{}", task.state.slug())),
        }),
        footer: Some(footer),
        ..Card::default()
    };
    let mut blocks = vec![Block::Cards {
        title: String::new(),
        style: CardStyle::Panel,
        cards: vec![card],
    }];
    let attempts: Vec<Vec<Cell>> = data
        .detail
        .attempts
        .iter()
        .map(|attempt| attempt_row(texts, attempt, names))
        .collect();
    blocks.push(if attempts.is_empty() {
        empty(
            texts.t("cli.pool.attempts"),
            texts.t("cli.pool.no_attempts"),
        )
    } else {
        Block::Table {
            title: texts.t("cli.pool.attempts"),
            note: None,
            columns: columns(
                texts,
                &[
                    ("cli.pool.col.attempt", true),
                    ("cli.pool.col.machine", false),
                    ("cli.pool.col.state", false),
                    ("cli.pool.col.exit", true),
                    ("cli.pool.col.started", false),
                    ("cli.pool.col.ended", false),
                    ("cli.pool.col.score", false),
                    ("cli.pool.col.why", false),
                ],
            ),
            rows: attempts,
        }
    });
    if !data.detail.why.is_empty() {
        let rows = data
            .detail
            .why
            .iter()
            .map(|verdict| {
                let mut row = vec![Cell::code(&verdict.name)];
                match &verdict.score {
                    Some(s) if verdict.reasons.is_empty() => {
                        row.push(Cell::Status {
                            health: Health::Up,
                            label: texts.t("cli.pool.fits"),
                        });
                        row.push(Cell::text(score(texts, s)));
                    }
                    _ => {
                        let why: Vec<String> =
                            verdict.reasons.iter().map(|r| reason(texts, r)).collect();
                        row.push(Cell::Status {
                            health: Health::Unknown,
                            label: texts.t("cli.pool.left_out"),
                        });
                        row.push(Cell::text(why.join("; ")));
                    }
                }
                row
            })
            .collect();
        blocks.push(Block::Table {
            title: texts.t("cli.pool.why"),
            note: Some(texts.t("cli.pool.why_note")),
            columns: columns(
                texts,
                &[
                    ("cli.pool.col.machine", false),
                    ("cli.pool.col.verdict", false),
                    ("cli.pool.col.details", false),
                ],
            ),
            rows,
        });
    }
    blocks
}

// ------------------------------------------------------------------- output

/// Task output made safe for a terminal: line breaks kept (a carriage
/// return becomes one), every other control character shown escaped.
#[must_use]
pub fn clean_output(text: &str) -> String {
    clean_document(&text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// The muted line that starts an attempt's output.
#[must_use]
pub fn attempt_heading(texts: &Texts, generation: u32) -> Line {
    Line::of(
        texts.fill(
            "cli.pool.attempt_output",
            &[("generation", &generation.to_string())],
        ),
        Role::Muted,
    )
}

/// How a stream's text looks, and what marks the agent's own words.
#[must_use]
pub fn stream_style(stream: LogStream) -> (Role, &'static str) {
    match stream {
        LogStream::Stdout => (Role::Plain, ""),
        LogStream::Stderr => (Role::Warn, ""),
        _ => (Role::Muted, "[agent] "),
    }
}

/// Output as lines, oldest first: a muted line where an attempt starts,
/// the agent's own words marked as such, the rest as the task wrote it. A
/// line written in two chunks is one line.
#[must_use]
pub fn output_lines(texts: &Texts, chunks: &[TaskLogChunk]) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut generation = None;
    let mut open = false;
    for chunk in chunks {
        if generation != Some(chunk.attempt.generation) {
            generation = Some(chunk.attempt.generation);
            lines.push(attempt_heading(texts, chunk.attempt.generation));
            open = false;
        }
        let text = clean_output(&chunk.chunk.text).replace('\t', "    ");
        if text.is_empty() {
            continue;
        }
        let (role, prefix) = stream_style(chunk.chunk.stream);
        let body = text.strip_suffix('\n').unwrap_or(&text);
        for (index, piece) in body.split('\n').enumerate() {
            match lines.last_mut() {
                Some(last) if index == 0 && open => last.spans.push(Span::new(piece, role)),
                _ => lines.push(Line::of(format!("{prefix}{piece}"), role)),
            }
        }
        // A chunk that does not end its line leaves it open for the next.
        open = !text.ends_with('\n');
    }
    lines
}

#[cfg(test)]
pub(crate) mod tests;
