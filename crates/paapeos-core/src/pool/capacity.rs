//! Capacity accounting: how much of a machine is still free for a new
//! attempt.
//!
//! An attempt's [`Commitment`] counts from its reservation until it is
//! final, whatever the heartbeats say in between. For processor, memory and
//! scratch disk:
//!
//! ```text
//! available = max(0, min(allocatable - committed, observed_free - pending))
//! pending   = sum over the attempts holding the machine of
//!             max(0, requested - observed_use)
//! ```
//!
//! An attempt that is not running yet has no observed use, so all of what it
//! requested is pending. Machines that share their scratch storage (a
//! storage group) count its free space once for all of them. GPUs are held
//! by device id.

use super::attempt::{Attempt, AttemptKey, Commitment};
use super::machine::{Gpu, Machine, MachineId};
use super::task::GpuRequest;
use serde::{Deserialize, Serialize};

/// What one attempt holds of one machine, as the scheduler sees it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Holding {
    /// The machine.
    pub machine: MachineId,
    /// The attempt.
    pub attempt: AttemptKey,
    /// What it holds.
    pub commitment: Commitment,
}

impl Holding {
    /// What `attempt` holds, when it still holds anything.
    #[must_use]
    pub fn of(attempt: &Attempt) -> Option<Holding> {
        attempt.holds_capacity().then(|| Holding {
            machine: attempt.machine,
            attempt: attempt.key(),
            commitment: attempt.commitment.clone(),
        })
    }

    /// What every attempt of `attempts` that still holds capacity holds.
    #[must_use]
    pub fn all(attempts: &[Attempt]) -> Vec<Holding> {
        attempts.iter().filter_map(Holding::of).collect()
    }
}

/// A resource the scheduler accounts for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Resource {
    /// Processor time, in thousandths of a processor.
    Cpu,
    /// Memory, in bytes.
    Memory,
    /// Scratch disk, in bytes.
    Disk,
    /// Attempts at once.
    Tasks,
    /// GPU devices.
    Gpus,
    /// A resource this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl Resource {
    /// The resource's name in the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Resource::Cpu => "cpu",
            Resource::Memory => "memory",
            Resource::Disk => "disk",
            Resource::Tasks => "tasks",
            Resource::Gpus => "gpus",
            Resource::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for Resource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.slug())
    }
}

/// What is still free on a machine for a new attempt.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct Availability {
    /// Processor time, in thousandths of a processor.
    pub cpu_millis: u64,
    /// Memory.
    pub memory_bytes: u64,
    /// Scratch disk, counted once for a storage group.
    pub disk_bytes: u64,
    /// More attempts it may take.
    pub tasks: u32,
    /// The GPUs no attempt holds, by device id, sorted.
    pub free_gpus: Vec<String>,
}

/// One resource: `max(0, min(allocatable - committed, observed_free - pending))`.
/// Without a sample nothing is known to be free.
fn available(allocatable: u64, committed: u64, observed_free: Option<u64>, pending: u64) -> u64 {
    let by_commitment = allocatable.saturating_sub(committed);
    observed_free.map_or(0, |free| by_commitment.min(free.saturating_sub(pending)))
}

/// What `holding` uses now, from its machine's newest sample; 0 when the
/// sample does not mention it (it is not running yet).
fn observed_use(machine: &Machine, holding: &Holding) -> (u64, u64, u64) {
    machine
        .sample
        .as_ref()
        .and_then(|sample| {
            sample
                .usage
                .iter()
                .find(|usage| usage.attempt == holding.attempt)
        })
        .map_or((0, 0, 0), |usage| {
            (usage.cpu_millis, usage.memory_bytes, usage.disk_bytes)
        })
}

/// What is free on `machine`, given every machine of the pool (for its
/// storage group) and every [`Holding`].
#[must_use]
pub fn availability(machine: &Machine, machines: &[Machine], holdings: &[Holding]) -> Availability {
    let held = |id: MachineId| -> Vec<&Holding> {
        holdings
            .iter()
            .filter(|holding| holding.machine == id)
            .collect()
    };
    let own = held(machine.id);
    let mut members: Vec<(&Machine, Vec<&Holding>)> = match &machine.storage_group {
        Some(group) => machines
            .iter()
            .filter(|other| other.id != machine.id)
            .filter(|other| other.storage_group.as_ref() == Some(group))
            .map(|other| (other, held(other.id)))
            .collect(),
        None => Vec::new(),
    };
    members.push((machine, own.clone()));
    let members: Vec<(&Machine, &[&Holding])> = members
        .iter()
        .map(|(member, held)| (*member, held.as_slice()))
        .collect();
    free_on(machine, &own, &members)
}

