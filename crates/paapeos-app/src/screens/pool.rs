//! The machine pool's screens: the pool at a glance, one task with its
//! attempts and output, and the forms that enrol a machine and submit a
//! task.
//!
//! Every screen shows what the pool's records say, read through the
//! [`Pool`]'s use cases (redacted as they are for any viewer), or says that
//! the pool is off: nothing is made up. Commands and forms are only put on a
//! screen built for an operator; the server checks the role again, and
//! audits, when they are sent.

use super::{duration, Texts};
use crate::pool::install::{line, Action, Scripts, System};
use crate::pool::{Pool, PoolError, LOGS_PAGE_MAX, TASKS_PAGE_MAX};
use paapeos_core::api::pool::{
    EnrolmentCreated, MachineList, MachineView, PoolRefusalKind, TaskDetail, TaskList, TaskLogChunk,
};
use paapeos_core::model::{time, Health, Module};
use paapeos_core::pool::{
    limits, Arch, ArtifactInfo, Attempt, AttemptState, Connectivity, Input, Isolation, LogCursor,
    LogStream, MachineId, NetworkAccess, Os, Power, Priority, Reason, Resource, RetryPolicy, Score,
    Task, TaskId, TaskSpec, TaskState, Verdict,
};
use paapeos_core::presentation::format;
use paapeos_core::presentation::forms::{self, FieldError, LineFormat, Problem, Values};
use paapeos_core::presentation::i18n::TextKey;
use paapeos_core::presentation::ui::{
    Block, Card, CardStyle, Cell, Choice, Column, Command, Field, FieldKind, LogLine, Meter,
    Screen, Status, Stream, Target, Tone,
};
use paapeos_core::section::{Failure, FailureKind};
use paapeos_core::Section;
use std::collections::BTreeMap;

/// How many of the newest tasks the pool's page lists.
pub const RECENT_TASKS: usize = 25;
/// The most lines of output shown for one attempt: its last ones.
pub const LOG_LINES: usize = 400;
/// The most pages of output read for one task.
const LOG_PAGES: usize = 64;
/// The validities an enrolment token can be given on its form, in seconds.
const TTL_CHOICES: [u64; 4] = [900, 3600, 86_400, 604_800];

/// What to add to the configuration to turn the pool on.
pub const POOL_HINT: &str = "[auth]\nmode = \"token\"\n\n[pool]\nenabled = true\n\n[pool.profiles.builds]\ncommands = [\"cargo\"]";
/// What the join command holds in place of the server's address when the
/// front end does not know it.
pub const SERVER_PLACEHOLDER: &str = "SERVER_URL";
/// What to add for a profile, when the pool has none.
pub const PROFILE_HINT: &str = "[pool.profiles.builds]\ncommands = [\"cargo\"]";

/// What the pool's page shows, read when the page is built.
#[derive(Debug, Clone, PartialEq)]
pub struct PoolOverview {
    /// Every machine; [`Section::NotConfigured`] when the pool is off.
    pub machines: Section<MachineList>,
    /// The tasks that are not final, newest first.
    pub active: Section<TaskList>,
    /// The newest tasks, with their attempts, newest first.
    pub recent: Section<Vec<TaskDetail>>,
    /// When it was read, in seconds since 1970 (UTC).
    pub now: u64,
}

impl PoolOverview {
    /// The pool is off: nothing is configured.
    #[must_use]
    pub fn off(now: u64) -> PoolOverview {
        PoolOverview {
            machines: Section::NotConfigured,
            active: Section::NotConfigured,
            recent: Section::NotConfigured,
            now,
        }
    }

    /// Reads the pool at `now`, or says it is off when `pool` is `None`.
    /// A part that cannot be read is [`Section::Failed`], with its error.
    pub async fn load(pool: Option<&Pool>, now: u64) -> PoolOverview {
        let Some(pool) = pool else {
            return PoolOverview::off(now);
        };
        let (machines, active, recent) = tokio::join!(
            pool.machines(),
            pool.tasks(true, None, TASKS_PAGE_MAX),
            recent_tasks(pool)
        );
        PoolOverview {
            machines: section(machines),
            active: section(active),
            recent: section(recent),
            now,
        }
    }
}

/// The newest tasks with their attempts. A task removed between the two
/// reads is left out.
async fn recent_tasks(pool: &Pool) -> Result<Vec<TaskDetail>, PoolError> {
    let list = pool.tasks(false, None, RECENT_TASKS).await?;
    let mut details = Vec::with_capacity(list.tasks.len());
    for summary in &list.tasks {
        match pool.task(summary.id).await {
            Ok(detail) => details.push(detail),
            Err(PoolError::Refused(refusal)) if refusal.kind == PoolRefusalKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(details)
}

fn section<T>(result: Result<T, PoolError>) -> Section<T> {
    match result {
        Ok(value) => Section::Ready(value),
        Err(error) => Section::Failed(failure(&error)),
    }
}

/// A pool error as a [`Failure`] a screen shows.
#[must_use]
pub fn failure(error: &PoolError) -> Failure {
    match error {
        PoolError::Refused(refusal) => {
            let kind = match refusal.kind {
                PoolRefusalKind::NotFound => FailureKind::NotFound,
                PoolRefusalKind::Invalid => FailureKind::Invalid,
                PoolRefusalKind::Policy => FailureKind::Unauthorized,
                _ => FailureKind::Other,
            };
            Failure::new(kind, refusal.message.clone())
        }
        PoolError::Unavailable(message) => Failure::new(FailureKind::Unreachable, message.clone()),
    }
}

/// What one task's page shows, read when the page is built.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskPage {
    /// The task, redacted, with its attempts and the scheduler's verdicts.
    pub detail: TaskDetail,
    /// Its output, oldest first, each chunk with its attempt.
    pub logs: Section<Vec<TaskLogChunk>>,
    /// The files its attempts left, oldest attempt first.
    pub files: Section<Vec<ArtifactInfo>>,
    /// Whether there was more output than was read.
    pub truncated: bool,
    /// The names of the pool's machines, by id.
    pub machines: BTreeMap<MachineId, String>,
    /// When it was read, in seconds since 1970 (UTC).
    pub now: u64,
}

impl TaskPage {
    /// Reads task `id` at `now`: the task, its output, and the names of the
    /// machines it was placed on.
    ///
    /// # Errors
    ///
    /// The pool's error when the task itself cannot be read: a
    /// [`PoolRefusalKind::NotFound`] refusal for a task that does not exist.
    /// Output or machine names that cannot be read only leave their part
    /// of the page failed or unnamed.
    pub async fn load(pool: &Pool, id: TaskId, now: u64) -> Result<TaskPage, PoolError> {
        let detail = pool.task(id).await?;
        let machines = pool
            .machines()
            .await
            .map(|list| {
                list.machines
                    .into_iter()
                    .map(|view| (view.machine.id, view.machine.name))
                    .collect()
            })
            .unwrap_or_default();
        let (logs, truncated) = match read_logs(pool, id).await {
            Ok((chunks, truncated)) => (Section::Ready(chunks), truncated),
            Err(error) => (Section::Failed(failure(&error)), false),
        };
        let files = match pool.artifacts(id).await {
            Ok(files) => Section::Ready(files),
            Err(error) => Section::Failed(failure(&error)),
        };
        Ok(TaskPage {
            detail,
            files,
            logs,
            truncated,
            machines,
            now,
        })
    }
}

/// Every chunk of a task's output, up to [`LOG_PAGES`] pages, and whether
/// there was more.
async fn read_logs(pool: &Pool, id: TaskId) -> Result<(Vec<TaskLogChunk>, bool), PoolError> {
    let mut chunks = Vec::new();
    let mut after: Option<LogCursor> = None;
    for _ in 0..LOG_PAGES {
        let page = pool.task_logs(id, after, LOGS_PAGE_MAX).await?;
        let full = page.chunks.len() >= LOGS_PAGE_MAX;
        chunks.extend(page.chunks);
        if !full || page.next == after {
            return Ok((chunks, false));
        }
        after = page.next;
    }
    Ok((chunks, true))
}

/// What a form holds when it is drawn again: what was sent, what was wrong
/// with it, and why the pool refused it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormState {
    /// The values, by field name; a new form holds its defaults.
    pub values: Values,
    /// What was wrong with the fields.
    pub errors: Vec<FieldError>,
    /// Why the pool refused what was sent, in its words.
    pub refusal: Option<String>,
}

