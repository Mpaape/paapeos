//! The scheduler: a pure function from a task and the pool to a machine,
//! or to the reason each machine was not chosen.
//!
//! [`schedule`] places one task. It **filters** every machine (online and
//! reconciled, not drained, architecture, system, a runner that can carry
//! out the spec (and fetch its inputs) and enforce what the task must have
//! enforced: every limit it asks for with `isolation = "required"`, and no
//! network whenever it must have none; not one that refused an earlier
//! attempt of the task for want of something, a short while ago, at its
//! agent's current start; labels, then the free processor, memory, scratch disk,
//! attempt slots and GPU devices after every commitment), then **scores**
//! the ones left by the slack they keep and how few attempts they run,
//! with a small penalty for taking a machine's free GPUs with a task that
//! needs none. Preferred labels (data locality) only break ties between
//! equal scores, then the machine id does: the same input always gives the
//! same answer, whatever the order of the machines.
//!
//! [`plan`] places a whole queue in one pass. Tasks go in priority order,
//! older first, each class climbing one level every
//! [`Timing::aging_seconds`] it waits. Every placement is committed before
//! the next task is looked at, so two tasks never take the same free
//! capacity. A task that does not fit yet does not stop smaller ones from
//! filling the gaps (backfill), until it has waited
//! [`Timing::hold_after_seconds`]: then the machine where it fits best is
//! held for it, and smaller tasks stop taking that machine. There is no
//! preemption: a hold only waits for what runs there to finish.
//!
//! A pass works out what is free on each machine once, and again only for
//! the machines a placement touches (the machine and its storage group),
//! so it costs about the number of waiting tasks times the number of
//! machines, whatever the number of attempts that hold capacity.
//!
//! Nothing here does I/O or reads a clock; the pass is as good as the view
//! it is given, and the store's compare-and-swap on the task and machine
//! versions makes sure a placement made on an old view is not committed.

use super::attempt::{AttemptKey, Commitment, RefusalKind};
use super::capacity::{
    disk_available, free_but_disk, gpu_matches, pick_gpus, Availability, Holding, Resource,
};
use super::machine::{Arch, Connectivity, Limit, Machine, MachineId, Os, Platform, RunnerKind};
use super::policy::{OnBattery, PhoneUse, PowerScope, PowerSettings};
use super::task::{Task, TaskId, TaskState};
use super::timing::Timing;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What the scheduler sees of the pool at one moment.
#[derive(Debug, Clone, Copy)]
pub struct PoolView<'a> {
    /// Every machine.
    pub machines: &'a [Machine],
    /// What every attempt that is not final holds.
    pub holdings: &'a [Holding],
    /// Now, in seconds since 1970 (UTC).
    pub now: u64,
    /// The pool's clocks.
    pub timing: &'a Timing,
    /// `[pool.power]`.
    pub power: &'a PowerSettings,
    /// Samples received before this moment do not count. After the server
    /// starts, it is set to the start: a machine takes new work only once
    /// it reported again, so the server knows what it runs.
    pub reconciled_since: u64,
}

impl PowerSettings {
    /// Why the power and heat of `machine`'s newest sample keep new tasks
    /// from it; empty when they do not.
    #[must_use]
    pub fn reasons(&self, machine: &Machine) -> Vec<Reason> {
        let power = machine.power();
        let ruled = machine.phone || (self.apply_to == PowerScope::Battery && power.is_some());
        if !ruled {
            return Vec::new();
        }
        let Some(power) = power else {
            return vec![Reason::PowerUnknown];
        };
        let mut reasons = Vec::new();
        if self.on_battery == OnBattery::Refuse {
            match power.charging {
                Some(true) => {}
                Some(false) => reasons.push(Reason::OnBattery {
                    percent: power.battery_percent,
                }),
                None if machine.phone => reasons.push(Reason::PowerUnknown),
                None => {}
            }
        }
        let resting = self.resting(machine.resting, Some(&power));
        if let Some(percent) = power.battery_percent.filter(|_| resting.low) {
            reasons.push(Reason::LowBattery {
                percent,
                min: self.enough_battery_percent(),
            });
        }
        if resting.hot {
            reasons.push(Reason::Hot {
                millicelsius: power.temperature_millicelsius,
            });
        }
        reasons
    }
}