/// What is free on `machine`, from what its own attempts hold (`own`) and,
/// for scratch disk, from every member of its storage group with what each
/// holds (`machine` among them; only `machine` when it has no group).
fn free_on(
    machine: &Machine,
    own: &[&Holding],
    members: &[(&Machine, &[&Holding])],
) -> Availability {
    Availability {
        disk_bytes: disk_available(members),
        ..free_but_disk(machine, own)
    }
}

/// What is free on `machine` from what its own attempts hold, but scratch
/// disk, which is the storage group's ([`disk_available`]): left at 0.
pub(crate) fn free_but_disk(machine: &Machine, own: &[&Holding]) -> Availability {
    let sample = machine.sample.as_ref();

    let (mut cpu_committed, mut memory_committed) = (0u64, 0u64);
    let (mut cpu_pending, mut memory_pending) = (0u64, 0u64);
    for holding in own {
        let (cpu_used, memory_used, _) = observed_use(machine, holding);
        cpu_committed = cpu_committed.saturating_add(holding.commitment.cpu_millis);
        memory_committed = memory_committed.saturating_add(holding.commitment.memory_bytes);
        cpu_pending =
            cpu_pending.saturating_add(holding.commitment.cpu_millis.saturating_sub(cpu_used));
        memory_pending = memory_pending
            .saturating_add(holding.commitment.memory_bytes.saturating_sub(memory_used));
    }

    let held_gpus: Vec<&str> = own
        .iter()
        .flat_map(|holding| holding.commitment.gpus.iter().map(String::as_str))
        .collect();
    let mut free_gpus: Vec<String> = machine
        .gpus
        .iter()
        .map(|gpu| gpu.id.clone())
        .filter(|id| !held_gpus.contains(&id.as_str()))
        .collect();
    free_gpus.sort();

    Availability {
        cpu_millis: available(
            machine.allocatable.cpu_millis,
            cpu_committed,
            sample.map(|sample| sample.cpu_free_millis),
            cpu_pending,
        ),
        memory_bytes: available(
            machine.allocatable.memory_bytes,
            memory_committed,
            sample.map(|sample| sample.memory_free_bytes),
            memory_pending,
        ),
        disk_bytes: 0,
        tasks: machine
            .allocatable
            .max_tasks
            .saturating_sub(u32::try_from(own.len()).unwrap_or(u32::MAX)),
        free_gpus,
    }
}

/// Scratch disk free for the machines of one storage group, `members`, each
/// with what it holds (a machine without a group is a group of one). They
/// share one allocatable (the smallest they announce), one observed free
/// space (from the freshest sample among them) and every commitment of
/// every member, so it is the same for each of them.
pub(crate) fn disk_available(members: &[(&Machine, &[&Holding])]) -> u64 {
    let allocatable = members
        .iter()
        .map(|(member, _)| member.allocatable.disk_bytes)
        .min()
        .unwrap_or(0);
    let observed_free = members
        .iter()
        .filter_map(|(member, _)| member.sample.as_ref().map(|sample| (member.id, sample)))
        .max_by(|(a_id, a), (b_id, b)| {
            a.received_unix
                .cmp(&b.received_unix)
                .then_with(|| b_id.cmp(a_id))
        })
        .map(|(_, sample)| sample.disk_free_bytes);
    let (mut committed, mut pending) = (0u64, 0u64);
    for (member, held) in members {
        for holding in *held {
            let (_, _, used) = observed_use(member, holding);
            committed = committed.saturating_add(holding.commitment.disk_bytes);
            pending = pending.saturating_add(holding.commitment.disk_bytes.saturating_sub(used));
        }
    }
    available(allocatable, committed, observed_free, pending)
}

