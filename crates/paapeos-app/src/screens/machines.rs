//! The machines against their limits, and what fills one of them (ADR 88):
//! the figure of the Infra screen with its answer and its rows, and the
//! screen of one machine.

use super::history::full_in;
use super::Texts;
use paapeos_core::model::{
    machine_state, time, ClusterNode, Health, Machine, MachineFacts, MachineState, Module,
    Workload, WorkloadKind, WorkloadMemory, WorkloadVerb,
};
use paapeos_core::pool::Connectivity;
use paapeos_core::ports::Measure;
use paapeos_core::presentation::figure::{
    Figure, Gauged, History, Measure as Choice, Part, Reading, PARTS_MAX,
};
use paapeos_core::presentation::format;
use paapeos_core::presentation::i18n::{I18n, Lang, TextKey};
use paapeos_core::presentation::ui::{
    self, Action, Block, Card, CardCommand, CardStyle, Cell, Column, Command, Fact, Meter, Screen,
    Status, Target, Tone,
};
use paapeos_core::service::Capability;
use paapeos_core::Section;
use std::cmp::Reverse;
use std::collections::HashMap;

/// A measure of a machine, and the percent from which it asks for attention.
struct Kind {
    id: &'static str,
    text: &'static str,
    limit: f64,
    kept: Measure,
}

/// From where the room of a disk asks for attention, here and in the storage.
pub(super) const DISK_LIMIT: f64 = ui::DISK_LIMIT;

const KINDS: [Kind; 3] = [
    Kind {
        id: "processor",
        text: "figure.processor",
        limit: ui::PROCESSOR_LIMIT,
        kept: Measure::Processor,
    },
    Kind {
        id: "memory",
        text: "figure.memory",
        limit: ui::MEMORY_LIMIT,
        kept: Measure::Memory,
    },
    Kind {
        id: "disk",
        text: "figure.disk",
        limit: DISK_LIMIT,
        kept: Measure::Disk,
    },
];
const PROCESSOR: usize = 0;
const MEMORY: usize = 1;
const DISK: usize = 2;

/// The seconds of one slot of a day that is kept.
const QUARTER: u64 = 900;
/// The least readings of a day that say how it went, and where a measure
/// usually is: two hours of them.
const ENOUGH: usize = 8;
/// The share of the memory's limit past which one service is what fills it.
const LARGE: f64 = 0.3;

/// The last day of a machine: the quarters of an hour of each measure, oldest
/// first, empty where nothing is kept.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Day([Vec<Option<f32>>; 3]);

/// What is kept of the machines, by name, and when it was read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Kept {
    /// The last day of each machine.
    pub days: HashMap<String, Day>,
    /// The reading's time, seconds since 1970, UTC.
    pub now: u64,
}

/// A machine of the pool as the machine screens see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentState {
    /// Its name.
    pub name: String,
    /// Whether the server hears from its agent.
    pub connectivity: Connectivity,
}

/// A machine once, with what every source says of it.
#[derive(Debug, Clone)]
pub(crate) struct Known {
    /// The name it is known by.
    pub name: String,
    /// The metrics monitor's machine, when one lists it.
    pub monitor: Option<Machine>,
    /// The cluster's node, when one lists it.
    pub node: Option<ClusterNode>,
    /// The pool's agent, when it joined one.
    pub agent: Option<Connectivity>,
    /// Seconds since its last measurement, when one is kept.
    pub reading_age: Option<u64>,
    /// When the page was read, seconds since 1970, UTC.
    pub now: u64,
}

impl Known {
    /// What every source knows of it.
    pub(crate) fn facts(&self) -> MachineFacts {
        MachineFacts {
            monitor: self.monitor.as_ref().map(Machine::reading_health),
            node: self.node.as_ref().map(|node| node.ready),
            agent: self.agent,
            reading_age: self.reading_age,
        }
    }

    /// Its one state.
    pub(crate) fn state(&self) -> MachineState {
        machine_state(self.facts())
    }

    /// Its measures, when it is up and measured now.
    pub(crate) fn values(&self) -> [Option<f64>; 3] {
        if self.state().unmeasured {
            return [None; 3];
        }
        self.monitor.as_ref().map_or([None; 3], values)
    }
}