impl FormState {
    /// A form that holds `values`, with nothing wrong.
    #[must_use]
    pub fn new(values: Values) -> FormState {
        FormState {
            values,
            errors: Vec::new(),
            refusal: None,
        }
    }
}

// ------------------------------------------------------------------ words

impl Texts<'_> {
    /// Whether the screen is built for someone who may carry out commands.
    fn operates(&self) -> bool {
        self.caller.is_some_and(|caller| caller.role.may_act())
    }

    /// `key` with each `{name}` replaced by its value.
    fn fill(&self, key: &str, values: &[(&str, &str)]) -> String {
        values.iter().fold(self.t(key), |text, (name, value)| {
            text.replace(&format!("{{{name}}}"), value)
        })
    }

    /// `label: value`.
    fn labelled(&self, key: &str, value: &str) -> String {
        format!("{}: {value}", self.t(key))
    }

    /// How long ago `unix` was, as seen at `now`.
    fn ago(&self, now: u64, unix: u64) -> String {
        self.fill("pool.ago", &[("time", &duration(now.saturating_sub(unix)))])
    }

    /// A span of seconds in words: `15 minutes`, `1 hour`, `7 days`.
    fn span(&self, seconds: u64) -> String {
        if seconds >= 86_400 && seconds.is_multiple_of(86_400) {
            self.count("pool.days", seconds / 86_400)
        } else if seconds >= 3600 && seconds.is_multiple_of(3600) {
            self.count("pool.hours", seconds / 3600)
        } else {
            self.count("pool.minutes", seconds.div_ceil(60))
        }
    }

    fn task_status(&self, state: TaskState) -> Status {
        Status {
            health: task_health(state),
            label: self.t(state.text_key()),
        }
    }

    fn amount(&self, resource: Resource, value: u64) -> String {
        match resource {
            Resource::Cpu => self.fill(
                "pool.processors_amount",
                &[("count", &format::processors(self.lang, value))],
            ),
            Resource::Memory | Resource::Disk => format::bytes(self.lang, value),
            _ => value.to_string(),
        }
    }

    /// Why the scheduler did not choose a machine, in words.
    fn reason(&self, reason: &Reason) -> String {
        match reason {
            Reason::Offline => self.t("pool.reason.offline"),
            Reason::Stale => self.t("pool.reason.stale"),
            Reason::NotReconciled => self.t("pool.reason.not_reconciled"),
            Reason::Draining => self.t("pool.reason.draining"),
            Reason::OnBattery { .. } => self.t("pool.reason.on_battery"),
            Reason::LowBattery { percent, min } => self.fill(
                "pool.reason.low_battery",
                &[("percent", &percent.to_string()), ("min", &min.to_string())],
            ),
            Reason::Hot {
                millicelsius: Some(millicelsius),
            } => self.fill(
                "pool.reason.hot",
                &[("degrees", &Power::celsius(*millicelsius).to_string())],
            ),
            Reason::Hot { .. } => self.t("pool.reason.throttled"),
            Reason::PowerUnknown => self.t("pool.reason.power_unknown"),
            Reason::Phone => self.t("pool.reason.phone"),
            Reason::NotPhone => self.t("pool.reason.not_phone"),
            Reason::Runner => self.t("pool.reason.runner"),
            Reason::Arch { wanted, has } => self.fill(
                "pool.reason.arch",
                &[("wanted", wanted.slug()), ("has", has.slug())],
            ),
            Reason::Os { wanted, has } => self.fill(
                "pool.reason.os",
                &[("wanted", wanted.slug()), ("has", has.slug())],
            ),
            Reason::Isolation { missing } => {
                let limits: Vec<String> = missing
                    .iter()
                    .map(|limit| self.known("pool.limit", limit.slug()))
                    .collect();
                self.fill("pool.reason.isolation", &[("limits", &limits.join(", "))])
            }
            Reason::Label {
                key,
                wanted,
                has: Some(has),
            } => self.fill(
                "pool.reason.label",
                &[("key", key), ("wanted", wanted), ("has", has)],
            ),
            Reason::Label { key, wanted, .. } => self.fill(
                "pool.reason.label_missing",
                &[("key", key), ("wanted", wanted)],
            ),
            Reason::TooSmall {
                resource,
                requested,
                allocatable,
            } => self.fill(
                "pool.reason.too_small",
                &[
                    ("resource", &self.known("pool.resource", resource.slug())),
                    ("requested", &self.amount(*resource, *requested)),
                    ("allocatable", &self.amount(*resource, *allocatable)),
                ],
            ),
            Reason::Insufficient {
                resource,
                requested,
                available,
            } => self.fill(
                "pool.reason.insufficient",
                &[
                    ("resource", &self.known("pool.resource", resource.slug())),
                    ("requested", &self.amount(*resource, *requested)),
                    ("available", &self.amount(*resource, *available)),
                ],
            ),
            Reason::Held { task } => self.fill("pool.reason.held", &[("task", &task.to_string())]),
            Reason::Refused { message, .. } => {
                self.fill("pool.reason.refused", &[("message", message)])
            }
            _ => self.t("pool.reason.unknown"),
        }
    }

    /// How the scheduler scored a machine, every part of the score shown.
    fn score(&self, score: &Score) -> String {
        self.fill(
            "pool.score",
            &[
                ("total", &score.total.to_string()),
                ("slack", &score.slack.to_string()),
                ("spread", &score.spread.to_string()),
                ("gpu", &score.gpu_penalty.to_string()),
                ("locality", &score.locality.to_string()),
            ],
        )
    }

    /// What is wrong with a field, in words.
    fn problem(&self, problem: &Problem) -> String {
        match problem {
            Problem::Required => self.t("form.required"),
            Problem::WholeNumber => self.t("form.whole_number"),
            Problem::Processors => self.t("form.processors"),
            Problem::Range { min, max } => self.fill(
                "form.range",
                &[("min", &min.to_string()), ("max", &max.to_string())],
            ),
            Problem::Choice => self.t("form.choice"),
            Problem::Line { line, format } => {
                let format = match format {
                    LineFormat::Pair => "KEY=VALUE",
                    LineFormat::Input => "git URL COMMIT [PATH] | bundle sha256:DIGEST [PATH]",
                    _ => "",
                };
                self.fill(
                    "form.line",
                    &[("line", &line.to_string()), ("format", format)],
                )
            }
            Problem::Rule(sentence) => sentence.clone(),
            _ => self.t("form.invalid"),
        }
    }

    /// The notice that only an operator may use what `title` names.
    fn operators_only(&self, title: String) -> Block {
        self.note(title, Tone::Failed, "pool.operators_only")
    }

    /// The notice that says the pool is off, and how to turn it on.
    fn pool_off(&self) -> Block {
        Block::Notice {
            title: self.t("nav.pool"),
            tone: Tone::NotConfigured,
            text: self.t("state.not_configured"),
            detail: Some(self.t("pool.off_hint")),
            code: Some(POOL_HINT.to_string()),
        }
    }
}