/// Whether `gpu` is what `request` asks for (vendor, memory).
#[must_use]
pub fn gpu_matches(gpu: &Gpu, request: &GpuRequest) -> bool {
    let vendor_ok = request.vendor.as_ref().is_none_or(|wanted| {
        gpu.vendor
            .as_ref()
            .is_some_and(|vendor| vendor.eq_ignore_ascii_case(wanted))
    });
    let memory_ok = request
        .min_memory_bytes
        .is_none_or(|least| gpu.memory_bytes.is_some_and(|memory| memory >= least));
    vendor_ok && memory_ok
}

/// The devices to give an attempt that asks for `request` on `machine`:
/// the first `count` free ones that match, by device id. `None` when there
/// are not enough.
#[must_use]
pub fn pick_gpus(machine: &Machine, free: &[String], request: &GpuRequest) -> Option<Vec<String>> {
    let count = usize::try_from(request.count).ok()?;
    let mut chosen: Vec<String> = free
        .iter()
        .filter(|id| {
            machine
                .gpus
                .iter()
                .any(|gpu| &gpu.id == *id && gpu_matches(gpu, request))
        })
        .take(count)
        .cloned()
        .collect();
    chosen.sort();
    (chosen.len() == count).then_some(chosen)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::machine::{
        Allocatable, Arch, Origin, Os, Registration, RunnerKind, Sample, Usage,
    };
    use crate::pool::task::TaskId;

    fn machine(id: u64, group: Option<&str>) -> Machine {
        let mut registration = Registration::new(
            &format!("m{id}"),
            &format!("identity-machine-{id:04}"),
            Arch::Amd64,
            Os::Linux,
            4,
            8000,
            vec![RunnerKind::Process],
        );
        registration.disk_bytes = 100;
        registration.storage_group = group.map(str::to_string);
        registration.gpus = vec![
            Gpu {
                id: "1".into(),
                name: "g".into(),
                vendor: Some("Example".into()),
                memory_bytes: Some(8),
            },
            Gpu {
                id: "0".into(),
                name: "g".into(),
                vendor: Some("example".into()),
                memory_bytes: Some(16),
            },
        ];
        registration.allocatable = Some(Allocatable {
            cpu_millis: 4000,
            memory_bytes: 8000,
            disk_bytes: 100,
            max_tasks: 3,
        });
        Machine::new(MachineId(id), registration, Origin::Agent, 0)
    }

    fn sampled(machine: Machine, cpu: u64, memory: u64, disk: u64, usage: Vec<Usage>) -> Machine {
        machine
            .with_sample(
                Sample {
                    seq: machine.sample.as_ref().map_or(1, |s| s.seq + 1),
                    received_unix: 0,
                    cpu_free_millis: cpu,
                    memory_free_bytes: memory,
                    disk_free_bytes: disk,
                    interfaces: Vec::new(),
                    battery: None,
                    usage,
                },
                10,
            )
            .unwrap()
    }

    fn holding(machine: u64, task: u64, cpu: u64, memory: u64, disk: u64) -> Holding {
        Holding {
            machine: MachineId(machine),
            attempt: AttemptKey {
                task: TaskId(task),
                generation: 1,
            },
            commitment: Commitment {
                cpu_millis: cpu,
                memory_bytes: memory,
                disk_bytes: disk,
                gpus: Vec::new(),
            },
        }
    }

    #[test]
    fn nothing_is_free_without_a_sample() {
        let machine = machine(1, None);
        let free = availability(&machine, &[], &[]);
        assert_eq!(free.cpu_millis, 0);
        assert_eq!(free.memory_bytes, 0);
        assert_eq!(free.tasks, 3);
        assert_eq!(free.free_gpus, vec!["0", "1"]);
    }

    #[test]
    fn the_formula_takes_the_smaller_of_commitments_and_observation() {
        // Nothing held: limited by what the machine sees free.
        let idle = sampled(machine(1, None), 3000, 5000, 100, vec![]);
        let free = availability(&idle, &[], &[]);
        assert_eq!((free.cpu_millis, free.memory_bytes), (3000, 5000));

        // A reserved attempt (not running, so no observed use) counts in
        // full on both sides.
        let held = [holding(1, 1, 1000, 2000, 0)];
        let free = availability(&idle, &[], &held);
        assert_eq!(free.cpu_millis, 2000, "min(4000-1000, 3000-1000)");
        assert_eq!(free.memory_bytes, 3000, "min(8000-2000, 5000-2000)");
        assert_eq!(free.tasks, 2);

        // Once it runs and uses part of it, only the rest is pending.
        let key = held[0].attempt;
        let running = sampled(
            idle,
            2600,
            4500,
            100,
            vec![Usage {
                attempt: key,
                cpu_millis: 400,
                memory_bytes: 500,
                disk_bytes: 0,
            }],
        );
        let free = availability(&running, &[], &held);
        assert_eq!(free.cpu_millis, 2000, "min(3000, 2600-600)");
        assert_eq!(free.memory_bytes, 3000, "min(6000, 4500-1500)");

        // Using more than it asked for leaves nothing pending, never less
        // than nothing.
        let greedy = sampled(
            running,
            100,
            100,
            100,
            vec![Usage {
                attempt: key,
                cpu_millis: 3900,
                memory_bytes: 7900,
                disk_bytes: 0,
            }],
        );
        let free = availability(&greedy, &[], &held);
        assert_eq!((free.cpu_millis, free.memory_bytes), (100, 100));

        // Committing more than allocatable gives zero, not an underflow.
        let over = [holding(1, 2, 9000, 9000, 0)];
        let free = availability(&greedy, &[], &over);
        assert_eq!((free.cpu_millis, free.memory_bytes), (0, 0));
    }

    #[test]
    fn a_commitment_lasts_until_the_attempt_is_final_not_until_the_next_heartbeat() {
        let machine = sampled(machine(1, None), 4000, 8000, 100, vec![]);
        let held = [holding(1, 1, 3000, 1000, 0)];
        // A heartbeat that reports the machine idle does not free it.
        let after = sampled(machine, 4000, 8000, 100, vec![]);
        assert_eq!(availability(&after, &[], &held).cpu_millis, 1000);
    }

    #[test]
    fn a_shared_storage_group_is_not_double_counted() {
        let first = sampled(machine(1, Some("nas")), 4000, 8000, 100, vec![]);
        let second = sampled(machine(2, Some("nas")), 4000, 8000, 100, vec![]);
        let alone = sampled(machine(3, None), 4000, 8000, 100, vec![]);
        let pool = [first.clone(), second.clone(), alone.clone()];
        // 60 of the shared 100 are held through the first machine.
        let held = [holding(1, 1, 0, 0, 60)];
        assert_eq!(availability(&first, &pool, &held).disk_bytes, 40);
        assert_eq!(
            availability(&second, &pool, &held).disk_bytes,
            40,
            "the same space, seen from the other member"
        );
        assert_eq!(availability(&alone, &pool, &held).disk_bytes, 100);
        // Two members holding 40 each leave 20 for both.
        let both = [holding(1, 1, 0, 0, 40), holding(2, 2, 0, 0, 40)];
        assert_eq!(availability(&first, &pool, &both).disk_bytes, 20);
        assert_eq!(availability(&second, &pool, &both).disk_bytes, 20);
    }

    #[test]
    fn gpus_are_held_by_device_id() {
        let machine = sampled(machine(1, None), 4000, 8000, 100, vec![]);
        let mut held = holding(1, 1, 0, 0, 0);
        held.commitment.gpus = vec!["0".into()];
        let free = availability(&machine, &[], &[held]);
        assert_eq!(free.free_gpus, vec!["1"]);
        let one = GpuRequest {
            count: 1,
            vendor: Some("EXAMPLE".into()),
            min_memory_bytes: None,
        };
        assert_eq!(
            pick_gpus(&machine, &free.free_gpus, &one),
            Some(vec!["1".into()])
        );
        let big = GpuRequest {
            min_memory_bytes: Some(16),
            ..one.clone()
        };
        assert_eq!(
            pick_gpus(&machine, &free.free_gpus, &big),
            None,
            "device 0 is held"
        );
        let two = GpuRequest { count: 2, ..one };
        assert_eq!(pick_gpus(&machine, &free.free_gpus, &two), None);
        let all = availability(&machine, &[], &[]);
        assert_eq!(
            pick_gpus(&machine, &all.free_gpus, &two),
            Some(vec!["0".into(), "1".into()])
        );
    }
}
