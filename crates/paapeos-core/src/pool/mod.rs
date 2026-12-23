//! The machine pool: machines that offer capacity, tasks that say what
//! they need, the attempts that run them, and the scheduler that places
//! them. Pure: no I/O and no clock; every function takes `now`.
//!
//! - [`Machine`]: what joined the pool, what it offers ([`Allocatable`]),
//!   how busy it is ([`Sample`]), whether the server hears from it
//!   ([`Connectivity`]) and whether an operator drains it.
//! - [`Task`]: what was asked ([`TaskRequest`]: a [`TaskSpec`], its
//!   [`Input`]s and [`Requirements`]), and where it stands
//!   ([`TaskState`]).
//! - [`Attempt`]: one try at a task on one machine, with its generation,
//!   its lease and its [`Commitment`] of the machine's capacity.
//! - [`schedule`] and [`plan`]: the scheduler. [`availability`]: the
//!   capacity accounting it relies on.
//! - [`lifecycle`]: how tasks and attempts move from state to state.
//! - [`PoolSettings`] and [`Profile`]: the operator's policy.
//!
//! The decisions behind it are in ADR 9 (pool, tasks and scheduler) and
//! ADR 10 (the agent's protocol and threat model), in `docs/adr/`.
//!
//! # Examples
//!
//! A task placed on the only machine that fits it:
//!
//! ```
//! use paapeos_core::pool::*;
//!
//! let now = 1_000;
//! let timing = Timing::default();
//! let mut arm = Registration::new("pi", "identity-of-the-pi-0001", Arch::Arm64, Os::Linux, 4, 4 << 30, vec![RunnerKind::Process]);
//! arm.labels.insert("self.tool.cargo".into(), "1.100".into());
//! let amd = Registration::new("desk", "identity-of-the-desk-01", Arch::Amd64, Os::Linux, 8, 16 << 30, vec![RunnerKind::Process]);
//! let sample = |seq| Sample { seq, cpu_free_millis: 4000, memory_free_bytes: 4 << 30, ..Sample::default() };
//! let machines = vec![
//!     Machine::new(MachineId(1), arm, Origin::Agent, now).with_sample(sample(1), now).unwrap(),
//!     Machine::new(MachineId(2), amd, Origin::Agent, now).with_sample(sample(1), now).unwrap(),
//! ];
//!
//! let mut request = TaskRequest::new("build", "build", "builds", TaskSpec::Process(ProcessSpec::new("cargo")));
//! request.requirements.labels.insert("self.tool.cargo".into(), "1.100".into());
//! let task = Task::new(TaskId(1), request.clone(), request.requirements, "operator", now);
//!
//! let power = PowerSettings::default();
//! let view = PoolView { machines: &machines, holdings: &[], now, timing: &timing, power: &power, reconciled_since: 0 };
//! match schedule(&task, &view) {
//!     Decision::Place(placement) => assert_eq!(placement.machine, MachineId(1)),
//!     Decision::Wait(why) => panic!("{}", why.summary()),
//! }
//! ```

mod artifact;
mod attempt;
mod bundle;
mod capacity;
mod install;
pub mod lifecycle;
mod machine;
mod maintenance;
mod policy;
mod records;
mod schedule;
mod task;
#[cfg(test)]
pub(crate) mod testing;
mod timing;
mod upgrade;
mod validate;

pub use artifact::{
    valid_artifact_name, valid_sha256, ArtifactError, ArtifactInfo, ArtifactStore, ARTIFACTS_MAX,
    ARTIFACT_NAME_MAX, ARTIFACT_PIECE_MAX_BYTES, TASK_ARTIFACT_DEFAULT_BYTES,
};
pub use attempt::{
    Attempt, AttemptKey, AttemptRef, AttemptState, Commitment, Outcome, RefusalKind,
};
pub use bundle::{
    BundleError, BundleInfo, BundleStore, BUNDLES_DEFAULT_TOTAL_BYTES, BUNDLE_DEFAULT_BYTES,
    BUNDLE_DEFAULT_DAYS, BUNDLE_PIECE_MAX_BYTES,
};
pub use capacity::{availability, gpu_matches, pick_gpus, Availability, Holding, Resource};
pub use install::{
    parse_sums, valid_version, CheckedRelease, FileSum, InstallSettings, ReleaseError, Releases,
};
pub use lifecycle::{AgentLease, Contact, NotCurrent, Start, TransitionError};
pub use machine::{
    physical_identity, validate_packages, Allocatable, Arch, ArchError, Connectivity, Enforcement,
    Gpu, InterfaceAddress, Limit, Machine, MachineId, Origin, Os, OsError, Platform, Power,
    Registration, Resting, Runner, RunnerKind, Sample, StaleSample, Usage,
};
pub use maintenance::{MaintenanceReport, MaintenanceState};
pub use policy::{
    OnBattery, PhoneUse, PolicyError, PoolSettings, PowerScope, PowerSettings, Profile,
};
pub use records::{
    redact, Changes, Enrolment, EnrolmentError, Join, Joined, LogChunk, LogCursor, LogStream,
    SecretHash, SecretHashError, StoreError, StoreResult, Submission, Submitted, TaskQuery, Write,
};
pub use schedule::{
    effective_level, plan, queue_order, runner_for, schedule, Decision, Placement, Plan, PoolView,
    Reason, Score, Unschedulable, Verdict, GPU_PENALTY,
};
pub use task::{
    steers_program, ContainerSpec, Digest, EnvVar, GpuRequest, Input, InputMismatch, Isolation,
    MachineRefusal, NetworkAccess, Priority, ProcessSpec, Requirements, RetryPolicy, Task, TaskId,
    TaskRequest, TaskSpec, TaskState, VmSpec, REDACTED,
};
pub use timing::{Timing, TimingError};
pub use upgrade::{UpgradeMode, UpgradeSettings};
pub use validate::{
    is_self_label, limits, validate_labels, validate_name, validate_operator_labels,
    validate_self_labels, ValidationError, CLUSTER_LABEL_PREFIX, SELF_LABEL_PREFIX,
};