/// Why a machine was not chosen for a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Reason {
    /// It stopped reporting.
    Offline,
    /// Its newest sample of load is too old.
    Stale,
    /// It has not reported since the server started, so what it runs is
    /// not known yet.
    NotReconciled,
    /// An operator is draining it.
    Draining,
    /// It is not plugged in, and `[pool.power]` refuses that.
    OnBattery {
        /// The charge left, 0 to 100, when it says.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        percent: Option<u8>,
    },
    /// Its charge is under `min_battery_percent`, or has not risen enough
    /// above it again.
    LowBattery {
        /// The charge left.
        percent: u8,
        /// The charge from which it takes work again: the margin above
        /// `min_battery_percent`.
        min: u8,
    },
    /// It is too hot, still cooling, or slowed down by the heat.
    Hot {
        /// Its battery's temperature, in thousandths of a degree Celsius,
        /// when it says.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        millicelsius: Option<i32>,
    },
    /// A phone that does not say whether it is plugged in.
    PowerUnknown,
    /// It is a phone, and the task's profile leaves phones out.
    Phone,
    /// It is not a phone, and the task's profile runs on phones only.
    NotPhone,
    /// The architecture its tasks would run on is not the one the task
    /// needs.
    Arch {
        /// What the task needs.
        wanted: Arch,
        /// What its first runner that could take the task runs on: the
        /// machine's own, or the runner's platform.
        has: Arch,
    },
    /// The operating system its tasks would run on is not the one the task
    /// needs.
    Os {
        /// What the task needs.
        wanted: Os,
        /// What its first runner that could take the task runs on: the
        /// machine's own, or the runner's platform.
        has: Os,
    },
    /// None of its runners can carry out the task's spec, or none is one
    /// the task accepts.
    Runner,
    /// The task requires its limits enforced, and no fitting runner of the
    /// machine enforces these.
    Isolation {
        /// The limits no runner enforces.
        missing: Vec<Limit>,
    },
    /// It lacks a label the task requires, or has another value.
    Label {
        /// The label.
        key: String,
        /// The value the task requires.
        wanted: String,
        /// The value the machine has, if any.
        has: Option<String>,
    },
    /// Even empty, it does not have enough: the task never fits here.
    TooSmall {
        /// The resource.
        resource: Resource,
        /// What the task asks for.
        requested: u64,
        /// The most the machine offers.
        allocatable: u64,
    },
    /// Not enough is free now; it may fit when other attempts finish.
    Insufficient {
        /// The resource.
        resource: Resource,
        /// What the task asks for.
        requested: u64,
        /// What is free.
        available: u64,
    },
    /// The machine is held for a task that has waited too long.
    Held {
        /// The task it is held for.
        task: TaskId,
    },
    /// The machine refused an earlier attempt of the task for want of
    /// something, at its agent's current start, a short while ago
    /// ([`Task::refused_by`]).
    Refused {
        /// Why, as the machine said.
        kind: RefusalKind,
        /// What it said.
        message: String,
    },
    /// A reason this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl Reason {
    /// The reason's name in the API.
    #[must_use]
    pub fn slug(&self) -> &'static str {
        match self {
            Reason::Offline => "offline",
            Reason::Stale => "stale",
            Reason::NotReconciled => "not_reconciled",
            Reason::Draining => "draining",
            Reason::OnBattery { .. } => "on_battery",
            Reason::LowBattery { .. } => "low_battery",
            Reason::Hot { .. } => "hot",
            Reason::PowerUnknown => "power_unknown",
            Reason::Phone => "phone",
            Reason::NotPhone => "not_phone",
            Reason::Arch { .. } => "arch",
            Reason::Os { .. } => "os",
            Reason::Runner => "runner",
            Reason::Isolation { .. } => "isolation",
            Reason::Label { .. } => "label",
            Reason::TooSmall { .. } => "too_small",
            Reason::Insufficient { .. } => "insufficient",
            Reason::Held { .. } => "held",
            Reason::Refused { .. } => "refused",
            Reason::Unknown => "unknown",
        }
    }

    /// Whether the machine would take the task once capacity frees up.
    #[must_use]
    pub fn is_capacity(&self) -> bool {
        matches!(self, Reason::Insufficient { .. } | Reason::Held { .. })
    }
}