/// Every machine once, in the order the sources list them: the monitor's,
/// then the cluster's nodes and the pool's agents that were not among them.
pub(crate) fn gather(
    monitors: &[Machine],
    nodes: &[ClusterNode],
    agents: &[AgentState],
    kept: &Kept,
) -> Vec<Known> {
    let mut out: Vec<Known> = Vec::new();
    let at = kept.now;
    for machine in monitors {
        if out
            .iter()
            .any(|known| known.name.eq_ignore_ascii_case(&machine.name))
        {
            continue;
        }
        let node = nodes
            .iter()
            .find(|node| node.name.eq_ignore_ascii_case(&machine.name))
            .cloned();
        let agent = agents
            .iter()
            .find(|agent| agent.name.eq_ignore_ascii_case(&machine.name))
            .map(|agent| agent.connectivity);
        let reading_age = kept
            .days
            .get(&machine.name)
            .and_then(|day| day.silent_for(at));
        out.push(Known {
            name: machine.name.clone(),
            monitor: Some(machine.clone()),
            node,
            agent,
            reading_age,
            now: at,
        });
    }
    for node in nodes {
        if let Some(known) = out
            .iter_mut()
            .find(|known| known.name.eq_ignore_ascii_case(&node.name))
        {
            known.node = Some(node.clone());
            continue;
        }
        let agent = agents
            .iter()
            .find(|agent| agent.name.eq_ignore_ascii_case(&node.name))
            .map(|agent| agent.connectivity);
        let reading_age = kept.days.get(&node.name).and_then(|day| day.silent_for(at));
        out.push(Known {
            name: node.name.clone(),
            monitor: None,
            node: Some(node.clone()),
            agent,
            reading_age,
            now: at,
        });
    }
    for agent in agents {
        if let Some(known) = out
            .iter_mut()
            .find(|known| known.name.eq_ignore_ascii_case(&agent.name))
        {
            known.agent = Some(agent.connectivity);
            continue;
        }
        let reading_age = kept
            .days
            .get(&agent.name)
            .and_then(|day| day.silent_for(at));
        out.push(Known {
            name: agent.name.clone(),
            monitor: None,
            node: None,
            agent: Some(agent.connectivity),
            reading_age,
            now: at,
        });
    }
    out
}

/// The moment `age` seconds before `now`, as `HH:MM` in UTC.
fn since_clock(now: u64, age: u64) -> String {
    format::clock(&time::rfc3339(now.saturating_sub(age)))
}

/// How a machine's state is worded, in the reader's language.
pub(crate) fn state_words(tx: &Texts, known: &Known) -> (Health, String) {
    let state = known.state();
    let label = match state.health {
        Health::Up if state.unmeasured => match state.since {
            Some(age) => tx.with(
                "figure.up_unmeasured_since",
                &[("time", &since_clock(known.now, age))],
            ),
            None => tx.t("figure.up_unmeasured"),
        },
        Health::Unknown => match state.since {
            Some(age) => tx.with(
                "figure.unknown_since",
                &[("time", &since_clock(known.now, age))],
            ),
            None => tx.t("health.unknown"),
        },
        health => tx.t(health.text_key()),
    };
    (state.health, label)
}

impl Day {
    /// Reads it with `read`, one measure after another.
    pub(crate) async fn read<F, Fut>(read: F) -> Day
    where
        F: Fn(Measure) -> Fut,
        Fut: std::future::Future<Output = Option<Vec<Option<f32>>>>,
    {
        let (processor, memory, disk) = tokio::join!(
            read(KINDS[0].kept),
            read(KINDS[1].kept),
            read(KINDS[2].kept)
        );
        Day([processor, memory, disk].map(Option::unwrap_or_default))
    }

    fn of(&self, kind: usize) -> Vec<Option<f64>> {
        self.0[kind]
            .iter()
            .map(|slot| slot.map(f64::from))
            .collect()
    }

    /// Whether enough of the day was read to show how the measure went.
    fn enough(&self, kind: usize) -> bool {
        self.0[kind].iter().flatten().count() >= ENOUGH
    }

    /// Where the measure usually is: the middle eight tenths of the day.
    fn usual(&self, kind: usize) -> Option<[f64; 2]> {
        let mut known: Vec<f64> = self.of(kind).into_iter().flatten().collect();
        if known.len() < ENOUGH {
            return None;
        }
        known.sort_by(f64::total_cmp);
        let last = known.len() - 1;
        Some([known[last / 10], known[last - last / 10]])
    }

    /// For how many seconds up to `now` the measure is past `limit`; `None`
    /// when the reading before that is not known, so neither is its start.
    fn over_for(&self, kind: usize, limit: f64, now: u64) -> Option<u64> {
        let slots = self.of(kind);
        let over = slots
            .iter()
            .rev()
            .take_while(|slot| slot.is_some_and(|value| value > limit))
            .count();
        let start = slots.len().checked_sub(over + 1)?;
        (over > 0 && slots[start].is_some()).then(|| (over as u64 - 1) * QUARTER + now % QUARTER)
    }

    /// For how many seconds up to `now` nothing was read; `None` when that
    /// began before the day did, or in the quarter of an hour that runs.
    fn silent_for(&self, now: u64) -> Option<u64> {
        let since = |slots: &Vec<Option<f32>>| {
            slots
                .iter()
                .rev()
                .position(Option::is_some)
                .filter(|at| *at > 0)
        };
        let slots = self.0.iter().filter_map(since).min()?;
        Some((slots as u64 - 1) * QUARTER + now % QUARTER)
    }
}

