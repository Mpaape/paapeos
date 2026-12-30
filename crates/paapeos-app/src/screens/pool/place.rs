//! The Tasks place (ADR 88): whether the pool is free, and whether anything
//! is stuck. The figure is what the scheduler has promised of each machine;
//! what a machine uses now is told with the machines of the network.

use super::super::states::{rows, Answer};
use super::{latest, machine_name, machine_status, PoolOverview, Texts};
use paapeos_core::api::pool::{MachineView, TaskDetail, TaskSummary};
use paapeos_core::model::{Health, Module};
use paapeos_core::pool::{Connectivity, MachineId, TaskId, TaskState};
use paapeos_core::presentation::figure::{Figure, Provider, Running};
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::TextKey;
use paapeos_core::presentation::ui::{
    Block, Card, CardCommand, Cell, Command, Mark, Screen, Status, Target, Tone,
};
use paapeos_core::section::Failure;
use std::collections::BTreeMap;

/// The most of the failed ones a list shows, and of those that ended well.
const FAILED: usize = 5;
const ENDED: usize = 10;

/// What the place is drawn from: the parts that were read.
struct Seen<'a> {
    machines: &'a [MachineView],
    active: &'a [TaskSummary],
    recent: &'a [TaskDetail],
    names: BTreeMap<MachineId, String>,
    now: u64,
}

fn works(state: TaskState) -> bool {
    matches!(
        state,
        TaskState::Reserved | TaskState::Dispatched | TaskState::Running | TaskState::Cancelling
    )
}

/// One nobody knows the outcome of, until its machine or a person says.
fn lost(state: TaskState) -> bool {
    matches!(state, TaskState::Uncertain | TaskState::AttemptUncertain)
}

fn failed(state: TaskState) -> bool {
    matches!(
        state,
        TaskState::Failed | TaskState::AttemptsExhausted | TaskState::CancelUncertain
    )
}

/// Whether the scheduler may give `view` new work.
fn takes(view: &MachineView) -> bool {
    view.connectivity == Connectivity::Online && !view.machine.drain
}

/// Processors, of thousandths of one.
#[allow(clippy::cast_precision_loss)] // a few thousand processors at most
fn processors(millis: u64) -> f64 {
    millis as f64 / 1000.0
}