/// Why a machine scores what it scores. Higher is better.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Score {
    /// What decides: the mean of `slack` and `spread`, less `gpu_penalty`.
    pub total: u32,
    /// The share of the machine's processor or memory, whichever is
    /// smaller, still free after the task is placed, in percent.
    pub slack: u32,
    /// The share of its attempt slots free before the task is placed, in
    /// percent.
    pub spread: u32,
    /// Taken off when a task that needs no GPU would sit on a machine with
    /// free GPUs.
    pub gpu_penalty: u32,
    /// How many of the task's preferred labels the machine has. Only a
    /// tie-break between equal totals.
    pub locality: u32,
}

/// The penalty for taking a machine with free GPUs for a task that needs
/// none.
pub const GPU_PENALTY: u32 = 10;

/// What the scheduler thought of one machine for one task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    /// The machine.
    pub machine: MachineId,
    /// Its name.
    pub name: String,
    /// Its score, when it could take the task.
    pub score: Option<Score>,
    /// Why it could not, every reason found; empty when it could.
    pub reasons: Vec<Reason>,
}

/// Where a task goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    /// The machine.
    pub machine: MachineId,
    /// The runner that carries it out there.
    pub runner: RunnerKind,
    /// The GPU devices it gets, by id.
    pub gpus: Vec<String>,
    /// The machine's score.
    pub score: Score,
    /// What the scheduler thought of every machine, by id.
    pub verdicts: Vec<Verdict>,
}

/// Why a task goes nowhere for now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unschedulable {
    /// What the scheduler thought of every machine, by id.
    pub verdicts: Vec<Verdict>,
}

impl Unschedulable {
    /// Whether some machine would take the task once capacity frees up.
    #[must_use]
    pub fn waits_for_capacity(&self) -> bool {
        self.verdicts
            .iter()
            .any(|verdict| verdict.reasons.iter().all(Reason::is_capacity))
    }

    /// A short sentence for people, counting machines by their first
    /// reason: `no machine fits: 2 insufficient, 1 offline`.
    #[must_use]
    pub fn summary(&self) -> String {
        if self.verdicts.is_empty() {
            return "no machine in the pool".to_string();
        }
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for verdict in &self.verdicts {
            if let Some(first) = verdict.reasons.first() {
                *counts.entry(first.slug()).or_default() += 1;
            }
        }
        let parts: Vec<String> = counts
            .iter()
            .map(|(reason, count)| format!("{count} {reason}"))
            .collect();
        format!("no machine fits: {}", parts.join(", "))
    }
}

/// What the scheduler decided for one task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    /// Place it there.
    Place(Placement),
    /// It waits.
    Wait(Unschedulable),
}

/// The runner that carries out `task` on `machine`: among the runners that
/// can take it (its spec and its inputs, [`RunnerKind::takes`]), that the
/// task accepts and whose tasks run on the system and architecture it asks
/// for ([`Machine::platform_of`]: a container engine on macOS runs Linux),
/// the first in a stable order that enforces every limit the task must
/// have enforced (all it asks for with required isolation, the network
/// when it must have none).
///
/// # Errors
///
/// [`Reason::Runner`] when no runner can take it; [`Reason::Arch`] or
/// [`Reason::Os`] when none runs on what the task asks for; and
/// [`Reason::Isolation`] with what the best of them misses when none
/// enforces enough.
pub fn runner_for(task: &Task, machine: &Machine) -> Result<RunnerKind, Reason> {
    choose_runner(task, machine).map_err(|mut reasons| reasons.remove(0))
}