/// The measures of `machine`, in the order of [`KINDS`]; none for one that
/// did not answer.
fn values(machine: &Machine) -> [Option<f64>; 3] {
    if !machine.up {
        return [None; 3];
    }
    [
        machine.cpu_percent,
        machine.memory_percent,
        disk_used(machine).map(|(used, size)| share(used, size) * 100.0),
    ]
    .map(|value| value.filter(|value| value.is_finite()))
}

/// What is used of the disk of `machine`, and its size.
fn disk_used(machine: &Machine) -> Option<(u64, u64)> {
    let size = machine.root_size_bytes.filter(|size| *size > 0)?;
    Some((size.saturating_sub(machine.root_avail_bytes?), size))
}

/// `part` of `whole`, from 0 to 1.
fn share(part: u64, whole: u64) -> f64 {
    // The precision lost above 2^53 bytes does not show in a share.
    #[allow(clippy::cast_precision_loss)]
    let share = part as f64 / whole.max(1) as f64;
    share.min(1.0)
}

/// The measure of `values` nearest to its limit, or furthest past it.
fn worst(values: &[Option<f64>; 3]) -> Option<(usize, f64)> {
    let near = |(kind, value): &(usize, f64)| value / KINDS[*kind].limit;
    let known = values.iter().enumerate();
    known
        .filter_map(|(kind, value)| Some((kind, (*value)?)))
        .max_by(|a, b| near(a).total_cmp(&near(b)))
}

/// The state of a machine with its measures: over a limit is degraded.
fn figure_health(known: &Known) -> Health {
    let state = known.state();
    if state.health != Health::Up {
        return state.health;
    }
    match worst(&known.values()) {
        Some((kind, value)) if value > KINDS[kind].limit => Health::Degraded,
        _ => Health::Up,
    }
}

/// The figure's mark of a machine: none when it is within its limits.
fn state(known: &Known) -> Option<Health> {
    let health = figure_health(known);
    (health != Health::Up).then_some(health)
}

/// `94 %`: a value, then its unit, which a front end may write smaller.
fn large(value: f64) -> String {
    format::percent(value).replace('%', " %")
}

/// `seconds` in the largest unit that says enough.
pub(crate) fn lasting(i18n: &I18n, lang: Lang, seconds: u64) -> String {
    let minutes = seconds / 60;
    let say = |key: &str, count: u64| i18n.t(lang, key).replace("{count}", &count.to_string());
    match minutes {
        0..=89 => say("figure.minutes", minutes.max(1)),
        90..=2879 => say("figure.hours", (minutes + 30) / 60),
        _ => i18n.count(lang, "figure.days", (minutes + 720) / 1440),
    }
}

impl Texts<'_> {
    /// `seconds` in the largest unit that says enough.
    pub(crate) fn lasting(&self, seconds: u64) -> String {
        lasting(self.i18n, self.lang, seconds)
    }

    /// `Memory 94%, limit 85%`.
    fn measured(&self, kind: &Kind, value: f64) -> String {
        self.with(
            "figure.reading_limit",
            &[
                ("measure", &self.t(kind.text)),
                ("value", &format::percent(value)),
                ("limit", &format::percent(kind.limit)),
            ],
        )
    }

    /// The label of a state that is said, for a mark.
    fn marked(&self, health: Health) -> String {
        self.t(match health {
            Health::Down => "figure.stopped",
            Health::Unknown => "figure.no_reading",
            _ => "figure.attention",
        })
    }
}

/// The figure of `machines`, its answer and the rows that hold the same.
#[cfg(test)]
pub(super) fn overview(tx: &Texts, machines: &[Machine], kept: &Kept) -> Vec<Block> {
    let known = gather(machines, &[], &[], kept);
    overview_known(tx, &known, kept)
}

/// The figure of the machines that are known from every source, each once.
pub(super) fn overview_known(tx: &Texts, known: &[Known], kept: &Kept) -> Vec<Block> {
    let things = known.iter().map(|known| Gauged {
        name: known.name.clone(),
        state: state(known),
        target: Some(leads_known(known)),
        values: KINDS
            .iter()
            .zip(known.values())
            .map(|(kind, value)| {
                value.map(|percent| Reading {
                    percent,
                    limit: Some(kind.limit),
                })
            })
            .collect(),
    });
    let figure = Figure::Gauges {
        measures: KINDS.iter().map(|kind| tx.t(kind.text)).collect(),
        things: things.collect(),
    };
    let mut blocks = vec![figure.block(&summary(tx, known)), answer(tx, known, kept)];
    if !known.is_empty() {
        blocks.push(rows(tx, known, kept));
    }
    blocks
}