impl Seen<'_> {
    fn detail(&self, task: TaskId) -> Option<&TaskDetail> {
        self.recent.iter().find(|detail| detail.task.id == task)
    }

    fn count(&self, is: fn(TaskState) -> bool) -> usize {
        self.active.iter().filter(|task| is(task.state)).count()
    }

    fn waiting(&self) -> usize {
        self.count(|state| state == TaskState::Queued)
    }

    fn failed(&self) -> usize {
        let ended = self.recent.iter();
        ended.filter(|detail| failed(detail.task.state)).count()
    }

    /// What is free on the machines that take work, and all they offer, in
    /// thousandths of a processor.
    fn free(&self) -> (u64, u64) {
        let working = || self.machines.iter().filter(|view| takes(view));
        (
            working().map(|view| view.available.cpu_millis).sum(),
            working()
                .map(|view| view.machine.allocatable.cpu_millis)
                .sum(),
        )
    }

    fn drawn(&self) -> Figure {
        let providers: Vec<Provider> = self
            .machines
            .iter()
            .map(|view| Provider {
                name: view.machine.name.clone(),
                amount: processors(view.machine.allocatable.cpu_millis),
                free: Some(processors(view.available.cpu_millis)),
                accepting: takes(view),
            })
            .collect();
        let running = self.active.iter().filter(|task| works(task.state));
        let ended = |state: TaskState| state == TaskState::Succeeded;
        let count = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
        Figure::Queue {
            capacity: providers.iter().map(|one| one.amount).sum(),
            running: running
                .map(|task| Running {
                    name: task.name.clone(),
                    // What it holds is known of the newest ones; of all of
                    // them together the machines say it.
                    amount: self.detail(task.id).map_or(0.0, |detail| {
                        processors(detail.task.requirements.cpu_millis)
                    }),
                })
                .collect(),
            waiting: count(self.waiting()),
            done: count(
                self.recent
                    .iter()
                    .filter(|detail| ended(detail.task.state))
                    .count(),
            ),
            failed: count(self.failed()),
            providers,
        }
    }

    /// The figure in words: what is free on each machine that takes work.
    fn in_words(&self, tx: &Texts) -> String {
        let one = |view: &MachineView| {
            let name = &view.machine.name;
            if !takes(view) {
                return format!("{name}: {}", tx.t("figure.closed"));
            }
            let number = |millis| format::processors(tx.lang, millis);
            let free = tx
                .t("figure.free_of")
                .replace("{free}", &number(view.available.cpu_millis))
                .replace("{total}", &number(view.machine.allocatable.cpu_millis));
            format!("{name}: {free}")
        };
        let all: Vec<String> = self.machines.iter().map(one).collect();
        all.join(" · ")
    }

    fn answer(&self, tx: &Texts) -> Answer {
        let (free, total) = self.free();
        let mut detail = vec![tx.fill(
            "pool.detail_now",
            &[
                ("running", &self.count(works).to_string()),
                ("waiting", &self.waiting().to_string()),
            ],
        )];
        let count = self.failed();
        if count > 0 {
            let recent = self.recent.len().to_string();
            let text = tx.count("pool.detail_failed", count as u64);
            detail.push(text.replace("{recent}", &recent));
        }
        let stuck = self.active.iter().find(|task| lost(task.state));
        let (sentence, health) = match stuck {
            Some(task) => {
                let key = match task.state {
                    TaskState::AttemptUncertain => "pool.stuck_needs",
                    _ => "pool.stuck_lost",
                };
                (tx.fill(key, &[("name", &task.name)]), Health::Degraded)
            }
            None if total == 0 => (tx.t("pool.nobody_takes"), Health::Degraded),
            None => (tx.t("pool.processors_free"), Health::Up),
        };
        Answer {
            number: Some((
                format::processors(tx.lang, free),
                tx.fill(
                    "pool.unit_of",
                    &[("total", &format::processors(tx.lang, total))],
                ),
            )),
            sentence,
            detail: detail.join(" "),
            health,
        }
    }

    fn needs(&self, tx: &Texts, task: TaskId) -> Option<String> {
        let need = &self.detail(task)?.task.requirements;
        let count = format::processors(tx.lang, need.cpu_millis);
        Some(tx.fill("pool.processors_amount", &[("count", &count)]))
    }

    /// A task that is not over: where it runs and since when, or what it
    /// waits for.
    fn active_row(&self, tx: &Texts, task: &TaskSummary) -> Card {
        let detail = self.detail(task.id);
        let mut says = Vec::new();
        if let Some(machine) = task.machine {
            let name = machine_name(&self.names, machine);
            says.push(tx.fill("pool.on_machine", &[("machine", &name)]));
        } else {
            says.push(tx.t(task.state.text_key()));
        }
        let started = detail
            .and_then(|detail| latest(&detail.attempts))
            .and_then(|attempt| attempt.started_unix)
            .filter(|_| task.machine.is_some());
        says.extend(started.map(|started| tx.ago(self.now, started)));
        if task.state == TaskState::Queued {
            // The nearest machine: the one with the least against it.
            let why = detail
                .into_iter()
                .flat_map(|detail| &detail.why)
                .filter(|verdict| !verdict.reasons.is_empty())
                .min_by_key(|verdict| verdict.reasons.len());
            says.extend(why.map(|verdict| {
                // The first of them; the page of the task has them all.
                format!("{} {}", verdict.name, tx.reason(&verdict.reasons[0]))
            }));
        }
        let status = lost(task.state).then(|| Status {
            health: Health::Degraded,
            label: tx.t(task.state.text_key()),
        });
        Card {
            title: task.name.clone(),
            subtitle: Some(says.join(" · ")),
            value: self.needs(tx, task.id),
            mark: match task.state {
                _ if status.is_some() => None,
                TaskState::Queued => Some(Mark::Waiting),
                _ => Some(Mark::Active),
            },
            status,
            target: Some(Target::Task { task: task.id }),
            ..Card::default()
        }
    }

    /// A task that is over: when, and at which attempt it failed.
    fn ended_row(&self, tx: &Texts, detail: &TaskDetail) -> Card {
        let task = &detail.task;
        let ended = task.finished_unix.unwrap_or(task.updated_unix);
        let mut says = vec![tx.t(task.state.text_key()), tx.ago(self.now, ended)];
        let bad = failed(task.state);
        if bad && task.runs > 1 {
            let attempt = task.runs.to_string();
            says.push(tx.fill("pool.at_attempt", &[("n", &attempt)]));
        }
        let place = latest(&detail.attempts).map(|one| machine_name(&self.names, one.machine));
        Card {
            title: task.name.clone(),
            subtitle: Some(says.join(" · ")),
            value: place.filter(|_| !bad),
            status: bad.then(|| Status {
                health: Health::Down,
                label: tx.t(task.state.text_key()),
            }),
            target: Some(Target::Task { task: task.id }),
            ..Card::default()
        }
    }

    fn machine_row(&self, tx: &Texts, view: &MachineView) -> Card {
        let machine = &view.machine;
        let mut says = vec![machine.arch.slug().to_string(), machine.os.slug().into()];
        if !machine.gpus.is_empty() {
            says.push(tx.count("pool.gpus", machine.gpus.len() as u64));
        }
        // What it says of its power and its agent is a step behind.
        let state = match machine_status(tx, view) {
            Cell::Status { label, .. } => label,
            _ => String::new(),
        };
        let health = match view.connectivity {
            Connectivity::Online if machine.drain => Health::Unknown,
            Connectivity::Online => Health::Up,
            Connectivity::Offline => Health::Down,
            _ => Health::Degraded,
        };
        let short = match health {
            Health::Up => None,
            Health::Unknown => Some(tx.t("pool.draining_note")),
            _ => Some(tx.t(view.connectivity.text_key())),
        };
        let free = [
            tx.fill(
                "pool.processors_amount",
                &[(
                    "count",
                    &format::processors(tx.lang, view.available.cpu_millis),
                )],
            ),
            format::bytes(tx.lang, view.available.memory_bytes),
        ];
        let labels = machine.labels.iter();
        let labels: Vec<String> = labels
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        let held = format!("{}/{}", view.attempts, machine.allocatable.max_tasks);
        let mut lines = vec![
            format!("{state} · {}", tx.ago(self.now, machine.last_seen_unix)),
            tx.labelled("pool.col.tasks", &held),
        ];
        if !labels.is_empty() {
            lines.push(tx.labelled("pool.col.labels", &labels.join(", ")));
        }
        let (key, drain) = if machine.drain {
            ("pool.resume", false)
        } else {
            ("pool.drain", true)
        };
        Card {
            title: machine.name.clone(),
            subtitle: Some(
                says.into_iter()
                    .chain(short.clone())
                    .collect::<Vec<_>>()
                    .join(" · "),
            ),
            value: takes(view).then(|| free.join(" · ")),
            status: short.map(|label| Status { health, label }),
            lines,
            command: tx.operates().then(|| CardCommand {
                label: tx.t(key),
                command: Command::DrainMachine {
                    machine: machine.id,
                    drain,
                },
            }),
            ..Card::default()
        }
    }

    fn lists(&self, tx: &Texts) -> Vec<Block> {
        let mut open: Vec<&TaskSummary> = self.active.iter().collect();
        open.sort_by_key(|task| (!lost(task.state), task.state == TaskState::Queued));
        let over = |bad: bool| {
            let is = move |detail: &&TaskDetail| {
                let state = detail.task.state;
                state.is_final() && failed(state) == bad
            };
            self.recent.iter().filter(is)
        };
        let mut tasks: Vec<Card> = open.iter().map(|task| self.active_row(tx, task)).collect();
        tasks.extend(over(true).take(FAILED).map(|one| self.ended_row(tx, one)));
        let ended: Vec<Card> = over(false)
            .take(ENDED)
            .map(|one| self.ended_row(tx, one))
            .collect();
        let machines: Vec<Card> = self
            .machines
            .iter()
            .map(|view| self.machine_row(tx, view))
            .collect();
        [
            ("pool.count_tasks", tasks),
            ("pool.count_machines", machines),
            ("pool.count_ended", ended),
        ]
        .into_iter()
        .filter_map(|(key, cards)| rows(tx.count(key, cards.len() as u64), cards))
        .collect()
    }
}