/// [`runner_for`], with every reason when there is more than one (the
/// architecture and the system both wrong).
fn choose_runner(task: &Task, machine: &Machine) -> Result<RunnerKind, Vec<Reason>> {
    let needs = &task.requirements;
    let mut taking: Vec<_> = machine
        .runners
        .iter()
        .filter(|runner| runner.kind != RunnerKind::Unknown && runner.kind.takes(task))
        .filter(|runner| needs.runners.is_empty() || needs.runners.contains(&runner.kind))
        .collect();
    if taking.is_empty() {
        return Err(vec![Reason::Runner]);
    }
    taking.sort_by_key(|runner| runner.kind);
    let arch_fits = |platform: Platform| {
        needs
            .arch
            .is_none_or(|wanted| wanted == platform.arch && wanted != Arch::Unknown)
    };
    let os_fits = |platform: Platform| {
        needs
            .os
            .is_none_or(|wanted| wanted == platform.os && wanted != Os::Unknown)
    };
    let fitting: Vec<_> = taking
        .iter()
        .copied()
        .filter(|runner| {
            let platform = machine.platform_of(runner);
            arch_fits(platform) && os_fits(platform)
        })
        .collect();
    if fitting.is_empty() {
        // Said of the first runner that could take it, in the stable order.
        let platform = machine.platform_of(taking[0]);
        let mut reasons = Vec::new();
        if let Some(wanted) = needs.arch.filter(|_| !arch_fits(platform)) {
            reasons.push(Reason::Arch {
                wanted,
                has: platform.arch,
            });
        }
        if let Some(wanted) = needs.os.filter(|_| !os_fits(platform)) {
            reasons.push(Reason::Os {
                wanted,
                has: platform.os,
            });
        }
        if reasons.is_empty() {
            // Another runner has the architecture and this one the system.
            reasons.push(Reason::Runner);
        }
        return Err(reasons);
    }
    let wanted = needs.must_enforce();
    if let Some(runner) = fitting
        .iter()
        .find(|runner| runner.enforces.missing(&wanted).is_empty())
    {
        return Ok(runner.kind);
    }
    let missing = fitting
        .iter()
        .map(|runner| runner.enforces.missing(&wanted))
        .min_by_key(Vec::len)
        .unwrap_or_default();
    Err(vec![Reason::Isolation { missing }])
}