/// The place of the machines while none is read: nothing measures them, or
/// what does does not answer.
pub(super) fn unread(tx: &Texts, data: &Section<Vec<Machine>>) -> Vec<Block> {
    let nothing = Figure::Gauges {
        measures: KINDS.iter().map(|kind| tx.t(kind.text)).collect(),
        things: Vec::new(),
    };
    if let Some(error) = data.failure() {
        let module = Module::Infra;
        return tx.off(
            nothing,
            &tx.t("storage.source"),
            error,
            Target::Module { module },
        );
    }
    let (sentence, detail) = (tx.t("figure.unmeasured"), tx.t("figure.unmeasured_note"));
    let mut blocks = tx.hollow(nothing, sentence, detail);
    blocks.extend(tx.add_service());
    let hint = tx.hint_for(Capability::Machines);
    blocks.push(tx.not_configured(tx.t("infra.machines"), hint));
    blocks
}

#[cfg(test)]
fn leads(machine: &Machine) -> Target {
    Target::Machine {
        machine: machine.name.clone(),
        measure: None,
    }
}

fn leads_known(known: &Known) -> Target {
    Target::Machine {
        machine: known.name.clone(),
        measure: None,
    }
}

fn summary(tx: &Texts, known: &[Known]) -> String {
    let out: Vec<&str> = known
        .iter()
        .filter(|known| state(known).is_some())
        .map(|known| known.name.as_str())
        .collect();
    if known.is_empty() {
        return tx.t("figure.none");
    }
    if out.is_empty() {
        return tx.count("figure.within_all", known.len() as u64);
    }
    tx.with(
        "figure.outside",
        &[
            ("n", &out.len().to_string()),
            ("total", &known.len().to_string()),
            ("names", &out.join(", ")),
        ],
    )
}

/// What is worst of all: one that stopped, then one past a limit, then one
/// without a reading.
fn answer(tx: &Texts, known: &[Known], kept: &Kept) -> Block {
    let count = known.len() as u64;
    let of = |health| {
        known
            .iter()
            .filter(move |known| figure_health(known) == health)
    };
    let hero = |health, facts: Vec<(String, String)>, headline, note| Block::Hero {
        eyebrow: note,
        headline,
        health,
        facts: facts
            .into_iter()
            .map(|(value, label)| Fact { value, label })
            .collect(),
    };
    let silent = |health| {
        let many = of(health).count() as u64;
        let first = of(health).next()?;
        let day = kept.days.get(&first.name);
        let since = day
            .and_then(|day| day.silent_for(kept.now))
            .or(first.state().since);
        let note = match (since, count - many) {
            (Some(since), _) => tx.with("figure.no_reading_for", &[("time", &tx.lasting(since))]),
            (None, 0) => tx.t("figure.no_reading_now"),
            (None, others) => tx.count("figure.others_answer", others),
        };
        Some((first, many, note))
    };
    if let Some((first, many, note)) = silent(Health::Down) {
        let headline = tx.with(
            if many > 1 {
                "figure.silent_more"
            } else {
                "figure.silent"
            },
            &[("name", &first.name), ("n", &(many - 1).to_string())],
        );
        let facts = vec![(many.to_string(), tx.count("figure.down", many))];
        return hero(Health::Down, facts, headline, note);
    }
    let over = of(Health::Degraded).filter_map(|known| {
        let (kind, value) = worst(&known.values())?;
        Some((known, kind, value))
    });
    let far = |(_, kind, value): &(&Known, usize, f64)| value / KINDS[*kind].limit;
    if let Some((known, at, value)) = over.max_by(|a, b| far(a).total_cmp(&far(b))) {
        let kind = &KINDS[at];
        let headline = tx.with(
            "figure.over",
            &[
                ("name", &known.name),
                ("measure", &tx.t(kind.text).to_lowercase()),
            ],
        );
        let note = [
            Some(tx.with(
                "figure.limit_is",
                &[("limit", &format::percent(kind.limit))],
            )),
            over_for(tx, kept.days.get(&known.name), at, kept.now),
        ];
        let facts = vec![(large(value), String::new())];
        let note = note.into_iter().flatten().collect::<Vec<_>>().join(" ");
        return hero(Health::Degraded, facts, headline, note);
    }
    if let Some((first, many, note)) = silent(Health::Unknown) {
        let facts = vec![(many.to_string(), tx.t("figure.part_unread"))];
        let headline = tx.with("figure.unread", &[("name", &first.name)]);
        return hero(Health::Unknown, facts, headline, note);
    }
    if count == 0 {
        let (headline, note) = (tx.t("figure.none"), tx.t("figure.none_note"));
        return hero(Health::Unknown, Vec::new(), headline, note);
    }
    let silent = known.iter().filter(|known| known.state().unmeasured);
    let silent = silent.count() as u64;
    if silent > 0 {
        // Only those that were measured are within a limit.
        let measured = count - silent;
        let headline = if measured > 0 {
            "figure.within"
        } else {
            "figure.up_unmeasured"
        };
        return hero(
            Health::Up,
            vec![(measured.to_string(), tx.count("figure.machines", measured))],
            tx.t(headline),
            tx.count("figure.up_silent", silent),
        );
    }
    hero(
        Health::Up,
        vec![(count.to_string(), tx.count("figure.machines", count))],
        tx.t("figure.within"),
        tx.count("figure.answer", count),
    )
}