/// How a task's state is coloured.
pub(super) fn task_health(state: TaskState) -> Health {
    match state {
        TaskState::Succeeded | TaskState::Running | TaskState::Reserved | TaskState::Dispatched => {
            Health::Up
        }
        TaskState::Uncertain
        | TaskState::Cancelling
        | TaskState::AttemptUncertain
        | TaskState::CancelUncertain => Health::Degraded,
        TaskState::Failed | TaskState::AttemptsExhausted => Health::Down,
        _ => Health::Unknown,
    }
}

/// How an attempt's state is coloured.
fn attempt_health(state: AttemptState) -> Health {
    match state {
        AttemptState::Succeeded
        | AttemptState::Running
        | AttemptState::Reserved
        | AttemptState::Dispatched => Health::Up,
        AttemptState::Uncertain | AttemptState::Fenced | AttemptState::Expired => Health::Degraded,
        AttemptState::Failed | AttemptState::Refused => Health::Down,
        _ => Health::Unknown,
    }
}

/// How a machine's state is coloured, and named: whether the server hears
/// from it, and whether it is drained, followed by what it says of its
/// power.
fn machine_status(tx: &Texts, view: &MachineView) -> Cell {
    let health = match view.connectivity {
        Connectivity::Online if view.machine.drain => Health::Degraded,
        Connectivity::Online => Health::Up,
        Connectivity::Stale => Health::Degraded,
        Connectivity::Offline => Health::Down,
        _ => Health::Unknown,
    };
    let mut parts = vec![tx.t(view.connectivity.text_key())];
    if view.machine.drain {
        parts.push(tx.t("pool.draining"));
    }
    if view.machine.phone {
        parts.push(tx.t("pool.phone"));
    }
    if let Some(power) = view.machine.power() {
        if let Some(percent) = power.battery_percent {
            parts.push(tx.fill("pool.battery", &[("percent", &percent.to_string())]));
        }
        if let Some(charging) = power.charging {
            parts.push(tx.t(if charging {
                "pool.plugged"
            } else {
                "pool.unplugged"
            }));
        }
        if let Some(millicelsius) = power.temperature_millicelsius {
            parts.push(format!("{} °C", Power::celsius(millicelsius)));
        }
        if power.throttled {
            parts.push(tx.t("pool.reason.throttled"));
        }
    }
    if let Some(version) = &view.wanted_agent_version {
        parts.push(tx.fill("pool.wanted_version", &[("version", version)]));
    }
    Cell::Status {
        health,
        label: parts.join(" · "),
    }
}

/// The share of `total` that is not `free`, in percent; `None` when there
/// is no total.
fn used_percent(free: u64, total: u64) -> Option<f64> {
    (total > 0).then(|| {
        #[allow(clippy::cast_precision_loss)] // a share for a bar
        let share = free.min(total) as f64 / total as f64;
        (1.0 - share) * 100.0
    })
}

fn meter(tx: &Texts, key: &str, percent: Option<f64>) -> Cell {
    match percent {
        Some(percent) => Cell::Meter {
            percent,
            label: format!("{} {}", tx.t(key), format::percent(percent)),
        },
        None => Cell::Empty,
    }
}

/// The attempt a task's newest generation is, when it has one.
fn latest(attempts: &[Attempt]) -> Option<&Attempt> {
    attempts.iter().max_by_key(|attempt| attempt.generation)
}

/// How long an attempt ran: from its start to its end, or to `now`.
fn ran_for(attempt: &Attempt, now: u64) -> Cell {
    match attempt.started_unix {
        Some(started) => {
            let end = attempt.finished_unix.unwrap_or(now);
            Cell::text(duration(end.saturating_sub(started)))
        }
        None => Cell::Empty,
    }
}

fn machine_name(machines: &BTreeMap<MachineId, String>, id: MachineId) -> String {
    machines
        .get(&id)
        .cloned()
        .unwrap_or_else(|| format!("#{id}"))
}

fn when(unix: u64) -> String {
    format::timestamp(&time::rfc3339(unix))
}

// --------------------------------------------------------------- overview