/// The rules that do not depend on what is free: whether the machine could
/// ever take the task now. Returns the reasons and the runner it would use.
fn static_reasons(
    task: &Task,
    machine: &Machine,
    view: &PoolView<'_>,
) -> (Vec<Reason>, Option<RunnerKind>) {
    let mut reasons = Vec::new();
    let needs = &task.requirements;
    match machine.connectivity(view.now, view.timing) {
        Connectivity::Online => {
            let reported_since = machine
                .sample
                .as_ref()
                .is_some_and(|sample| sample.received_unix >= view.reconciled_since);
            if !reported_since {
                reasons.push(Reason::NotReconciled);
            }
            // Only what a machine says now counts: an old sample is no
            // news of its battery.
            reasons.extend(view.power.reasons(machine));
        }
        Connectivity::Stale => reasons.push(Reason::Stale),
        Connectivity::Offline | Connectivity::Unknown => reasons.push(Reason::Offline),
    }
    if machine.drain {
        reasons.push(Reason::Draining);
    }
    match needs.phones {
        PhoneUse::Never if machine.phone => reasons.push(Reason::Phone),
        PhoneUse::Only if !machine.phone => reasons.push(Reason::NotPhone),
        _ => {}
    }
    let runner = match choose_runner(task, machine) {
        Ok(runner) => Some(runner),
        Err(why) => {
            reasons.extend(why);
            None
        }
    };
    if let Some(refusal) = task.refused_by(machine, view.now) {
        reasons.push(Reason::Refused {
            kind: refusal.kind,
            message: refusal.message.clone(),
        });
    }

    for (key, wanted) in &needs.labels {
        let has = machine.labels.get(key);
        if has != Some(wanted) {
            reasons.push(Reason::Label {
                key: key.clone(),
                wanted: wanted.clone(),
                has: has.cloned(),
            });
        }
    }

    let allocatable = &machine.allocatable;
    for (resource, requested, offered) in [
        (Resource::Cpu, needs.cpu_millis, allocatable.cpu_millis),
        (
            Resource::Memory,
            needs.memory_bytes,
            allocatable.memory_bytes,
        ),
        (Resource::Disk, needs.disk_bytes, allocatable.disk_bytes),
    ] {
        if requested > offered {
            reasons.push(Reason::TooSmall {
                resource,
                requested,
                allocatable: offered,
            });
        }
    }
    if let Some(gpu) = &needs.gpu {
        let matching = machine
            .gpus
            .iter()
            .filter(|device| gpu_matches(device, gpu))
            .count();
        let matching = u64::try_from(matching).unwrap_or(u64::MAX);
        if u64::from(gpu.count) > matching {
            reasons.push(Reason::TooSmall {
                resource: Resource::Gpus,
                requested: u64::from(gpu.count),
                allocatable: matching,
            });
        }
    }
    (reasons, runner)
}

/// The rules that depend on what is free now.
fn capacity_reasons(task: &Task, machine: &Machine, free: &Availability) -> Vec<Reason> {
    let needs = &task.requirements;
    let mut reasons = Vec::new();
    for (resource, requested, available) in [
        (Resource::Cpu, needs.cpu_millis, free.cpu_millis),
        (Resource::Memory, needs.memory_bytes, free.memory_bytes),
        (Resource::Disk, needs.disk_bytes, free.disk_bytes),
        (Resource::Tasks, 1, u64::from(free.tasks)),
    ] {
        if requested > available {
            reasons.push(Reason::Insufficient {
                resource,
                requested,
                available,
            });
        }
    }
    if let Some(gpu) = &needs.gpu {
        if pick_gpus(machine, &free.free_gpus, gpu).is_none() {
            let free_matching = free
                .free_gpus
                .iter()
                .filter(|id| {
                    machine
                        .gpus
                        .iter()
                        .any(|device| &device.id == *id && gpu_matches(device, gpu))
                })
                .count();
            reasons.push(Reason::Insufficient {
                resource: Resource::Gpus,
                requested: u64::from(gpu.count),
                available: u64::try_from(free_matching).unwrap_or(u64::MAX),
            });
        }
    }
    reasons
}

fn percent(part: u64, whole: u64) -> u32 {
    if whole == 0 {
        return 0;
    }
    let value = u128::from(part) * 100 / u128::from(whole);
    u32::try_from(value.min(100)).unwrap_or(100)
}

fn score(task: &Task, machine: &Machine, free: &Availability, holding_count: usize) -> Score {
    let needs = &task.requirements;
    let cpu_after = free.cpu_millis.saturating_sub(needs.cpu_millis);
    let memory_after = free.memory_bytes.saturating_sub(needs.memory_bytes);
    let slack = percent(cpu_after, machine.allocatable.cpu_millis)
        .min(percent(memory_after, machine.allocatable.memory_bytes));
    let spread = 100u32.saturating_sub(percent(
        u64::try_from(holding_count).unwrap_or(u64::MAX),
        u64::from(machine.allocatable.max_tasks),
    ));
    let gpu_penalty = if needs.gpu_count() == 0 && !free.free_gpus.is_empty() {
        GPU_PENALTY
    } else {
        0
    };
    let locality = needs
        .preferred_labels
        .iter()
        .filter(|(key, value)| machine.labels.get(*key) == Some(*value))
        .count();
    Score {
        total: ((slack + spread) / 2).saturating_sub(gpu_penalty),
        slack,
        spread,
        gpu_penalty,
        locality: u32::try_from(locality).unwrap_or(u32::MAX),
    }
}