/// Since when the measure is past its limit, as a sentence.
fn over_for(tx: &Texts, day: Option<&Day>, kind: usize, now: u64) -> Option<String> {
    let seconds = day?.over_for(kind, KINDS[kind].limit, now)?;
    Some(tx.with("figure.over_for", &[("time", &tx.lasting(seconds))]))
}

/// A row a machine: its bars against their limits, over where they usually
/// are, and its memory over the last day.
fn rows(tx: &Texts, known: &[Known], kept: &Kept) -> Block {
    let nothing = Day::default();
    let day = |known: &Known| kept.days.get(&known.name).unwrap_or(&nothing);
    let past = known.iter().any(|known| day(known).enough(MEMORY));
    let mut columns = vec![
        Column::text(tx.t("infra.name")),
        Column::text(tx.t("infra.state")),
    ];
    columns.extend(KINDS.iter().map(|kind| Column::text(tx.t(kind.text))));
    let memory = tx.with("figure.day_of", &[("measure", &tx.t(KINDS[MEMORY].text))]);
    if past {
        columns.push(Column::text(memory.as_str()));
    }
    columns.push(Column::number(tx.t("figure.free")));
    columns.push(Column::number(tx.t("figure.peak")));
    let row =
        |known: &Known| {
            let (day, values) = (day(known), known.values());
            let (core_health, label) = state_words(tx, known);
            let health = figure_health(known);
            let label = if health == Health::Degraded && core_health == Health::Up {
                tx.t("figure.attention")
            } else {
                label
            };
            let mut row = vec![
                Cell::Open {
                    text: known.name.clone(),
                    target: leads_known(known),
                },
                Cell::Status { health, label },
            ];
            row.extend(KINDS.iter().zip(values).enumerate().map(
                |(at, (kind, value))| match value {
                    None => Cell::Empty,
                    Some(percent) => Cell::Meter {
                        percent: percent.clamp(0.0, 100.0),
                        label: tx.measured(kind, percent),
                        limit: Some(kind.limit),
                        usual: day.usual(at),
                    },
                },
            ));
            if past {
                row.push(if !day.enough(MEMORY) {
                    Cell::Empty
                } else {
                    Cell::Trend {
                        points: day
                            .of(MEMORY)
                            .into_iter()
                            .map(|slot| slot.map(|percent| (percent / 100.0).clamp(0.0, 1.0)))
                            .collect(),
                        label: memory.clone(),
                    }
                });
            }
            let fresh = known
                .monitor
                .as_ref()
                .is_some_and(|machine| machine.up && !known.state().unmeasured);
            let free = known
                .monitor
                .as_ref()
                .filter(|_| fresh)
                .and_then(|machine| machine.root_avail_bytes);
            row.push(match free {
                Some(free) => Cell::text(format::bytes(tx.lang, free)),
                None => Cell::Empty,
            });
            // The highest as it is: what one reads at the end of the row.
            let peak = values.into_iter().flatten().max_by(f64::total_cmp);
            row.push(Cell::text(
                peak.map_or_else(|| tx.t("figure.part_unread"), format::percent),
            ));
            row
        };
    Block::Table {
        title: tx.t("infra.machines"),
        note: None,
        columns,
        rows: known.iter().map(row).collect(),
    }
}

/// What the screen of one machine is made of.
#[derive(Debug, Clone, Copy)]
pub struct One<'a> {
    /// The machine.
    pub machine: &'a Machine,
    /// Its last day.
    pub day: &'a Day,
    /// The use of its disk, a value a day, today last; empty when none is
    /// kept.
    pub month: &'a [Option<f32>],
    /// What each workload has in use of the memory of every machine.
    pub memory: &'a Section<Vec<WorkloadMemory>>,
    /// The workloads, for their state and what can be done to them.
    pub workloads: &'a [Workload],
    /// When all of it was read, seconds since 1970, UTC.
    pub now: u64,
}

/// One service on the machine.
struct Held<'a> {
    name: &'a str,
    scope: &'a str,
    bytes: u64,
    cpu: Option<u64>,
    share: f64,
    state: Option<Health>,
    workload: Option<&'a Workload>,
}