/// The pool's page: what the scheduler can still give out, what runs and
/// what waits, then every task that needs a look and every machine; for an
/// operator, the ways to submit a task and to enrol a machine.
#[must_use]
pub fn overview(tx: &Texts, data: &PoolOverview) -> Screen {
    let nothing = || Figure::Queue {
        capacity: 0.0,
        running: Vec::new(),
        waiting: 0,
        done: 0,
        failed: 0,
        providers: Vec::new(),
    };
    if !data.machines.is_configured() {
        let mut blocks = tx.closed(nothing(), tx.t("pool.is_off"), tx.t("pool.is_off_note"));
        blocks.push(tx.pool_off());
        return tx.screen(Module::Pool, blocks);
    }
    let seen = Seen {
        machines: data
            .machines
            .ready()
            .map_or(&[][..], |list| &list.machines[..]),
        active: data.active.ready().map_or(&[][..], |list| &list.tasks[..]),
        recent: data.recent.ready().map_or(&[][..], Vec::as_slice),
        names: data
            .machines
            .ready()
            .into_iter()
            .flat_map(|list| &list.machines)
            .map(|view| (view.machine.id, view.machine.name.clone()))
            .collect(),
        now: data.now,
    };
    let enrol = || tx.goes(tx.t("pool.enrol"), Target::EnrolmentForm);
    let mut blocks = if let Some(error) = data.machines.failure() {
        let module = Module::Pool;
        tx.off(
            nothing(),
            &tx.t("pool.itself"),
            error,
            Target::Module { module },
        )
    } else if seen.machines.is_empty() {
        let mut blocks = tx.hollow(
            nothing(),
            tx.t("pool.no_machines"),
            tx.t("pool.no_machines_hint"),
        );
        if tx.operates() {
            blocks.extend(enrol());
        }
        blocks
    } else {
        let answer = seen.answer(tx);
        let mut blocks = vec![seen.drawn().block(&seen.in_words(tx)), answer.block()];
        if tx.operates() {
            blocks.extend(tx.goes(tx.t("pool.new_task"), Target::TaskForm));
            blocks.extend(enrol());
        }
        blocks
    };
    blocks.extend(seen.lists(tx));
    if data.recent.ready().is_some_and(Vec::is_empty) && seen.active.is_empty() {
        blocks.push(tx.note(tx.t("pool.recent"), Tone::Empty, "pool.no_tasks"));
    }
    // What did not answer beside the machines, once.
    let mut said: Vec<&Failure> = data.machines.failure().into_iter().collect();
    for error in [data.active.failure(), data.recent.failure()] {
        if let Some(error) = error.filter(|error| !said.contains(error)) {
            said.push(error);
            blocks.push(tx.failed(tx.t("pool.recent"), error));
        }
    }
    tx.screen(Module::Pool, blocks)
}