/// The runner and GPU devices a task would use on a machine it fits.
type Chosen = (RunnerKind, Vec<String>);

/// What is free on every machine of a view, kept up to date while one pass
/// places tasks. Each machine's availability is worked out once, and again
/// only for the machines a placement touches (the machine, and the other
/// members of its storage group), so a pass costs about the number of
/// tasks times the number of machines, however many attempts hold
/// capacity.
struct Ledger<'a> {
    /// The machines, sorted by id.
    machines: Vec<&'a Machine>,
    /// What every machine's attempts hold.
    held: BTreeMap<MachineId, Vec<Holding>>,
    /// The members of every storage group.
    groups: BTreeMap<&'a str, Vec<&'a Machine>>,
    /// What is free on every machine.
    free: BTreeMap<MachineId, Availability>,
}

impl<'a> Ledger<'a> {
    fn new(machines: &'a [Machine], holdings: &[Holding]) -> Ledger<'a> {
        let mut sorted: Vec<&Machine> = machines.iter().collect();
        sorted.sort_by_key(|machine| machine.id);
        let mut held: BTreeMap<MachineId, Vec<Holding>> = BTreeMap::new();
        for holding in holdings {
            held.entry(holding.machine)
                .or_default()
                .push(holding.clone());
        }
        let mut groups: BTreeMap<&str, Vec<&Machine>> = BTreeMap::new();
        for machine in &sorted {
            if let Some(group) = &machine.storage_group {
                groups.entry(group.as_str()).or_default().push(machine);
            }
        }
        let mut ledger = Ledger {
            machines: sorted,
            held,
            groups,
            free: BTreeMap::new(),
        };
        for machine in ledger.machines.clone() {
            let free = free_but_disk(machine, &ledger.holdings(machine.id));
            ledger.free.insert(machine.id, free);
        }
        // Scratch disk once per storage group, and once per machine alone.
        let groups: Vec<Vec<&Machine>> = ledger.groups.values().cloned().collect();
        for members in groups {
            ledger.share_disk(&members);
        }
        for machine in ledger.machines.clone() {
            if machine.storage_group.is_none() {
                ledger.share_disk(&[machine]);
            }
        }
        ledger
    }

    fn holdings(&self, id: MachineId) -> Vec<&Holding> {
        self.held
            .get(&id)
            .map(|held| held.iter().collect())
            .unwrap_or_default()
    }

    /// The machines whose scratch disk is `machine`'s: its storage group,
    /// or itself.
    fn sharing(&self, machine: &'a Machine) -> Vec<&'a Machine> {
        match &machine.storage_group {
            Some(group) => self.groups.get(group.as_str()).cloned().unwrap_or_default(),
            None => vec![machine],
        }
    }

    /// Works out the scratch disk the machines of one storage group share,
    /// and gives it to each of them.
    fn share_disk(&mut self, members: &[&'a Machine]) {
        let held: Vec<Vec<&Holding>> = members
            .iter()
            .map(|member| self.holdings(member.id))
            .collect();
        let pairs: Vec<(&Machine, &[&Holding])> = members
            .iter()
            .zip(&held)
            .map(|(member, held)| (*member, held.as_slice()))
            .collect();
        let disk = disk_available(&pairs);
        for member in members {
            if let Some(free) = self.free.get_mut(&member.id) {
                free.disk_bytes = disk;
            }
        }
    }

    /// Adds what a placement holds, and works out again what it touches:
    /// the machine, and the scratch disk of its storage group.
    fn hold(&mut self, holding: Holding) {
        let id = holding.machine;
        self.held.entry(id).or_default().push(holding);
        let Some(machine) = self.machines.iter().copied().find(|m| m.id == id) else {
            return;
        };
        let mut free = free_but_disk(machine, &self.holdings(id));
        free.disk_bytes = self.free(id).disk_bytes;
        self.free.insert(id, free);
        let members = self.sharing(machine);
        self.share_disk(&members);
    }

    fn free(&self, id: MachineId) -> &Availability {
        static NOTHING: Availability = Availability {
            cpu_millis: 0,
            memory_bytes: 0,
            disk_bytes: 0,
            tasks: 0,
            free_gpus: Vec::new(),
        };
        self.free.get(&id).unwrap_or(&NOTHING)
    }

    fn count(&self, id: MachineId) -> usize {
        self.held.get(&id).map_or(0, Vec::len)
    }
}

/// What the scheduler thinks of each machine, sorted by id, with the
/// runner and devices it would use where the task fits. `holds` maps a
/// held machine to the task it is held for.
fn verdicts(
    task: &Task,
    view: &PoolView<'_>,
    ledger: &Ledger<'_>,
    holds: &BTreeMap<MachineId, TaskId>,
) -> Vec<(Verdict, Option<Chosen>)> {
    ledger
        .machines
        .iter()
        .map(|machine| {
            let (mut reasons, runner) = static_reasons(task, machine, view);
            let free = ledger.free(machine.id);
            // What is free on a machine the server does not hear from is
            // not worth reporting.
            let reachable = !reasons
                .iter()
                .any(|reason| matches!(reason, Reason::Offline | Reason::Stale));
            if reachable {
                reasons.extend(capacity_reasons(task, machine, free));
            }
            if let Some(holder) = holds.get(&machine.id) {
                if *holder != task.id {
                    reasons.push(Reason::Held { task: *holder });
                }
            }
            let gpus = match &task.requirements.gpu {
                Some(gpu) => pick_gpus(machine, &free.free_gpus, gpu),
                None => Some(Vec::new()),
            };
            let chosen = match (reasons.is_empty(), runner, gpus) {
                (true, Some(runner), Some(gpus)) => Some((runner, gpus)),
                _ => None,
            };
            let verdict = Verdict {
                machine: machine.id,
                name: machine.name.clone(),
                score: chosen
                    .as_ref()
                    .map(|_| score(task, machine, free, ledger.count(machine.id))),
                reasons,
            };
            (verdict, chosen)
        })
        .collect()
}

fn decide(
    task: &Task,
    view: &PoolView<'_>,
    ledger: &Ledger<'_>,
    holds: &BTreeMap<MachineId, TaskId>,
) -> Decision {
    let judged = verdicts(task, view, ledger, holds);
    let best = judged
        .iter()
        .filter_map(|(verdict, chosen)| Some((verdict.machine, verdict.score?, chosen.clone()?)))
        .min_by(|(a_id, a, _), (b_id, b, _)| {
            b.total
                .cmp(&a.total)
                .then_with(|| b.locality.cmp(&a.locality))
                .then_with(|| a_id.cmp(b_id))
        });
    let verdicts: Vec<Verdict> = judged.into_iter().map(|(verdict, _)| verdict).collect();
    match best {
        Some((machine, score, (runner, gpus))) => Decision::Place(Placement {
            machine,
            runner,
            gpus,
            score,
            verdicts,
        }),
        None => Decision::Wait(Unschedulable { verdicts }),
    }
}

/// Places one task on the pool `view` shows, or says why each machine
/// cannot take it. Pure and deterministic: the order of the machines does
/// not matter, and the same view always gives the same answer.
#[must_use]
pub fn schedule(task: &Task, view: &PoolView<'_>) -> Decision {
    let ledger = Ledger::new(view.machines, view.holdings);
    decide(task, view, &ledger, &BTreeMap::new())
}

/// A task's priority level at `now`: its class's
/// [`level`](super::Priority::level), one less for every
/// [`Timing::aging_seconds`] it has waited, down to 0 (interactive).
#[must_use]
pub fn effective_level(task: &Task, now: u64, timing: &Timing) -> u64 {
    let waited = now.saturating_sub(task.queued_unix);
    task.priority
        .level()
        .saturating_sub(waited / timing.aging_seconds.max(1))
}

/// The tasks of `tasks` that wait for the scheduler (queued, not being
/// cancelled), in the order it looks at them: lowest effective level
/// first, then the longest waiting, then the lowest id.
#[must_use]
pub fn queue_order<'a>(tasks: &'a [Task], now: u64, timing: &Timing) -> Vec<&'a Task> {
    let mut queue: Vec<&Task> = tasks
        .iter()
        .filter(|task| task.state == TaskState::Queued && !task.cancel_requested)
        .collect();
    queue.sort_by_key(|task| {
        (
            effective_level(task, now, timing),
            task.queued_unix,
            task.id,
        )
    });
    queue
}

/// What one scheduling pass decided.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    /// The tasks to reserve, in the order they were placed.
    pub placements: Vec<(TaskId, Placement)>,
    /// The tasks that wait, with why.
    pub waiting: Vec<(TaskId, Unschedulable)>,
    /// The machines held for a task that has waited too long.
    pub holds: Vec<(MachineId, TaskId)>,
}