/// What runs on the machine by the memory it has, the largest first.
fn held<'a>(one: &One<'a>) -> Vec<Held<'a>> {
    let machine = one.machine;
    let all = one.memory.ready().map_or(&[][..], Vec::as_slice);
    // Of what is said twice, by two sources of one cluster, the first.
    let here: Vec<&WorkloadMemory> = all
        .iter()
        .filter(|one| {
            (one.bytes > 0 || one.cpu_millis.is_some())
                && one.machine.eq_ignore_ascii_case(&machine.name)
        })
        .collect();
    let sum = here.iter().map(|one| one.bytes).sum();
    let whole = machine.memory_total_bytes.unwrap_or(sum);
    let memory = &KINDS[MEMORY];
    let full = values(machine)[MEMORY].is_some_and(|percent| percent > memory.limit);
    let mut held: Vec<Held> = here
        .into_iter()
        .map(|memory_of| {
            let of = &memory_of.workload;
            let workload = one.workloads.iter().find(|workload| {
                workload.source == of.source
                    && workload.scope == of.scope
                    && workload.name == of.name
            });
            let share = share(memory_of.bytes, whole);
            let large = full && share * 100.0 > LARGE * memory.limit;
            Held {
                name: &of.name,
                scope: &of.scope,
                bytes: memory_of.bytes,
                cpu: memory_of.cpu_millis,
                share,
                state: match workload.map(Workload::health) {
                    Some(Health::Down) => Some(Health::Down),
                    Some(Health::Degraded) => Some(Health::Degraded),
                    _ => large.then_some(Health::Degraded),
                },
                workload,
            }
        })
        .collect();
    held.sort_by_key(|one| (Reverse(one.bytes), one.scope, one.name));
    held
}

/// The three largest of `held` in memory, or in processor.
fn largest<'a, 'b>(held: &'b [Held<'a>], processor: bool) -> Vec<&'b Held<'a>> {
    let mut all: Vec<&Held> = held
        .iter()
        .filter(|one| !processor || one.cpu.is_some())
        .collect();
    if processor {
        all.sort_by_key(|one| (Reverse(one.cpu.unwrap_or(0)), one.scope, one.name));
    }
    all.truncate(3);
    all
}

/// The services as parts of the memory: each is the row of its place in the
/// list. What is past the room of the figure is one part, which leads nowhere.
fn parts(tx: &Texts, machine: &Machine, held: &[Held]) -> Vec<Part> {
    let fit = if held.len() > PARTS_MAX {
        PARTS_MAX - 1
    } else {
        held.len()
    };
    let (alone, rest) = held.split_at(fit);
    let mut parts: Vec<Part> = alone
        .iter()
        .map(|one| Part {
            name: one.name.to_string(),
            share: one.share,
            value: Some(format::bytes(tx.lang, one.bytes)),
            state: one.state,
            target: Some(Target::Machine {
                machine: machine.name.clone(),
                measure: Some(KINDS[MEMORY].id.to_string()),
            }),
        })
        .collect();
    if !rest.is_empty() {
        let bytes = rest.iter().map(|one| one.bytes).sum();
        parts.push(Part {
            name: tx.t("figure.others"),
            share: rest.iter().map(|one| one.share).sum(),
            value: Some(format::bytes(tx.lang, bytes)),
            state: None,
            target: None,
        });
    }
    parts
}

/// The screen of one machine, with `measure` shown, or its memory.
/// `restartable` says which workloads get a restart button.
pub fn machine(
    tx: &Texts,
    one: &One<'_>,
    measure: Option<&str>,
    restartable: &dyn Fn(&Workload) -> bool,
) -> Screen {
    machine_with(tx, one, measure, restartable, None)
}

