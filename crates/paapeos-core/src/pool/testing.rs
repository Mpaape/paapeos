//! Builders shared by the pool's tests.

use super::*;

/// Now, in the tests.
pub(crate) const NOW: u64 = 1_000_000;

/// A Linux amd64 machine with 4 processors, 8 GiB, 100 GiB of scratch, a
/// process runner that enforces nothing, four attempt slots, and no sample
/// yet (see [`online`]).
pub(crate) fn machine(id: u64) -> Machine {
    Machine::new(MachineId(id), registration(id), Origin::Agent, NOW - 100)
}

/// What [`machine`] registers with.
pub(crate) fn registration(id: u64) -> Registration {
    let mut registration = Registration::new(
        &format!("m{id}"),
        &format!("identity-machine-{id:06}"),
        Arch::Amd64,
        Os::Linux,
        4,
        8 << 30,
        vec![RunnerKind::Process],
    );
    registration.disk_bytes = 100 << 30;
    registration
}

/// `machine` with a fresh sample at `NOW` that shows it idle.
pub(crate) fn online(machine: Machine) -> Machine {
    let sample = Sample {
        seq: machine.sample.as_ref().map_or(1, |sample| sample.seq + 1),
        received_unix: NOW,
        cpu_free_millis: machine.allocatable.cpu_millis,
        memory_free_bytes: machine.allocatable.memory_bytes,
        disk_free_bytes: machine.allocatable.disk_bytes,
        usage: Vec::new(),
        interfaces: Vec::new(),
        power: None,
    };
    machine.with_sample(sample, NOW).unwrap()
}

/// `machine` with `count` GPUs of 16 GiB, ids `0`, `1`...
pub(crate) fn with_gpus(mut machine: Machine, count: usize) -> Machine {
    machine.gpus = (0..count)
        .map(|index| Gpu {
            id: index.to_string(),
            name: "Example GPU".into(),
            vendor: Some("example".into()),
            memory_bytes: Some(16 << 30),
        })
        .collect();
    machine
}

/// A queued process task asking for `cpu_millis` and `memory_bytes`.
pub(crate) fn task(id: u64, cpu_millis: u64, memory_bytes: u64) -> Task {
    let request = TaskRequest::new(
        &format!("t{id}"),
        "build",
        "builds",
        TaskSpec::Process(ProcessSpec::new("make")),
    );
    let requirements = Requirements {
        cpu_millis,
        memory_bytes,
        ..Requirements::default()
    };
    Task::new(TaskId(id), request, requirements, "operator", NOW)
}

/// The timing of the tests: the defaults.
pub(crate) fn timing() -> Timing {
    Timing::default()
}

/// The `[pool.power]` of the tests: the defaults.
fn rules() -> &'static PowerSettings {
    static RULES: std::sync::OnceLock<PowerSettings> = std::sync::OnceLock::new();
    RULES.get_or_init(PowerSettings::default)
}

/// A view of `machines` and `holdings` at `NOW`, reconciled since long ago.
pub(crate) fn view<'a>(
    machines: &'a [Machine],
    holdings: &'a [Holding],
    timing: &'a Timing,
) -> PoolView<'a> {
    PoolView {
        machines,
        holdings,
        now: NOW,
        timing,
        power: rules(),
        reconciled_since: 0,
    }
}

/// A deterministic pseudo-random sequence (a linear congruential
/// generator), so generated cases are the same on every run.
pub(crate) struct Cases(u64);

impl Cases {
    pub(crate) fn new(seed: u64) -> Cases {
        Cases(seed)
    }

    /// A number in `0..bound`.
    pub(crate) fn below(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % bound.max(1)
    }

    /// True about one time in `odds`.
    pub(crate) fn one_in(&mut self, odds: u64) -> bool {
        self.below(odds) == 0
    }
}