/// Places every waiting task of `tasks` in one pass over `view`.
///
/// Each placement is added to the holdings before the next task is looked
/// at, so the plan never promises the same capacity twice. See the module
/// documentation for the order, the backfill and the holds.
#[must_use]
pub fn plan(tasks: &[Task], view: &PoolView<'_>) -> Plan {
    let mut ledger = Ledger::new(view.machines, view.holdings);
    let mut holds: BTreeMap<MachineId, TaskId> = BTreeMap::new();
    let mut result = Plan::default();
    for task in queue_order(tasks, view.now, view.timing) {
        match decide(task, view, &ledger, &holds) {
            Decision::Place(placement) => {
                ledger.hold(Holding {
                    machine: placement.machine,
                    attempt: AttemptKey {
                        task: task.id,
                        generation: task.generation + 1,
                    },
                    commitment: Commitment {
                        cpu_millis: task.requirements.cpu_millis,
                        memory_bytes: task.requirements.memory_bytes,
                        disk_bytes: task.requirements.disk_bytes,
                        gpus: placement.gpus.clone(),
                    },
                });
                result.placements.push((task.id, placement));
            }
            Decision::Wait(unschedulable) => {
                let starving =
                    view.now.saturating_sub(task.queued_unix) >= view.timing.hold_after_seconds;
                if starving {
                    if let Some(machine) = hold_candidate(task, &unschedulable, &ledger) {
                        holds.insert(machine, task.id);
                        result.holds.push((machine, task.id));
                    }
                }
                result.waiting.push((task.id, unschedulable));
            }
        }
    }
    result
}

/// The machine to hold for a task that waits too long: among the machines
/// it would fit once capacity frees up and that no one else holds, the one
/// with the most of what it needs free already, then the lowest id.
fn hold_candidate(
    task: &Task,
    unschedulable: &Unschedulable,
    ledger: &Ledger<'_>,
) -> Option<MachineId> {
    let needs = &task.requirements;
    unschedulable
        .verdicts
        .iter()
        .filter(|verdict| {
            verdict
                .reasons
                .iter()
                .all(|reason| matches!(reason, Reason::Insufficient { .. }))
        })
        .map(|verdict| {
            let free = ledger.free(verdict.machine);
            let ready = percent(free.cpu_millis, needs.cpu_millis.max(1))
                .min(percent(free.memory_bytes, needs.memory_bytes.max(1)));
            (verdict.machine, ready)
        })
        .min_by(|(a_id, a), (b_id, b)| b.cmp(a).then_with(|| a_id.cmp(b_id)))
        .map(|(machine, _)| machine)
}

#[cfg(test)]
mod tests;