/// [`machine`], with the state already decided from every source when known.
pub fn machine_with(
    tx: &Texts,
    one: &One<'_>,
    measure: Option<&str>,
    restartable: &dyn Fn(&Workload) -> bool,
    resolved: Option<MachineState>,
) -> Screen {
    let machine = one.machine;
    let reading_age = one.day.silent_for(one.now);
    let state = resolved.unwrap_or_else(|| {
        machine_state(MachineFacts {
            monitor: Some(machine.reading_health()),
            node: None,
            agent: None,
            reading_age,
        })
    });
    let down = state.health == Health::Down;
    let unmeasured = state.unmeasured;
    let at = KINDS
        .iter()
        .position(|kind| Some(kind.id) == measure)
        .unwrap_or(MEMORY);
    let measured = if unmeasured {
        [None; 3]
    } else {
        values(machine)
    };
    let (kind, values) = (&KINDS[at], measured);
    let held = held(one);
    let day = one.day.of(at);
    let full = (at == DISK).then(|| full_in(one.month)).flatten();
    let history = if at == DISK {
        // From the first day that is known.
        let days = one.month.iter().skip_while(|day| day.is_none());
        let points: Vec<_> = days.map(|day| day.map(f64::from)).collect();
        (points.len() > 1).then_some(History {
            every: 86_400,
            points,
            full_in: full,
        })
    } else {
        one.day.enough(at).then(|| History {
            every: 900,
            points: day.clone(),
            full_in: None,
        })
    };
    let history = history.filter(|_| !down && !unmeasured);
    let services = held.len() as u64;
    let name = tx.t(kind.text);
    let figure = Figure::Load {
        measure: name.clone(),
        unit: "%".into(),
        percent: values[at],
        limit: Some(kind.limit),
        before: day
            .first()
            .copied()
            .flatten()
            .filter(|_| !down && !unmeasured),
        parts: if down {
            // The whole of it stopped.
            vec![Part {
                name: machine.name.clone(),
                share: 1.0,
                value: None,
                state: Some(Health::Down),
                target: None,
            }]
        } else if unmeasured {
            Vec::new()
        } else if at == MEMORY {
            parts(tx, machine, &held)
        } else {
            Vec::new()
        },
        history: history.clone(),
        others: [MEMORY, PROCESSOR, DISK]
            .map(|at| Choice {
                id: KINDS[at].id.to_string(),
                name: tx.t(KINDS[at].text),
                percent: values[at],
                limit: Some(KINDS[at].limit),
            })
            .into(),
    };
    let limit = format::percent(kind.limit);
    let (health, facts, headline, note) = match values[at] {
        _ if down => (
            Health::Down,
            Vec::new(),
            tx.with("figure.silent", &[("name", &machine.name)]),
            match one.day.silent_for(one.now) {
                Some(since) => tx.with("figure.no_reading_for", &[("time", &tx.lasting(since))]),
                None => tx.t("figure.no_reading_now"),
            },
        ),
        _ if unmeasured => {
            let note = match state.since {
                Some(age) => tx.with(
                    "figure.up_unmeasured_since",
                    &[("time", &since_clock(one.now, age))],
                ),
                None => tx.t("figure.up_unmeasured"),
            };
            (
                Health::Up,
                Vec::new(),
                tx.with("figure.measure_unread", &[("measure", &name)]),
                note,
            )
        }
        None => (
            Health::Unknown,
            Vec::new(),
            tx.with("figure.measure_unread", &[("measure", &name)]),
            match state.since {
                Some(age) => tx.with(
                    "figure.unknown_since",
                    &[("time", &since_clock(one.now, age))],
                ),
                None => String::new(),
            },
        ),
        Some(value) => {
            let over = value > kind.limit;
            let (health, key) = if over {
                (Health::Degraded, "figure.measure_over")
            } else {
                (Health::Up, "figure.measure_within")
            };
            let fact = Fact {
                value: large(value),
                label: String::new(),
            };
            let note = note(tx, one, at, &held, (over, full, history.is_some()));
            let headline = tx.with(key, &[("measure", &name)]);
            (health, vec![fact], headline, note)
        }
    };
    let summary = match values[at] {
        None => headline.clone(),
        Some(value) => {
            let said = tx.with(
                "figure.load",
                &[
                    ("measure", &name),
                    ("value", &format::percent(value)),
                    ("limit", &limit),
                ],
            );
            if at == MEMORY && services > 0 {
                format!("{said} {}", tx.count("figure.load_services", services))
            } else {
                said
            }
        }
    };
    let mut blocks = vec![
        figure.block(&summary),
        Block::Hero {
            eyebrow: note,
            headline,
            health,
            facts,
        },
    ];
    match one.memory {
        Section::Failed(error) => blocks.push(tx.failed(tx.t("figure.services"), error)),
        _ if held.is_empty() => {}
        _ => {
            let cpu_total: u64 = held.iter().filter_map(|one| one.cpu).sum();
            let memory_top = largest(&held, false);
            if !memory_top.is_empty() {
                blocks.push(Block::Cards {
                    title: tx.t("figure.memory"),
                    style: CardStyle::Row,
                    cards: memory_top
                        .iter()
                        .map(|service| {
                            card(tx, machine, (service, &held), false, cpu_total, restartable)
                        })
                        .collect(),
                });
            }
            let processor_top = largest(&held, true);
            if !processor_top.is_empty() {
                blocks.push(Block::Cards {
                    title: tx.t("figure.processor"),
                    style: CardStyle::Row,
                    cards: processor_top
                        .iter()
                        .map(|service| {
                            card(tx, machine, (service, &held), true, cpu_total, restartable)
                        })
                        .collect(),
                });
            }
        }
    }
    Screen {
        module: Module::Infra,
        title: machine.name.clone(),
        blocks,
    }
}