/// The pool's page: what it can run now, its machines and its newest
/// tasks; for an operator, the ways to enrol a machine and submit a task.
#[must_use]
pub fn overview(tx: &Texts, data: &PoolOverview) -> Screen {
    if !data.machines.is_configured() {
        return tx.screen(Module::Pool, vec![tx.pool_off()]);
    }
    let mut blocks = Vec::new();
    let mut cards = Vec::new();
    if let Section::Ready(list) = &data.machines {
        cards.push(machines_card(tx, &list.machines));
        cards.push(capacity_card(tx, &list.machines));
    }
    if let Some(card) = tasks_card(tx, &data.active, &data.recent) {
        cards.push(card);
    }
    if !cards.is_empty() {
        blocks.push(Block::Cards {
            title: String::new(),
            style: CardStyle::Panel,
            cards,
        });
    }
    if tx.operates() {
        blocks.push(Block::Cards {
            title: tx.t("pool.operate"),
            style: CardStyle::Poster,
            cards: vec![
                Card {
                    title: tx.t("pool.enrol"),
                    subtitle: Some(tx.t("pool.enrol_text")),
                    target: Some(Target::EnrolmentForm),
                    ..Card::default()
                },
                Card {
                    title: tx.t("pool.new_task"),
                    subtitle: Some(tx.t("pool.new_task_text")),
                    target: Some(Target::TaskForm),
                    ..Card::default()
                },
            ],
        });
    }
    blocks.push(tx.section(
        tx.t("pool.machines"),
        &data.machines,
        POOL_HINT.to_string(),
        |title, list| machines_table(tx, title, &list.machines, data.now),
    ));
    let names: BTreeMap<MachineId, String> = data
        .machines
        .ready()
        .map(|list| {
            list.machines
                .iter()
                .map(|view| (view.machine.id, view.machine.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    blocks.push(tx.section(
        tx.t("pool.recent"),
        &data.recent,
        POOL_HINT.to_string(),
        |title, details| tasks_table(tx, title, details, &names, data.now),
    ));
    tx.screen(Module::Pool, blocks)
}

fn machines_card(tx: &Texts, machines: &[MachineView]) -> Card {
    let count = |connectivity: Connectivity| {
        machines
            .iter()
            .filter(|view| view.connectivity == connectivity)
            .count()
    };
    let total = machines.len();
    let online = count(Connectivity::Online);
    let draining = machines.iter().filter(|view| view.machine.drain).count();
    let health = match (total, online) {
        (0, _) => Health::Unknown,
        (_, 0) => Health::Down,
        _ if online == total => Health::Up,
        _ => Health::Degraded,
    };
    let mut lines = Vec::new();
    for (key, number) in [
        (Connectivity::Stale.text_key(), count(Connectivity::Stale)),
        (
            Connectivity::Offline.text_key(),
            count(Connectivity::Offline),
        ),
        ("pool.draining", draining),
    ] {
        if number > 0 {
            lines.push(tx.labelled(key, &number.to_string()));
        }
    }
    Card {
        title: tx.t("pool.machines"),
        subtitle: Some(tx.fill(
            "pool.online_of",
            &[
                ("online", &online.to_string()),
                ("total", &total.to_string()),
            ],
        )),
        status: Some(tx.status(health)),
        lines,
        ..Card::default()
    }
}

fn capacity_card(tx: &Texts, machines: &[MachineView]) -> Card {
    let working: Vec<&MachineView> = machines
        .iter()
        .filter(|view| view.connectivity == Connectivity::Online && !view.machine.drain)
        .collect();
    let sum =
        |value: fn(&MachineView) -> u64| -> u64 { working.iter().map(|view| value(view)).sum() };
    let free_cpu = sum(|view| view.available.cpu_millis);
    let total_cpu = sum(|view| view.machine.allocatable.cpu_millis);
    let free_memory = sum(|view| view.available.memory_bytes);
    let total_memory = sum(|view| view.machine.allocatable.memory_bytes);
    let free_gpus: usize = working
        .iter()
        .map(|view| view.available.free_gpus.len())
        .sum();
    let total_gpus: usize = working.iter().map(|view| view.machine.gpus.len()).sum();
    let mut lines = vec![
        tx.fill(
            "pool.free_processors",
            &[
                ("free", &format::processors(tx.lang, free_cpu)),
                ("total", &format::processors(tx.lang, total_cpu)),
            ],
        ),
        tx.fill(
            "pool.free_memory",
            &[
                ("free", &format::bytes(tx.lang, free_memory)),
                ("total", &format::bytes(tx.lang, total_memory)),
            ],
        ),
    ];
    if total_gpus > 0 {
        lines.push(tx.fill(
            "pool.free_gpus",
            &[
                ("free", &free_gpus.to_string()),
                ("total", &total_gpus.to_string()),
            ],
        ));
    }
    let meters = if working.is_empty() {
        Vec::new()
    } else {
        vec![
            Meter {
                label: tx.t("pool.processors"),
                percent: used_percent(free_cpu, total_cpu),
            },
            Meter {
                label: tx.t("pool.memory"),
                percent: used_percent(free_memory, total_memory),
            },
        ]
    };
    Card {
        title: tx.t("pool.capacity"),
        subtitle: Some(tx.count("pool.taking_work", working.len() as u64)),
        lines,
        meters,
        footer: Some(tx.t("pool.capacity_note")),
        ..Card::default()
    }
}

fn tasks_card(
    tx: &Texts,
    active: &Section<TaskList>,
    recent: &Section<Vec<TaskDetail>>,
) -> Option<Card> {
    let mut lines = Vec::new();
    if let Section::Ready(list) = active {
        let more = if list.next.is_some() { "+" } else { "" };
        let count = |states: &[TaskState]| {
            let number = list
                .tasks
                .iter()
                .filter(|task| states.contains(&task.state))
                .count();
            format!("{number}{more}")
        };
        lines.push(tx.labelled(
            "pool.task.running",
            &count(&[
                TaskState::Reserved,
                TaskState::Dispatched,
                TaskState::Running,
            ]),
        ));
        lines.push(tx.labelled("pool.task.queued", &count(&[TaskState::Queued])));
        lines.push(tx.labelled(
            "pool.task.uncertain",
            &count(&[TaskState::Uncertain, TaskState::Cancelling]),
        ));
        lines.push(tx.labelled(
            "pool.task.attempt_uncertain",
            &count(&[TaskState::AttemptUncertain]),
        ));
    }
    if let Section::Ready(details) = recent {
        let failed = details
            .iter()
            .filter(|detail| {
                matches!(
                    detail.task.state,
                    TaskState::Failed | TaskState::AttemptsExhausted | TaskState::CancelUncertain
                )
            })
            .count();
        let label = tx.fill(
            "pool.failed_recent",
            &[("count", &details.len().to_string())],
        );
        lines.push(format!("{label}: {failed}"));
    }
    (!lines.is_empty()).then(|| Card {
        title: tx.t("pool.tasks"),
        lines,
        ..Card::default()
    })
}

fn machines_table(tx: &Texts, title: String, machines: &[MachineView], now: u64) -> Block {
    if machines.is_empty() {
        let mut notice = tx.note(title, Tone::Empty, "pool.no_machines");
        if tx.operates() {
            if let Block::Notice { detail, .. } = &mut notice {
                *detail = Some(tx.t("pool.no_machines_hint"));
            }
        }
        return notice;
    }
    let operates = tx.operates();
    let mut columns = vec![
        Column::text(tx.t("pool.col.machine")),
        Column::text(tx.t("pool.col.system")),
        Column::text(tx.t("pool.col.cpu")),
        Column::text(tx.t("pool.col.memory")),
        Column::text(tx.t("pool.col.free")),
        Column::number(tx.t("pool.col.tasks")),
        Column::text(tx.t("pool.col.labels")),
        Column::text(tx.t("pool.col.state")),
        Column::text(tx.t("pool.col.seen")),
    ];
    if operates {
        columns.push(Column::text(tx.t("infra.actions")));
    }
    let rows = machines
        .iter()
        .map(|view| {
            let machine = &view.machine;
            let mut system = format!("{} · {}", machine.arch.slug(), machine.os.slug());
            if !machine.gpus.is_empty() {
                system = format!(
                    "{system} · {}",
                    tx.count("pool.gpus", machine.gpus.len() as u64)
                );
            }
            let cores = u64::from(machine.cpu_cores) * 1000;
            let cpu = machine
                .sample
                .as_ref()
                .and_then(|sample| used_percent(sample.cpu_free_millis, cores));
            let memory = machine
                .sample
                .as_ref()
                .and_then(|sample| used_percent(sample.memory_free_bytes, machine.memory_bytes));
            let free = format!(
                "{} · {}",
                tx.fill(
                    "pool.processors_amount",
                    &[(
                        "count",
                        &format::processors(tx.lang, view.available.cpu_millis)
                    )]
                ),
                format::bytes(tx.lang, view.available.memory_bytes)
            );
            let labels: Vec<String> = machine
                .labels
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect();
            let mut row = vec![
                Cell::text(&machine.name),
                Cell::text(system),
                meter(tx, "pool.col.cpu", cpu),
                meter(tx, "pool.col.memory", memory),
                Cell::text(free),
                Cell::text(format!(
                    "{}/{}",
                    view.attempts, machine.allocatable.max_tasks
                )),
                if labels.is_empty() {
                    Cell::Empty
                } else {
                    Cell::Tags { tags: labels }
                },
                machine_status(tx, view),
                Cell::text(tx.ago(now, machine.last_seen_unix)),
            ];
            if operates {
                let (key, drain) = if machine.drain {
                    ("pool.resume", false)
                } else {
                    ("pool.drain", true)
                };
                row.push(Cell::Command {
                    label: tx.t(key),
                    command: Command::DrainMachine {
                        machine: machine.id,
                        drain,
                    },
                });
            }
            row
        })
        .collect();
    Block::Table {
        title,
        note: Some(tx.t("pool.machines_note")),
        columns,
        rows,
    }
}

fn tasks_table(
    tx: &Texts,
    title: String,
    details: &[TaskDetail],
    machines: &BTreeMap<MachineId, String>,
    now: u64,
) -> Block {
    if details.is_empty() {
        return tx.note(title, Tone::Empty, "pool.no_tasks");
    }
    let columns = vec![
        Column::text(tx.t("pool.col.task")),
        Column::text(tx.t("pool.col.state")),
        Column::text(tx.t("pool.col.machine")),
        Column::number(tx.t("pool.col.attempts")),
        Column::number(tx.t("pool.col.ran_for")),
        Column::text(tx.t("pool.col.submitted")),
        Column::text(tx.t("pool.col.why")),
    ];
    let rows = details
        .iter()
        .map(|detail| {
            let task = &detail.task;
            let attempt = latest(&detail.attempts);
            let status = tx.task_status(task.state);
            vec![
                Cell::Open {
                    text: format!("#{} {}", task.id, task.name),
                    target: Target::Task { task: task.id },
                },
                Cell::Status {
                    health: status.health,
                    label: status.label,
                },
                attempt.map_or(Cell::Empty, |attempt| {
                    Cell::text(machine_name(machines, attempt.machine))
                }),
                Cell::text(format!("{}/{}", task.runs, task.max_attempts)),
                attempt.map_or(Cell::Empty, |attempt| ran_for(attempt, now)),
                Cell::text(tx.ago(now, task.submitted_unix)),
                Cell::optional(task.waiting.as_deref().or(task.reason.as_deref())),
            ]
        })
        .collect();
    Block::Table {
        title,
        note: Some(tx.fill("pool.recent_note", &[("count", &RECENT_TASKS.to_string())])),
        columns,
        rows,
    }
}

// ------------------------------------------------------------------- task

/// One task's page: what it is and needs, what an operator can do with it,
/// its attempts, how the scheduler saw each machine, and its output.
#[must_use]
pub fn task(tx: &Texts, page: &TaskPage) -> Screen {
    let detail = &page.detail;
    let task = &detail.task;
    let mut blocks = vec![Block::Cards {
        title: String::new(),
        style: CardStyle::Panel,
        cards: vec![task_card(tx, task)],
    }];
    if let Some(block) = task_actions(tx, task) {
        blocks.push(block);
    }
    blocks.push(attempts_table(
        tx,
        &detail.attempts,
        &page.machines,
        page.now,
    ));
    if !detail.why.is_empty() {
        blocks.push(why_table(tx, &detail.why));
    }
    blocks.extend(files_block(tx, page));
    blocks.extend(output_blocks(tx, page));
    let mut screen = tx.screen(Module::Pool, blocks);
    screen.title = tx.fill(
        "pool.task_title",
        &[("id", &task.id.to_string()), ("name", &task.name)],
    );
    screen
}

/// The files the task kept, each a download; nothing when it kept none.
fn files_block(tx: &Texts, page: &TaskPage) -> Option<Block> {
    let title = tx.t("pool.files_title");
    match &page.files {
        Section::Ready(files) if !files.is_empty() => Some(Block::Table {
            title,
            note: None,
            columns: vec![
                Column::text(tx.t("files.col.name")),
                Column::number(tx.t("files.size")),
            ],
            rows: files
                .iter()
                .map(|file| {
                    vec![
                        artifact_cell(page.detail.task.id, file, file.name.clone()),
                        Cell::text(format::bytes(tx.lang, file.bytes)),
                    ]
                })
                .collect(),
        }),
        Section::Failed(error) => Some(tx.failed(title, error)),
        _ => None,
    }
}

/// A file of `task` as `text`: a link that downloads it once it arrived
/// whole, else only its name.
pub(crate) fn artifact_cell(task: TaskId, file: &ArtifactInfo, text: String) -> Cell {
    if !file.complete() {
        return Cell::text(text);
    }
    let name: Vec<String> = file.name.split('/').map(path_part).collect();
    Cell::Link {
        text,
        url: format!(
            "/api/v1/tasks/{task}/artifacts/{}/{}",
            file.generation,
            name.join("/")
        ),
    }
}

/// `text` as one part of a path, percent-encoded.
fn path_part(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// What a page shows in place of a task that cannot be read.
#[must_use]
pub fn task_failed(tx: &Texts, id: TaskId, error: &PoolError) -> Screen {
    let title = tx.fill("pool.task_title", &[("id", &id.to_string()), ("name", "")]);
    let block = match error {
        PoolError::Refused(refusal) if refusal.kind == PoolRefusalKind::NotFound => {
            tx.note(title.trim().to_string(), Tone::Empty, "pool.no_such_task")
        }
        PoolError::Refused(refusal) if refusal.kind == PoolRefusalKind::Disabled => tx.pool_off(),
        error => tx.failed(title.trim().to_string(), &failure(error)),
    };
    tx.screen(Module::Pool, vec![block])
}

fn task_card(tx: &Texts, task: &Task) -> Card {
    let mut lines = vec![
        tx.labelled("pool.detail.profile", &task.profile),
        format!(
            "{} · {}",
            tx.labelled(
                "pool.field.priority",
                &tx.known("pool.priority", priority(task.priority))
            ),
            tx.labelled(
                "pool.field.retry",
                &tx.known("pool.retry", retry(task.retry))
            ),
        ),
        tx.fill(
            "pool.detail.attempts",
            &[
                ("count", &task.runs.to_string()),
                ("max", &task.max_attempts.to_string()),
            ],
        ),
        tx.fill(
            "pool.detail.submitted",
            &[
                ("who", &task.submitted_by),
                ("when", &when(task.submitted_unix)),
            ],
        ),
    ];
    if let Some(finished) = task.finished_unix {
        lines.push(tx.labelled("pool.detail.finished", &when(finished)));
    }
    match &task.spec {
        TaskSpec::Process(process) => {
            let mut words = vec![process.command.clone()];
            words.extend(process.args.iter().cloned());
            lines.push(tx.labelled("pool.detail.runs", &words.join(" ")));
            if let Some(workdir) = &process.workdir {
                lines.push(tx.labelled("pool.field.workdir", workdir));
            }
        }
        TaskSpec::Container(container) => {
            lines.push(tx.labelled("pool.field.image", &container.image));
            let mut words: Vec<String> = container.command.iter().cloned().collect();
            words.extend(container.args.iter().cloned());
            if !words.is_empty() {
                lines.push(tx.labelled("pool.detail.runs", &words.join(" ")));
            }
        }
        TaskSpec::VirtualMachine(vm) => {
            lines.push(tx.labelled("pool.runner.vm", &vm.image.to_string()));
            let mut words = vec![vm.command.clone()];
            words.extend(vm.args.iter().cloned());
            lines.push(tx.labelled("pool.detail.runs", &words.join(" ")));
        }
        _ => {}
    }
    let needs = &task.requirements;
    lines.push(
        tx.labelled(
            "pool.detail.needs",
            &[
                tx.amount(Resource::Cpu, needs.cpu_millis),
                tx.labelled("pool.memory", &format::bytes(tx.lang, needs.memory_bytes)),
                tx.labelled("pool.disk", &format::bytes(tx.lang, needs.disk_bytes)),
                tx.fill(
                    "pool.at_most",
                    &[("time", &duration(needs.timeout_seconds))],
                ),
            ]
            .join(" · "),
        ),
    );
    let only: Vec<&str> = needs
        .arch
        .map(Arch::slug)
        .into_iter()
        .chain(needs.os.map(Os::slug))
        .collect();
    if !only.is_empty() {
        lines.push(tx.labelled("pool.detail.only_on", &only.join(" · ")));
    }
    if let Some(gpu) = &needs.gpu {
        lines.push(tx.labelled("pool.field.gpus", &gpu.count.to_string()));
    }
    let pairs = |labels: &BTreeMap<String, String>| {
        labels
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if !needs.labels.is_empty() {
        lines.push(tx.labelled("pool.field.labels", &pairs(&needs.labels)));
    }
    if !needs.preferred_labels.is_empty() {
        lines.push(tx.labelled("pool.field.preferred", &pairs(&needs.preferred_labels)));
    }
    lines.push(format!(
        "{} · {}",
        tx.labelled(
            "pool.field.isolation",
            &tx.known("pool.isolation", isolation(needs.isolation))
        ),
        tx.labelled(
            "pool.field.network",
            &tx.known("pool.network", network(needs.network))
        ),
    ));
    for input in &task.inputs {
        let text = match input {
            Input::Git { url, commit, path } => {
                format!("git {url} {commit} {}", path.as_deref().unwrap_or(""))
            }
            Input::Bundle { digest, path } => {
                format!("bundle {digest} {}", path.as_deref().unwrap_or(""))
            }
            _ => continue,
        };
        lines.push(tx.labelled("pool.detail.input", text.trim_end()));
    }
    let names: Vec<&str> = task
        .spec
        .env()
        .iter()
        .map(|var| var.name.as_str())
        .collect();
    if !names.is_empty() {
        lines.push(tx.fill("pool.detail.env", &[("names", &names.join(", "))]));
    }
    Card {
        title: task.name.clone(),
        eyebrow: Some(tx.fill(
            "pool.detail.eyebrow",
            &[("id", &task.id.to_string()), ("kind", &task.kind)],
        )),
        subtitle: task.waiting.clone().or_else(|| task.reason.clone()),
        lines,
        status: Some(tx.task_status(task.state)),
        ..Card::default()
    }
}

fn priority(priority: Priority) -> &'static str {
    priority.slug()
}

fn retry(retry: RetryPolicy) -> &'static str {
    match retry {
        RetryPolicy::Never => "never",
        RetryPolicy::Idempotent => "idempotent",
        _ => "unknown",
    }
}

fn isolation(isolation: Isolation) -> &'static str {
    match isolation {
        Isolation::Required => "required",
        Isolation::BestEffort => "best_effort",
        _ => "unknown",
    }
}

fn network(network: NetworkAccess) -> &'static str {
    match network {
        NetworkAccess::Allowed => "allowed",
        NetworkAccess::None => "none",
        _ => "unknown",
    }
}

/// What an operator can do with the task now: cancel one that is not
/// final, run again one whose last outcome is not known.
fn task_actions(tx: &Texts, task: &Task) -> Option<Block> {
    if !tx.operates() {
        return None;
    }
    let mut rows = Vec::new();
    if task.state == TaskState::AttemptUncertain && task.has_attempts_left() {
        rows.push(vec![
            Cell::text(tx.t("pool.retry_text")),
            Cell::Command {
                label: tx.t("pool.run_again"),
                command: Command::RetryTask { task: task.id },
            },
        ]);
    }
    if !task.state.is_final() && !task.cancel_requested {
        rows.push(vec![
            Cell::text(tx.t("pool.cancel_text")),
            Cell::Command {
                label: tx.t("pool.cancel"),
                command: Command::CancelTask { task: task.id },
            },
        ]);
    }
    (!rows.is_empty()).then(|| Block::Table {
        title: tx.t("infra.actions"),
        note: None,
        columns: vec![
            Column::text(tx.t("pool.col.what")),
            Column::text(tx.t("action.title")),
        ],
        rows,
    })
}

fn attempts_table(
    tx: &Texts,
    attempts: &[Attempt],
    machines: &BTreeMap<MachineId, String>,
    now: u64,
) -> Block {
    let title = tx.t("pool.attempts");
    if attempts.is_empty() {
        return tx.note(title, Tone::Empty, "pool.no_attempts");
    }
    let mut ordered: Vec<&Attempt> = attempts.iter().collect();
    ordered.sort_by_key(|attempt| std::cmp::Reverse(attempt.generation));
    let rows = ordered
        .into_iter()
        .map(|attempt| {
            let why = match (attempt.state, attempt.uncertain_since_unix) {
                (AttemptState::Uncertain, Some(since)) => Some(tx.fill(
                    "pool.no_contact_since",
                    &[("time", &duration(now.saturating_sub(since)))],
                )),
                _ => attempt.reason.clone(),
            };
            vec![
                Cell::text(attempt.generation.to_string()),
                Cell::text(machine_name(machines, attempt.machine)),
                Cell::Status {
                    health: attempt_health(attempt.state),
                    label: tx.t(attempt.state.text_key()),
                },
                attempt
                    .score
                    .as_ref()
                    .map_or(Cell::Empty, |score| Cell::text(tx.score(score))),
                attempt
                    .started_unix
                    .map_or(Cell::Empty, |started| Cell::text(when(started))),
                ran_for(attempt, now),
                attempt
                    .exit_code
                    .map_or(Cell::Empty, |code| Cell::code(code.to_string())),
                Cell::optional(why.as_deref()),
            ]
        })
        .collect();
    Block::Table {
        title,
        note: Some(tx.t("pool.attempts_note")),
        columns: vec![
            Column::number(tx.t("pool.col.attempt")),
            Column::text(tx.t("pool.col.machine")),
            Column::text(tx.t("pool.col.state")),
            Column::text(tx.t("pool.col.score")),
            Column::text(tx.t("pool.col.started")),
            Column::number(tx.t("pool.col.ran_for")),
            Column::number(tx.t("pool.col.exit")),
            Column::text(tx.t("pool.col.why")),
        ],
        rows,
    }
}

fn why_table(tx: &Texts, verdicts: &[Verdict]) -> Block {
    let rows = verdicts
        .iter()
        .map(|verdict| {
            vec![
                Cell::text(&verdict.name),
                verdict
                    .score
                    .as_ref()
                    .map_or(Cell::Empty, |score| Cell::text(tx.score(score))),
                if verdict.reasons.is_empty() {
                    Cell::text(tx.t("pool.fits"))
                } else {
                    Cell::Tags {
                        tags: verdict
                            .reasons
                            .iter()
                            .map(|reason| tx.reason(reason))
                            .collect(),
                    }
                },
            ]
        })
        .collect();
    Block::Table {
        title: tx.t("pool.why"),
        note: Some(tx.t("pool.why_note")),
        columns: vec![
            Column::text(tx.t("pool.col.machine")),
            Column::text(tx.t("pool.col.score")),
            Column::text(tx.t("pool.col.why")),
        ],
        rows,
    }
}

/// The output of every attempt, newest attempt first, each its last
/// [`LOG_LINES`] lines.
fn output_blocks(tx: &Texts, page: &TaskPage) -> Vec<Block> {
    let title = tx.t("pool.output");
    let chunks = match &page.logs {
        Section::Ready(chunks) => chunks,
        Section::Failed(error) => return vec![tx.failed(title, error)],
        Section::NotConfigured => return Vec::new(),
    };
    if chunks.is_empty() {
        return vec![tx.note(title, Tone::Empty, "pool.no_output")];
    }
    let mut by_attempt: BTreeMap<u32, Vec<&TaskLogChunk>> = BTreeMap::new();
    for chunk in chunks {
        by_attempt
            .entry(chunk.attempt.generation)
            .or_default()
            .push(chunk);
    }
    by_attempt
        .into_iter()
        .rev()
        .map(|(generation, chunks)| {
            let mut lines = log_lines(&chunks);
            let mut notes = vec![tx.t("pool.output_note")];
            if lines.len() > LOG_LINES {
                lines.drain(..lines.len() - LOG_LINES);
                notes.push(tx.fill("pool.output_cut", &[("count", &LOG_LINES.to_string())]));
            } else if page.truncated {
                notes.push(tx.t("pool.output_more"));
            }
            Block::Log {
                title: tx.fill("pool.output_of", &[("generation", &generation.to_string())]),
                note: Some(notes.join(" ")),
                lines,
            }
        })
        .collect()
}

fn stream(stream: LogStream) -> Stream {
    match stream {
        LogStream::Stdout => Stream::Output,
        LogStream::Stderr => Stream::Error,
        LogStream::Agent => Stream::System,
        _ => Stream::Unknown,
    }
}

/// The lines of an attempt's chunks, in order. Consecutive chunks of the
/// same stream are joined first, since a chunk may end in the middle of a
/// line.
fn log_lines(chunks: &[&TaskLogChunk]) -> Vec<LogLine> {
    let mut lines = Vec::new();
    let mut pending: Option<(Stream, String)> = None;
    let flush = |pending: Option<(Stream, String)>, lines: &mut Vec<LogLine>| {
        if let Some((stream, text)) = pending {
            let text = text.strip_suffix('\n').unwrap_or(&text);
            lines.extend(text.split('\n').map(|line| LogLine {
                stream,
                text: line.strip_suffix('\r').unwrap_or(line).to_string(),
            }));
        }
    };
    for chunk in chunks {
        let kind = stream(chunk.chunk.stream);
        match &mut pending {
            Some((current, text)) if *current == kind => text.push_str(&chunk.chunk.text),
            _ => {
                flush(pending.take(), &mut lines);
                pending = Some((kind, chunk.chunk.text.clone()));
            }
        }
    }
    flush(pending, &mut lines);
    lines
}

// ------------------------------------------------------------------ forms

/// The errors of `state` on field `name`, in words.
fn field_error(tx: &Texts, state: &FormState, name: &str) -> Option<String> {
    let found: Vec<String> = state
        .errors
        .iter()
        .filter(|error| error.field == name)
        .map(|error| tx.problem(&error.problem))
        .collect();
    (!found.is_empty()).then(|| found.join(" "))
}

/// What is wrong with the form as a whole: the pool's refusal, and the
/// errors that are on no field of it.
fn form_error(tx: &Texts, state: &FormState, fields: &[&str]) -> Option<String> {
    let mut sentences = Vec::new();
    if let Some(refusal) = &state.refusal {
        sentences.push(tx.fill("pool.refused", &[("reason", refusal)]));
    }
    if !state.errors.is_empty() {
        sentences.push(tx.t("pool.form_errors"));
    }
    sentences.extend(
        state
            .errors
            .iter()
            .filter(|error| !fields.contains(&error.field.as_str()))
            .map(|error| tx.problem(&error.problem)),
    );
    (!sentences.is_empty()).then(|| sentences.join(" "))
}

/// A field of the task form, holding what `state` holds for it (or its
/// default) and its error.
struct FormBuilder<'a, 't> {
    tx: &'a Texts<'t>,
    state: &'a FormState,
    defaults: Values,
    group: Option<String>,
    fields: Vec<Field>,
}

impl FormBuilder<'_, '_> {
    fn group(&mut self, key: &str) {
        self.group = Some(self.tx.t(key));
    }

    fn add(&mut self, name: &str, kind: FieldKind, required: bool, hint: bool) {
        let tx = self.tx;
        let value = self
            .state
            .values
            .get(name)
            .or_else(|| self.defaults.get(name))
            .cloned()
            .unwrap_or_default();
        let hint_key = format!("pool.hint.{name}");
        self.fields.push(Field {
            name: name.to_string(),
            label: tx.t(&format!("pool.field.{name}")),
            kind,
            required,
            value,
            hint: hint.then(|| tx.t(&hint_key)),
            error: field_error(tx, self.state, name),
            group: self.group.clone(),
        });
    }

    fn choices(&self, prefix: &str, values: &[&str]) -> FieldKind {
        FieldKind::Choice {
            options: values
                .iter()
                .map(|value| Choice::new(*value, self.tx.known(prefix, value)))
                .collect(),
        }
    }
}

/// The form that submits a task, for an operator: what runs, what it
/// needs, where it may run and how. `profiles` are the names of the
/// configured `[pool.profiles]`; `state` what was sent last time, or what a
/// new form holds (a web front end puts a new idempotency key in
/// [`forms::task::KEY`]).
#[must_use]
pub fn task_form(tx: &Texts, profiles: &[String], state: &FormState) -> Screen {
    use forms::task as f;
    let title = tx.t("pool.new_task");
    if !tx.operates() {
        return tx.screen(Module::Pool, vec![tx.operators_only(title)]);
    }
    if profiles.is_empty() {
        let block = Block::Notice {
            title,
            tone: Tone::NotConfigured,
            text: tx.t("pool.no_profiles"),
            detail: Some(tx.t("state.not_configured_hint")),
            code: Some(PROFILE_HINT.to_string()),
        };
        return tx.screen(Module::Pool, vec![block]);
    }
    let mut defaults = f::defaults();
    if let [only] = profiles {
        defaults.insert(f::PROFILE.into(), only.clone());
    }
    let mut form = FormBuilder {
        tx,
        state,
        defaults,
        group: None,
        fields: Vec::new(),
    };
    let number = |min: u64, max: u64| FieldKind::Number {
        min: Some(min),
        max: Some(max),
    };
    form.group("pool.group.what");
    form.add(f::NAME, FieldKind::Text, true, false);
    form.add(f::KIND, FieldKind::Text, true, true);
    form.add(
        f::PROFILE,
        FieldKind::Choice {
            options: profiles
                .iter()
                .map(|name| Choice::new(name.as_str(), name.as_str()))
                .collect(),
        },
        true,
        true,
    );
    form.add(
        f::RUNNER,
        form.choices("pool.runner", &f::RUNNERS),
        true,
        false,
    );
    form.add(f::COMMAND, FieldKind::Text, false, true);
    form.add(f::IMAGE, FieldKind::Text, false, true);
    form.add(f::ARGS, FieldKind::Lines, false, true);
    form.add(f::WORKDIR, FieldKind::Text, false, true);
    form.add(f::ENV, FieldKind::Lines, false, true);
    form.add(f::SECRETS, FieldKind::Lines, false, true);
    form.add(f::INPUTS, FieldKind::Lines, false, true);
    form.group("pool.group.needs");
    form.add(f::CPU, FieldKind::Text, true, true);
    form.add(f::MEMORY, number(1, f::MIB_MAX), true, true);
    form.add(f::DISK, number(0, f::MIB_MAX), false, true);
    form.add(
        f::TIMEOUT,
        number(1, limits::TIMEOUT_MAX_SECONDS / 60),
        true,
        true,
    );
    form.add(
        f::GPUS,
        number(0, u64::try_from(limits::GPUS_MAX).unwrap_or(u64::MAX)),
        false,
        false,
    );
    form.group("pool.group.where");
    let any = Choice::new("", tx.t("pool.any"));
    let arches = std::iter::once(any.clone())
        .chain(
            Arch::ALL
                .iter()
                .map(|arch| Choice::new(arch.slug(), arch.slug())),
        )
        .collect();
    form.add(f::ARCH, FieldKind::Choice { options: arches }, false, false);
    let systems = std::iter::once(any)
        .chain(Os::ALL.iter().map(|os| Choice::new(os.slug(), os.slug())))
        .collect();
    form.add(f::OS, FieldKind::Choice { options: systems }, false, false);
    form.add(f::LABELS, FieldKind::Lines, false, true);
    form.add(f::PREFERRED, FieldKind::Lines, false, true);
    form.group("pool.group.how");
    form.add(
        f::ISOLATION,
        form.choices("pool.isolation", &f::ISOLATIONS),
        true,
        true,
    );
    form.add(
        f::NETWORK,
        form.choices("pool.network", &f::NETWORKS),
        true,
        false,
    );
    form.add(
        f::RETRY,
        form.choices("pool.retry", &f::RETRIES),
        true,
        true,
    );
    form.add(
        f::ATTEMPTS,
        number(1, u64::from(limits::ATTEMPTS_MAX)),
        true,
        true,
    );
    form.add(
        f::PRIORITY,
        form.choices("pool.priority", &f::PRIORITIES),
        true,
        false,
    );
    form.group = None;
    form.add(f::KEY, FieldKind::Hidden, false, false);
    let fields = form.fields;
    let block = Block::Form {
        title,
        note: Some(tx.t("pool.new_task_note")),
        command: Command::SubmitTask,
        error: form_error(tx, state, &f::FIELDS),
        fields,
        submit: tx.t("pool.submit"),
    };
    tx.screen(Module::Pool, vec![block])
}

/// The form that creates an enrolment token, for an operator.
/// `default_ttl` is how long a token is valid when the form does not say
/// (`[pool] enrolment_ttl_seconds`).
#[must_use]
pub fn enrolment_form(tx: &Texts, default_ttl: u64, state: &FormState) -> Screen {
    use forms::enrolment as f;
    let title = tx.t("pool.enrol");
    if !tx.operates() {
        return tx.screen(Module::Pool, vec![tx.operators_only(title)]);
    }
    let mut ttls: Vec<u64> = TTL_CHOICES.to_vec();
    if !ttls.contains(&default_ttl) {
        ttls.push(default_ttl);
        ttls.sort_unstable();
    }
    let mut form = FormBuilder {
        tx,
        state,
        defaults: Values::from([(f::TTL.to_string(), default_ttl.to_string())]),
        group: None,
        fields: Vec::new(),
    };
    form.add(
        f::TTL,
        FieldKind::Choice {
            options: ttls
                .iter()
                .map(|seconds| Choice::new(seconds.to_string(), tx.span(*seconds)))
                .collect(),
        },
        true,
        false,
    );
    form.add(f::NOTE, FieldKind::Text, false, true);
    let block = Block::Form {
        title,
        note: Some(tx.t("pool.enrol_note")),
        command: Command::CreateEnrolment,
        error: form_error(tx, state, &f::FIELDS),
        fields: form.fields,
        submit: tx.t("pool.create_token"),
    };
    tx.screen(Module::Pool, vec![block])
}

/// The token just created: the line that installs the agent as a service
/// on each system (ADR 43), when the installers are on, and the command
/// that joins a machine by hand. `server` is the address machines reach
/// this server at, when the front end knows it; otherwise the lines say
/// where to put it. `install` is the installers' scripts, or why there are
/// none; `None` when they are off.
#[must_use]
pub fn enrolment(
    tx: &Texts,
    created: &EnrolmentCreated,
    server: Option<&str>,
    install: Option<Result<&Scripts, String>>,
) -> Screen {
    let url = server.unwrap_or(SERVER_PLACEHOLDER);
    let command = format!(
        "PAAPEOS_ENROLMENT_TOKEN={} paapeos-agent join --url {url}",
        created.token
    );
    let mut detail = tx.fill(
        "pool.enrolled_detail",
        &[("when", &format::timestamp(&created.expires_at))],
    );
    detail.push(' ');
    detail.push_str(&tx.t(if server.is_some() {
        "pool.enrolled_url"
    } else {
        "pool.enrolled_no_url"
    }));
    let mut blocks = vec![Block::Notice {
        title: tx.t("pool.enrolled"),
        tone: Tone::Good,
        text: tx.t("pool.enrolled_text"),
        detail: Some(detail),
        code: Some(command),
    }];
    if url.starts_with("http://") {
        blocks.push(Block::Notice {
            title: tx.t("pool.install_http_title"),
            tone: Tone::Failed,
            text: tx.t("pool.install_http"),
            detail: None,
            code: None,
        });
    }
    // Without an address machines reach, a code would lead nowhere.
    if let Some(server) = server {
        blocks.push(Block::Secret {
            title: tx.t("pool.enrol_phone"),
            note: tx.t("pool.enrol_phone_note"),
            text: created.phone_link(server),
            qr: true,
        });
    }
    match install {
        None => {}
        Some(Ok(scripts)) => {
            blocks.push(Block::Notice {
                title: tx.t("pool.install_history_title"),
                tone: Tone::Empty,
                text: tx.t("pool.install_history"),
                detail: None,
                code: None,
            });
            let token = Action::Install {
                token: &created.token,
            };
            for system in System::ALL {
                let (title, text) = match system {
                    System::Linux => ("pool.install_linux", "pool.install_text"),
                    System::MacOs => ("pool.install_macos", "pool.install_text"),
                    System::Windows => ("pool.install_windows", "pool.install_text_windows"),
                    // Not in `ALL`: a phone has the page of its own.
                    System::Android => continue,
                };
                blocks.push(Block::Notice {
                    title: tx.t(title),
                    tone: Tone::Good,
                    text: tx.t(text),
                    detail: Some(tx.fill(
                        "pool.install_detail",
                        &[("version", scripts.release.version.as_str())],
                    )),
                    code: Some(line(system, url, scripts, token)),
                });
            }
        }
        Some(Err(why)) => blocks.push(Block::Notice {
            title: tx.t("pool.install_failed"),
            tone: Tone::Failed,
            text: tx.t("pool.install_failed_text"),
            detail: Some(why),
            code: None,
        }),
    }
    tx.screen(Module::Pool, blocks)
}

#[cfg(test)]
mod tests;