/// What follows from the value: who fills it, what it is of, or when it is
/// full.
fn note(
    tx: &Texts,
    one: &One<'_>,
    at: usize,
    held: &[Held],
    (over, full, past): (bool, Option<u32>, bool),
) -> String {
    let limit = || {
        tx.with(
            "figure.limit",
            &[("limit", &format::percent(KINDS[at].limit))],
        )
    };
    let bytes = |value| format::bytes(tx.lang, value);
    let machine = one.machine;
    let used = |used: u64, total: u64| {
        let values = [("used", &*bytes(used)), ("total", &*bytes(total))];
        tx.with("figure.used", &values)
    };
    match at {
        MEMORY => {
            let Some(total) = machine.memory_total_bytes else {
                return limit();
            };
            if let Some(first) = held.first().filter(|_| over) {
                let values = [
                    ("name", first.name),
                    ("used", &*bytes(first.bytes)),
                    ("total", &*bytes(total)),
                ];
                return tx.with("figure.uses", &values);
            }
            let percent = machine.memory_percent.unwrap_or_default().clamp(0.0, 100.0);
            // Whole bytes, to be written with one decimal.
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_precision_loss,
                clippy::cast_sign_loss
            )]
            let in_use = (total as f64 * percent / 100.0) as u64;
            format!("{} {}", used(in_use, total), limit())
        }
        DISK => match (full, disk_used(machine)) {
            (Some(days), _) => tx.count("figure.full_in", days.into()),
            (None, Some((in_use, size))) => format!("{} {}", used(in_use, size), limit()),
            (None, None) => limit(),
        },
        _ if past => format!("{} {}", limit(), tx.t("figure.last_day")),
        _ => limit(),
    }
}

/// One service as a row, with what a restart does when the reader may ask
/// for one.
fn card(
    tx: &Texts,
    machine: &Machine,
    (service, held): (&Held, &[Held]),
    processor: bool,
    cpu_total: u64,
    restartable: &dyn Fn(&Workload) -> bool,
) -> Card {
    let cpu_text = || {
        format!(
            "{} {}",
            format::processors(tx.lang, service.cpu.unwrap_or(0)),
            tx.t("figure.cpu")
        )
    };
    let value = if processor {
        cpu_text()
    } else {
        format::bytes(tx.lang, service.bytes)
    };
    // Its scope only where two are called the same.
    let twice = held.iter().filter(|one| one.name == service.name).count() > 1;
    let mut said = if processor {
        tx.with("figure.used_processor", &[("used", &cpu_text())])
    } else {
        match machine.memory_total_bytes {
            Some(total) => tx.with(
                "figure.used_memory",
                &[("used", &value), ("total", &format::bytes(tx.lang, total))],
            ),
            None => String::new(),
        }
    };
    let named = [("name", service.name)];
    let command = service
        .workload
        .filter(|workload| WorkloadKind::ALL.contains(&workload.kind) && restartable(workload))
        .map(|workload| CardCommand {
            label: tx.with("figure.restart", &named),
            command: Command::restart(workload.kind, &workload.reference()),
        });
    if command.is_some() {
        said = format!("{said} {}", tx.with("figure.restart_cost", &named));
    }
    let meter = if processor {
        #[allow(clippy::cast_precision_loss)]
        let percent = match (machine.cpu_percent, cpu_total) {
            (Some(machine_percent), total) if total > 0 => {
                Some(machine_percent * service.cpu.unwrap_or(0) as f64 / total as f64)
            }
            _ => None,
        };
        Meter {
            label: tx.t(KINDS[PROCESSOR].text),
            percent,
            limit: Some(KINDS[PROCESSOR].limit),
            ..Meter::default()
        }
    } else {
        Meter {
            label: tx.t(KINDS[MEMORY].text),
            percent: Some(service.share * 100.0),
            limit: Some(KINDS[MEMORY].limit),
            ..Meter::default()
        }
    };
    Card {
        title: service.name.to_string(),
        subtitle: twice.then(|| service.scope.to_string()),
        lines: Some(said.trim().to_string())
            .filter(|said| !said.is_empty())
            .into_iter()
            .collect(),
        status: service.state.map(|health| Status {
            health,
            label: tx.marked(health),
        }),
        meters: vec![meter],
        value: Some(value),
        action: service
            .workload
            .filter(|workload| workload.can(WorkloadVerb::Diagnose))
            .map(|workload| {
                let reference = workload.reference();
                Action {
                    label: tx.t("figure.details"),
                    url: reference.page_path(),
                    target: Some(Target::Workload {
                        source: reference.source,
                        scope: reference.scope,
                        name: reference.name,
                        logs: None,
                    }),
                }
            }),
        command,
        ..Card::default()
    }
}

/// The screen of a machine that no source reports, or that could not be read.
pub fn not_found(tx: &Texts, name: &str) -> Screen {
    Screen {
        module: Module::Infra,
        title: format::shortened(name, 64),
        blocks: vec![tx.note(String::new(), Tone::Failed, "figure.machine_unknown")],
    }
}

#[cfg(test)]
mod tests;
