//! Machines of the pool: what they are, what they offer and how they are
//! doing.

use super::task::{Task, TaskSpec};
use super::timing::Timing;
use super::validate::{
    limits, validate_name, validate_operator_labels, validate_range, validate_self_labels,
    validate_text, validate_word, ValidationError,
};
use super::AttemptKey;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A machine's number in the pool, given when it first joins and never
/// reused.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::MachineId;
///
/// let id: MachineId = "7".parse().unwrap();
/// assert_eq!(id, MachineId(7));
/// assert_eq!(id.to_string(), "7");
/// assert_eq!(serde_json::to_string(&id).unwrap(), "7");
/// ```
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    Default,
    schemars::JsonSchema,
)]
#[serde(transparent)]
pub struct MachineId(pub u64);

impl std::fmt::Display for MachineId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::str::FromStr for MachineId {
    type Err = std::num::ParseIntError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse().map(MachineId)
    }
}

/// A processor architecture.
///
/// Read from text in its usual spellings (`x86_64` and `amd64`, `aarch64`
/// and `arm64`...); written in the one spelling of [`Arch::slug`].
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::Arch;
///
/// assert_eq!("x86_64".parse::<Arch>(), Ok(Arch::Amd64));
/// assert_eq!("aarch64".parse::<Arch>(), Ok(Arch::Arm64));
/// assert_eq!(Arch::Arm64.to_string(), "arm64");
/// assert!("mips".parse::<Arch>().is_err());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Arch {
    /// 64-bit x86 (`x86_64`).
    Amd64,
    /// 64-bit ARM (`aarch64`).
    Arm64,
    /// 32-bit ARM.
    Arm,
    /// 32-bit x86.
    X86,
    /// 64-bit RISC-V.
    Riscv64,
    /// 64-bit POWER, little-endian.
    Ppc64le,
    /// 64-bit IBM Z.
    S390x,
    /// 64-bit `LoongArch`.
    Loongarch64,
    /// An architecture this build does not know, sent by a newer agent or
    /// server. It is never parsed from text, a registration that announces
    /// it is refused, and the scheduler never matches it.
    #[serde(other)]
    Unknown,
}

impl Arch {
    /// Every known architecture, in a stable order.
    pub const ALL: [Arch; 8] = [
        Arch::Amd64,
        Arch::Arm64,
        Arch::Arm,
        Arch::X86,
        Arch::Riscv64,
        Arch::Ppc64le,
        Arch::S390x,
        Arch::Loongarch64,
    ];

    /// The architecture's name in the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Arch::Amd64 => "amd64",
            Arch::Arm64 => "arm64",
            Arch::Arm => "arm",
            Arch::X86 => "x86",
            Arch::Riscv64 => "riscv64",
            Arch::Ppc64le => "ppc64le",
            Arch::S390x => "s390x",
            Arch::Loongarch64 => "loongarch64",
            Arch::Unknown => "unknown",
        }
    }

    /// The architecture this program was built for, [`Arch::Unknown`] for
    /// one this build does not name.
    #[must_use]
    pub fn current() -> Arch {
        if cfg!(target_arch = "x86_64") {
            Arch::Amd64
        } else if cfg!(target_arch = "aarch64") {
            Arch::Arm64
        } else if cfg!(target_arch = "arm") {
            Arch::Arm
        } else if cfg!(target_arch = "x86") {
            Arch::X86
        } else if cfg!(target_arch = "riscv64") {
            Arch::Riscv64
        } else if cfg!(all(target_arch = "powerpc64", target_endian = "little")) {
            Arch::Ppc64le
        } else if cfg!(target_arch = "s390x") {
            Arch::S390x
        } else if cfg!(target_arch = "loongarch64") {
            Arch::Loongarch64
        } else {
            Arch::Unknown
        }
    }
}

impl std::fmt::Display for Arch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.slug())
    }
}

/// The text is not an architecture this build knows. Holds the text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("\"{0}\" is not a known processor architecture")]
pub struct ArchError(pub String);

impl std::str::FromStr for Arch {
    type Err = ArchError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Ok(match text.to_ascii_lowercase().as_str() {
            "amd64" | "x86_64" | "x64" => Arch::Amd64,
            "arm64" | "aarch64" => Arch::Arm64,
            "arm" | "armv7" | "armv7l" | "armhf" => Arch::Arm,
            "x86" | "386" | "i386" | "i686" => Arch::X86,
            "riscv64" => Arch::Riscv64,
            "ppc64le" | "powerpc64le" => Arch::Ppc64le,
            "s390x" => Arch::S390x,
            "loongarch64" | "loong64" => Arch::Loongarch64,
            _ => return Err(ArchError(text.to_string())),
        })
    }
}

/// An operating system family.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::Os;
///
/// assert_eq!("darwin".parse::<Os>(), Ok(Os::Macos));
/// assert_eq!(Os::Windows.to_string(), "windows");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Os {
    /// Linux, any distribution.
    Linux,
    /// macOS.
    Macos,
    /// Windows.
    Windows,
    /// FreeBSD.
    Freebsd,
    /// Android: programs of its own, not Linux's, and always a phone
    /// ([`Registration::is_phone`]).
    Android,
    /// A system this build does not know, sent by a newer agent or server.
    /// Never parsed from text, refused in a registration, and never matched
    /// by the scheduler.
    #[serde(other)]
    Unknown,
}

impl Os {
    /// Every known system, in a stable order.
    pub const ALL: [Os; 5] = [Os::Linux, Os::Macos, Os::Windows, Os::Freebsd, Os::Android];

    /// The system's name in the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Os::Linux => "linux",
            Os::Macos => "macos",
            Os::Windows => "windows",
            Os::Freebsd => "freebsd",
            Os::Android => "android",
            Os::Unknown => "unknown",
        }
    }

    /// The system this program was built for, [`Os::Unknown`] for one this
    /// build does not name.
    #[must_use]
    pub fn current() -> Os {
        if cfg!(target_os = "linux") {
            Os::Linux
        } else if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "freebsd") {
            Os::Freebsd
        } else if cfg!(target_os = "android") {
            Os::Android
        } else {
            Os::Unknown
        }
    }
}

impl std::fmt::Display for Os {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.slug())
    }
}

/// The text is not an operating system this build knows. Holds the text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("\"{0}\" is not a known operating system")]
pub struct OsError(pub String);

impl std::str::FromStr for Os {
    type Err = OsError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Ok(match text.to_ascii_lowercase().as_str() {
            "linux" => Os::Linux,
            "macos" | "darwin" | "osx" => Os::Macos,
            "windows" => Os::Windows,
            "freebsd" => Os::Freebsd,
            "android" => Os::Android,
            _ => return Err(OsError(text.to_string())),
        })
    }
}

/// A GPU of a machine, as the machine describes it.
///
/// A GPU is reserved for one attempt at a time **by its device id**, never
/// as a count: two attempts never share a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gpu {
    /// The device's id on its machine, as the driver names it (an index
    /// such as `0`, or a stable id such as `GPU-1b2c...`). Unique on the
    /// machine; what an attempt is given to use.
    pub id: String,
    /// Its model, in the words of the driver.
    pub name: String,
    /// Who made it, in the words of the driver, when known. Compared
    /// without regard to case.
    #[serde(default)]
    pub vendor: Option<String>,
    /// Its own memory, when known.
    #[serde(default)]
    pub memory_bytes: Option<u64>,
}

/// How a machine runs the tasks placed on it.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::{ContainerSpec, ProcessSpec, RunnerKind, TaskSpec, VmSpec};
///
/// let build = TaskSpec::Process(ProcessSpec::new("cargo"));
/// let web = TaskSpec::Container(ContainerSpec::new("registry.example.org/web:1"));
/// assert!(RunnerKind::Process.runs(&build) && !RunnerKind::Process.runs(&web));
/// assert!(RunnerKind::Container.runs(&web) && RunnerKind::Cluster.runs(&web));
/// let image = format!("sha256:{}", "a".repeat(64)).parse().unwrap();
/// let vm = TaskSpec::VirtualMachine(VmSpec::new(image, "make"));
/// assert!(RunnerKind::VirtualMachine.runs(&vm) && !RunnerKind::Process.runs(&vm));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RunnerKind {
    /// The agent on the machine starts a process of the machine's system.
    Process,
    /// The agent on the machine starts a container with a container engine
    /// installed there.
    Container,
    /// The server starts a container on a node of a container cluster,
    /// through a [`TaskRunner`](crate::ports::TaskRunner) adapter; the
    /// machine is the node.
    Cluster,
    /// The agent on the machine starts a virtual machine for the task, and
    /// throws it away afterwards.
    #[serde(rename = "vm")]
    VirtualMachine,
    /// A runner this build does not know, sent by a newer agent or server.
    /// It runs nothing, and a registration that announces it is refused.
    #[serde(other)]
    Unknown,
}

impl RunnerKind {
    /// Every known runner, in a stable order.
    pub const ALL: [RunnerKind; 4] = [
        RunnerKind::Process,
        RunnerKind::Container,
        RunnerKind::Cluster,
        RunnerKind::VirtualMachine,
    ];

    /// The runner's name in the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            RunnerKind::Process => "process",
            RunnerKind::Container => "container",
            RunnerKind::Cluster => "cluster",
            RunnerKind::VirtualMachine => "vm",
            RunnerKind::Unknown => "unknown",
        }
    }

    /// Whether this runner can carry out `spec`.
    #[must_use]
    pub fn runs(self, spec: &TaskSpec) -> bool {
        matches!(
            (self, spec),
            (RunnerKind::Process, TaskSpec::Process(_))
                | (RunnerKind::VirtualMachine, TaskSpec::VirtualMachine(_))
                | (
                    RunnerKind::Container | RunnerKind::Cluster,
                    TaskSpec::Container(_)
                )
        )
    }

    /// Whether this runner can carry out `task`: its spec, and its inputs.
    /// The cluster runner fetches no inputs (a Job only gets its image)
    /// and collects no artifacts, so it takes only a task without either.
    /// The virtual machine runner hands no GPU over, so it takes only a task
    /// that needs none.
    #[must_use]
    pub fn takes(self, task: &Task) -> bool {
        self.runs(&task.spec)
            && match self {
                RunnerKind::Cluster => task.inputs.is_empty() && task.artifacts.is_none(),
                RunnerKind::VirtualMachine => task.requirements.gpu_count() == 0,
                _ => true,
            }
    }
}

impl std::fmt::Display for RunnerKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.slug())
    }
}

/// A limit an executor can put on what a task uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Limit {
    /// Processor time.
    Cpu,
    /// Memory.
    Memory,
    /// Scratch disk space.
    Disk,
    /// Wall-clock time.
    Time,
    /// No network access.
    Network,
    /// A limit this build does not know, sent by a newer peer.
    #[serde(other)]
    Unknown,
}

impl Limit {
    /// The limit's name in the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Limit::Cpu => "cpu",
            Limit::Memory => "memory",
            Limit::Disk => "disk",
            Limit::Time => "time",
            Limit::Network => "network",
            Limit::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for Limit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.slug())
    }
}

/// Which limits an executor enforces, or a task needs enforced.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::{Enforcement, Limit};
///
/// let process = Enforcement { time: true, ..Enforcement::default() };
/// let wanted = Enforcement { cpu: true, memory: true, time: true, ..Enforcement::default() };
/// assert_eq!(process.missing(&wanted), vec![Limit::Cpu, Limit::Memory]);
/// assert!(Enforcement::all().missing(&wanted).is_empty());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Enforcement {
    /// Processor time.
    pub cpu: bool,
    /// Memory.
    pub memory: bool,
    /// Scratch disk space.
    pub disk: bool,
    /// Wall-clock time.
    pub time: bool,
    /// No network access.
    pub network: bool,
}

impl Enforcement {
    /// Every limit.
    #[must_use]
    pub fn all() -> Enforcement {
        Enforcement {
            cpu: true,
            memory: true,
            disk: true,
            time: true,
            network: true,
        }
    }

    /// The limits in `wanted` that this does not enforce, in a stable order.
    #[must_use]
    pub fn missing(&self, wanted: &Enforcement) -> Vec<Limit> {
        [
            (wanted.cpu && !self.cpu, Limit::Cpu),
            (wanted.memory && !self.memory, Limit::Memory),
            (wanted.disk && !self.disk, Limit::Disk),
            (wanted.time && !self.time, Limit::Time),
            (wanted.network && !self.network, Limit::Network),
        ]
        .into_iter()
        .filter_map(|(missing, limit)| missing.then_some(limit))
        .collect()
    }
}

/// One way a machine runs tasks, and the limits it can enforce that way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Runner {
    /// How it runs tasks.
    pub kind: RunnerKind,
    /// What it can limit. A task with `isolation = "required"` is only
    /// placed on a runner that enforces every limit the task asks for.
    #[serde(default)]
    pub enforces: Enforcement,
    /// The system and architecture its tasks run on when they are not the
    /// machine's own: a container engine on macOS or Windows runs Linux
    /// containers in a virtual machine. `None`: the machine's. A task's
    /// `os` and `arch` are compared with the platform of the runner that
    /// would run it ([`Machine::platform_of`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<Platform>,
}

/// A system and a processor architecture: what a runner's tasks run on.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::{Arch, Os, Platform};
///
/// assert_eq!(
///     Platform::parse("linux/aarch64"),
///     Some(Platform { os: Os::Linux, arch: Arch::Arm64 })
/// );
/// assert_eq!(Platform::parse("plan9/amd64"), None);
/// assert_eq!(Platform { os: Os::Linux, arch: Arch::Amd64 }.to_string(), "linux/amd64");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Platform {
    /// The system.
    pub os: Os,
    /// The processor architecture.
    pub arch: Arch,
}

impl Platform {
    /// `<os>/<arch>` as container engines write it (`linux/amd64`,
    /// `linux/x86_64`, `windows/amd64`); `None` for a system or an
    /// architecture this build does not know.
    #[must_use]
    pub fn parse(text: &str) -> Option<Platform> {
        let (os, arch) = text.trim().split_once('/')?;
        Some(Platform {
            os: os.trim().parse().ok()?,
            arch: arch.trim().parse().ok()?,
        })
    }
}

impl std::fmt::Display for Platform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.os, self.arch)
    }
}

/// How a machine came into the pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Origin {
    /// It runs the agent, which joined with an enrolment token.
    Agent,
    /// It is a node of a container cluster that a
    /// [`TaskRunner`](crate::ports::TaskRunner) adapter reports; the server
    /// runs its tasks through that adapter.
    Cluster,
    /// An origin this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl Origin {
    /// The origin's name in the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Origin::Agent => "agent",
            Origin::Cluster => "cluster",
            Origin::Unknown => "unknown",
        }
    }
}

/// Whether the server hears from a machine, separate from whether an
/// operator drains it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Connectivity {
    /// It reported a fresh sample of its load.
    Online,
    /// It still reports, but its last sample of load is too old to place
    /// work on; it takes nothing new.
    Stale,
    /// It stopped reporting.
    Offline,
    /// A state this build does not know, sent by a newer server. A machine
    /// in it takes nothing.
    #[serde(other)]
    Unknown,
}

impl Connectivity {
    /// The state's name in the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Connectivity::Online => "online",
            Connectivity::Stale => "stale",
            Connectivity::Offline => "offline",
            Connectivity::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for Connectivity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.slug())
    }
}

/// What a machine offers to the pool: at most this much of it is committed
/// to attempts at once. It may be less than the whole machine, to leave room
/// for what else runs there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Allocatable {
    /// Processor time, in thousandths of a processor (`1000` is one).
    pub cpu_millis: u64,
    /// Memory.
    pub memory_bytes: u64,
    /// Scratch disk space for the attempts' working directories.
    pub disk_bytes: u64,
    /// Most attempts at once.
    pub max_tasks: u32,
}

/// What one attempt uses, as the machine measured it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Usage {
    /// The attempt.
    pub attempt: AttemptKey,
    /// Processor time in use, in thousandths of a processor.
    pub cpu_millis: u64,
    /// Memory in use.
    pub memory_bytes: u64,
    /// Scratch disk in use.
    pub disk_bytes: u64,
}

/// One locally assigned interface address, without hardware identifiers.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InterfaceAddress {
    /// Operating system's interface name.
    pub name: String,
    /// Assigned unicast address.
    pub address: std::net::IpAddr,
    /// Number of network bits.
    pub prefix: u8,
}

impl InterfaceAddress {
    /// Bound the size of a machine's self-report.
    pub const LIMIT: usize = 64;

    /// Accept only meaningful names, addresses and masks.
    #[must_use]
    pub fn valid(&self) -> bool {
        !self.name.trim().is_empty()
            && self.name.len() <= 128
            && !self.name.chars().any(char::is_control)
            && !self.address.is_loopback()
            && !self.address.is_multicast()
            && !self.address.is_unspecified()
            && match self.address {
                std::net::IpAddr::V4(ip) => {
                    self.prefix <= 32 && !ip.is_link_local() && !ip.is_broadcast()
                }
                std::net::IpAddr::V6(ip) => self.prefix <= 128 && !ip.is_unicast_link_local(),
            }
    }
}

/// What a machine says of its power and its heat, as it measured them. An
/// agent sends it for a machine with a battery; whatever the system does not
/// say is left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct Power {
    /// Charge left, 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_percent: Option<u8>,
    /// Whether it is on external power: charging, or full and plugged in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charging: Option<bool>,
    /// The battery's temperature, in thousandths of a degree Celsius.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_millicelsius: Option<i32>,
    /// Whether the system slowed its processors down because of the heat.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub throttled: bool,
}

impl Power {
    /// Whether the report is one a machine can give: a charge of at most
    /// 100 and a temperature between -50 °C and 200 °C.
    #[must_use]
    pub fn valid(&self) -> bool {
        self.battery_percent.is_none_or(|percent| percent <= 100)
            && self
                .temperature_millicelsius
                .is_none_or(|t| (-50_000..=200_000).contains(&t))
    }

    /// A temperature in whole degrees Celsius, as a person reads it.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::pool::Power;
    ///
    /// assert_eq!(Power::celsius(30_600), 31);
    /// ```
    #[must_use]
    pub fn celsius(millicelsius: i32) -> i32 {
        millicelsius.saturating_add(500).div_euclid(1000)
    }
}

/// The limits of `[pool.power]` a machine went past and has not come back
/// from by the margin, so that one near a limit does not flap
/// ([`PowerSettings::resting`](super::PowerSettings::resting)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Resting {
    /// Too hot, and not cool enough again.
    pub hot: bool,
    /// Too low on charge, and not charged enough again.
    pub low: bool,
}

/// How busy a machine is, as it measured itself.
///
/// Samples are numbered by the machine, one higher each time; the server
/// keeps the newest and ignores one that is not newer than what it has
/// ([`Machine::with_sample`]). Freshness is judged by when the server
/// received it, never by the machine's clock.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct Sample {
    /// The machine's sequence number for this sample, increasing.
    pub seq: u64,
    /// When the server received it, in seconds since 1970 (UTC).
    pub received_unix: u64,
    /// Processor time not in use, in thousandths of a processor.
    pub cpu_free_millis: u64,
    /// Memory that can be used without swapping.
    pub memory_free_bytes: u64,
    /// Free space where scratch directories live.
    pub disk_free_bytes: u64,
    /// What each running attempt uses.
    #[serde(default)]
    pub usage: Vec<Usage>,
    /// Optional for agents predating the infrastructure map.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub interfaces: Vec<InterfaceAddress>,
    /// Its power and heat; `None` for a machine without a battery, and
    /// from agents that do not report it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power: Option<Power>,
}

/// What a machine announces when it joins or when its agent starts: what it
/// is and what it offers.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::{Arch, Os, Registration, RunnerKind};
///
/// let laptop = Registration::new(
///     "laptop",
///     "0123456789abcdef0123",
///     Arch::Arm64,
///     Os::Macos,
///     8,
///     16 << 30,
///     vec![RunnerKind::Process],
/// );
/// assert!(laptop.validate().is_ok());
/// // Without an allocatable of its own, it offers all of itself.
/// assert_eq!(laptop.allocatable().cpu_millis, 8000);
/// assert_eq!(laptop.allocatable().max_tasks, 8);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registration {
    /// Its name, unique in the pool: see [`validate_name`].
    pub name: String,
    /// Its physical identity: a stable id of the hardware or the system
    /// installation, derived by the agent (for example a hash of the
    /// system's machine id). One machine per identity: a second enrolment
    /// with the same identity replaces the first.
    pub identity: String,
    /// Its processor architecture.
    pub arch: Arch,
    /// Its operating system.
    pub os: Os,
    /// The system's version, in its own words.
    #[serde(default)]
    pub os_version: Option<String>,
    /// Logical processors.
    pub cpu_cores: u32,
    /// Total memory.
    pub memory_bytes: u64,
    /// Total space where scratch directories live.
    #[serde(default)]
    pub disk_bytes: u64,
    /// Its GPUs.
    #[serde(default)]
    pub gpus: Vec<Gpu>,
    /// Labels it announces about itself, all under `self.` (see
    /// [`SELF_LABEL_PREFIX`](super::SELF_LABEL_PREFIX)), such as
    /// `self.tool.cargo = "1.100"`. Not trusted for policy.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// How it can run tasks. At least one, each kind once.
    pub runners: Vec<Runner>,
    /// What it offers; the whole machine and one attempt per processor when
    /// not given.
    #[serde(default)]
    pub allocatable: Option<Allocatable>,
    /// The group of machines whose scratch space is the same storage, so
    /// its free space is counted once for all of them.
    #[serde(default)]
    pub storage_group: Option<String>,
    /// The version of the agent that sent it.
    #[serde(default)]
    pub agent_version: Option<String>,
    /// Whether it is a phone, as its agent was told: `[pool.power]` rules
    /// it, and only profiles that allow phones give it work.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub phone: bool,
    /// The system's packages, as the agent read them from the package
    /// database when it started, for updates (ADR 34); later reports come
    /// with heartbeats. `None` from an older agent, or a system whose
    /// database it does not read. The server keeps it apart from the machine's record (see
    /// `Pool::with_package_reports`), never in it: a machine's record is
    /// written on every heartbeat and listed by the API.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packages: Option<crate::updates::packages::PackageReport>,
}

/// Checks a package report an agent sent, with its registration or a
/// heartbeat: bounded, plain text.
///
/// # Errors
///
/// Too many packages, or a text that is too long or not plain.
pub fn validate_packages(
    report: &crate::updates::packages::PackageReport,
) -> Result<(), ValidationError> {
    use crate::updates::packages::{FIELD_MAX, MAX_PACKAGES};
    if report.packages.len() > MAX_PACKAGES || report.pending.len() > MAX_PACKAGES {
        return Err(ValidationError::TooMany {
            field: "packages".into(),
            max: MAX_PACKAGES,
        });
    }
    let texts = [
        &report.os.id,
        &report.os.version_id,
        &report.os.pretty,
        &report.format,
    ]
    .into_iter()
    .chain(
        report
            .packages
            .iter()
            .flat_map(|p| [&p.name, &p.version].into_iter().chain(p.source.as_ref())),
    )
    .chain(
        report
            .pending
            .iter()
            .flat_map(|p| [&p.name, &p.installed, &p.candidate]),
    )
    .chain(report.unread.as_ref());
    for text in texts {
        validate_text("packages", text, FIELD_MAX)?;
    }
    Ok(())
}

impl Registration {
    /// A registration with no disk, GPU, label, allocatable, storage group
    /// or versions, whose runners enforce no limit.
    #[must_use]
    pub fn new(
        name: &str,
        identity: &str,
        arch: Arch,
        os: Os,
        cpu_cores: u32,
        memory_bytes: u64,
        runners: Vec<RunnerKind>,
    ) -> Registration {
        Registration {
            name: name.to_string(),
            identity: identity.to_string(),
            arch,
            os,
            os_version: None,
            cpu_cores,
            memory_bytes,
            disk_bytes: 0,
            gpus: Vec::new(),
            labels: BTreeMap::new(),
            runners: runners
                .into_iter()
                .map(|kind| Runner {
                    kind,
                    enforces: Enforcement::default(),
                    platform: None,
                })
                .collect(),
            allocatable: None,
            storage_group: None,
            agent_version: None,
            phone: false,
            packages: None,
        }
    }

    /// Whether the machine is a phone: its agent said so, or it runs
    /// Android.
    #[must_use]
    pub fn is_phone(&self) -> bool {
        self.phone || self.os == Os::Android
    }

    /// What the machine offers: its own [`Allocatable`], or all of its
    /// processors, memory and scratch space and one attempt per processor.
    #[must_use]
    pub fn allocatable(&self) -> Allocatable {
        self.allocatable.unwrap_or(Allocatable {
            cpu_millis: u64::from(self.cpu_cores) * 1000,
            memory_bytes: self.memory_bytes,
            disk_bytes: self.disk_bytes,
            max_tasks: self.cpu_cores.clamp(1, limits::TASKS_PER_MACHINE_MAX),
        })
    }

    /// Checks every rule: a valid name and identity; known architecture and
    /// system; 1 to [`limits::CPU_CORES_MAX`] processors; some memory; at
    /// most [`limits::GPUS_MAX`] GPUs with distinct valid ids; labels only
    /// under `self.`; one or more known runners, each kind once; an
    /// allocatable within the machine; short versions.
    ///
    /// # Errors
    ///
    /// The first [`ValidationError`] found.
    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_name("name", &self.name)?;
        validate_word(
            "identity",
            &self.identity,
            limits::IDENTITY_MIN,
            limits::IDENTITY_MAX,
        )?;
        if self.arch == Arch::Unknown {
            return Err(ValidationError::Unknown {
                field: "arch".into(),
            });
        }
        if self.os == Os::Unknown {
            return Err(ValidationError::Unknown { field: "os".into() });
        }
        if let Some(version) = &self.os_version {
            validate_text("os_version", version, limits::DESCRIPTION_MAX)?;
        }
        if let Some(version) = &self.agent_version {
            validate_text("agent_version", version, limits::DESCRIPTION_MAX)?;
        }
        if let Some(report) = &self.packages {
            validate_packages(report)?;
        }
        if let Some(group) = &self.storage_group {
            validate_name("storage_group", group)?;
        }
        validate_range(
            "cpu_cores",
            u64::from(self.cpu_cores),
            1,
            u64::from(limits::CPU_CORES_MAX),
        )?;
        validate_range("memory_bytes", self.memory_bytes, 1, u64::MAX)?;
        if self.gpus.len() > limits::GPUS_MAX {
            return Err(ValidationError::TooMany {
                field: "gpus".into(),
                max: limits::GPUS_MAX,
            });
        }
        for (index, gpu) in self.gpus.iter().enumerate() {
            validate_word(
                &format!("gpus[{index}].id"),
                &gpu.id,
                1,
                limits::DEVICE_ID_MAX,
            )?;
            if self.gpus[..index].iter().any(|other| other.id == gpu.id) {
                return Err(ValidationError::Rule {
                    field: format!("gpus[{index}].id"),
                    rule: format!("device \"{}\" is listed twice", gpu.id),
                });
            }
            if gpu.name.trim().is_empty() {
                return Err(ValidationError::Empty {
                    field: format!("gpus[{index}].name"),
                });
            }
            validate_text(
                &format!("gpus[{index}].name"),
                &gpu.name,
                limits::DESCRIPTION_MAX,
            )?;
            if let Some(vendor) = &gpu.vendor {
                validate_text(&format!("gpus[{index}].vendor"), vendor, limits::NAME_MAX)?;
            }
        }
        validate_self_labels("labels", &self.labels)?;
        if self.runners.is_empty() {
            return Err(ValidationError::Empty {
                field: "runners".into(),
            });
        }
        for (index, runner) in self.runners.iter().enumerate() {
            if runner.kind == RunnerKind::Unknown {
                return Err(ValidationError::Unknown {
                    field: format!("runners[{index}]"),
                });
            }
            if runner.platform.is_some_and(|platform| {
                platform.os == Os::Unknown || platform.arch == Arch::Unknown
            }) {
                return Err(ValidationError::Unknown {
                    field: format!("runners[{index}].platform"),
                });
            }
            if self.runners[..index]
                .iter()
                .any(|other| other.kind == runner.kind)
            {
                return Err(ValidationError::Rule {
                    field: "runners".into(),
                    rule: format!("{} is listed twice", runner.kind),
                });
            }
        }
        if let Some(allocatable) = &self.allocatable {
            validate_range(
                "allocatable.cpu_millis",
                allocatable.cpu_millis,
                1,
                u64::from(self.cpu_cores) * 1000,
            )?;
            validate_range(
                "allocatable.memory_bytes",
                allocatable.memory_bytes,
                1,
                self.memory_bytes,
            )?;
            validate_range(
                "allocatable.disk_bytes",
                allocatable.disk_bytes,
                0,
                self.disk_bytes,
            )?;
            validate_range(
                "allocatable.max_tasks",
                u64::from(allocatable.max_tasks),
                1,
                u64::from(limits::TASKS_PER_MACHINE_MAX),
            )?;
        }
        Ok(())
    }
}

/// The sample was not newer than the one the server keeps, and is ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("sample {received} is not newer than sample {kept}")]
pub struct StaleSample {
    /// The sequence number of the sample that came in.
    pub received: u64,
    /// The sequence number of the sample the server keeps.
    pub kept: u64,
}

/// A machine of the pool.
///
/// Its fields change through its methods, which keep the rules: samples
/// only move forward, a drain survives going offline and coming back, the
/// incarnation only grows, and labels under `self.` only come from the
/// machine. Every change gives a new [`Machine::version`], which the store
/// compares when it commits a reservation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Machine {
    /// Its number in the pool.
    pub id: MachineId,
    /// Its name, unique in the pool.
    pub name: String,
    /// Its physical identity; one machine per identity.
    pub identity: String,
    /// How it came into the pool.
    pub origin: Origin,
    /// Its processor architecture.
    pub arch: Arch,
    /// Its operating system.
    pub os: Os,
    /// The system's version, in its own words.
    pub os_version: Option<String>,
    /// Logical processors.
    pub cpu_cores: u32,
    /// Total memory.
    pub memory_bytes: u64,
    /// Total space where scratch directories live.
    pub disk_bytes: u64,
    /// Its GPUs.
    pub gpus: Vec<Gpu>,
    /// Its labels: the ones under `self.` it announced, and the others an
    /// operator assigned.
    pub labels: BTreeMap<String, String>,
    /// How it runs tasks.
    pub runners: Vec<Runner>,
    /// What it offers to the pool.
    pub allocatable: Allocatable,
    /// The group of machines that share its scratch storage.
    pub storage_group: Option<String>,
    /// Its newest sample of load; `None` before the first.
    pub sample: Option<Sample>,
    /// Whether an operator asked it to finish what it runs and take nothing
    /// new. Separate from [`Machine::connectivity`].
    pub drain: bool,
    /// Which start of its agent the server talks to. It grows on every
    /// start, and the server refuses whatever an older one sends.
    pub incarnation: u64,
    /// When it first joined, in seconds since 1970 (UTC).
    pub joined_unix: u64,
    /// When the server last heard from it, in seconds since 1970 (UTC).
    pub last_seen_unix: u64,
    /// The version of its agent, when it runs one.
    pub agent_version: Option<String>,
    /// Whether it is a phone ([`Registration::is_phone`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub phone: bool,
    /// The power limits it is still resting from.
    #[serde(default)]
    pub resting: Resting,
    /// The record's version, one higher on every change. A reservation is
    /// committed only if the machine is still at the version the scheduler
    /// saw.
    pub version: u64,
}

impl Machine {
    /// The machine `registration` describes, joined at `now` with the
    /// number `id`, at incarnation 1 and version 1. It has reported no load
    /// yet, so it is stale until its first sample. The registration should
    /// have been [validated](Registration::validate).
    #[must_use]
    pub fn new(id: MachineId, registration: Registration, origin: Origin, now: u64) -> Machine {
        let allocatable = registration.allocatable();
        let phone = registration.is_phone();
        Machine {
            id,
            name: registration.name,
            identity: registration.identity,
            origin,
            arch: registration.arch,
            os: registration.os,
            os_version: registration.os_version,
            cpu_cores: registration.cpu_cores,
            memory_bytes: registration.memory_bytes,
            disk_bytes: registration.disk_bytes,
            gpus: registration.gpus,
            labels: registration.labels,
            runners: registration.runners,
            allocatable,
            storage_group: registration.storage_group,
            sample: None,
            drain: false,
            incarnation: 1,
            joined_unix: now,
            last_seen_unix: now,
            agent_version: registration.agent_version,
            phone,
            resting: Resting::default(),
            version: 1,
        }
    }

    /// The power and heat of its newest sample.
    #[must_use]
    pub fn power(&self) -> Option<Power> {
        self.sample.as_ref().and_then(|sample| sample.power)
    }

    /// The operator's labels: every label not under `self.`.
    #[must_use]
    pub fn operator_labels(&self) -> BTreeMap<String, String> {
        self.labels
            .iter()
            .filter(|(key, _)| !super::is_self_label(key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    }

    fn bumped(mut self) -> Machine {
        self.version += 1;
        self
    }

    /// The machine at the next version and nothing else changed: what a
    /// reservation writes, so that two reservations made on the same view
    /// of the machine cannot both be committed.
    #[must_use]
    pub fn touched(&self) -> Machine {
        self.clone().bumped()
    }

    /// The machine after its agent started again at `now` and described it
    /// with `registration`: a new incarnation, new facts and `self.` labels,
    /// no sample yet. It keeps its number, name, operator labels, drain and
    /// join time.
    #[must_use]
    pub fn restarted(&self, registration: Registration, now: u64) -> Machine {
        let mut machine = Machine::new(self.id, registration, self.origin, self.joined_unix);
        machine.name.clone_from(&self.name);
        machine.labels.extend(self.operator_labels());
        machine.drain = self.drain;
        machine.incarnation = self.incarnation + 1;
        machine.last_seen_unix = now.max(self.last_seen_unix);
        machine.version = self.version;
        machine.bumped()
    }

    /// The machine after a second enrolment of the same physical identity
    /// at `now`: the same number (never a twin), a new incarnation, and the
    /// facts and name of `registration`. The operator's labels are cleared,
    /// because an identity is announced, not proven, and an enrolment token
    /// must not inherit the trust given to the machine it replaces; the
    /// drain is kept.
    #[must_use]
    pub fn reenrolled(&self, registration: Registration, now: u64) -> Machine {
        let mut machine = Machine::new(self.id, registration, self.origin, self.joined_unix);
        machine.drain = self.drain;
        machine.incarnation = self.incarnation + 1;
        machine.last_seen_unix = now.max(self.last_seen_unix);
        machine.version = self.version;
        machine.bumped()
    }

    /// The machine after the server heard from it at `now`, with `sample`
    /// when it sent one.
    ///
    /// # Errors
    ///
    /// [`StaleSample`] when `sample` is not newer than the one kept; the
    /// caller then keeps the machine as it was but for
    /// [`Machine::seen`].
    pub fn with_sample(&self, mut sample: Sample, now: u64) -> Result<Machine, StaleSample> {
        if let Some(kept) = &self.sample {
            if sample.seq <= kept.seq {
                return Err(StaleSample {
                    received: sample.seq,
                    kept: kept.seq,
                });
            }
        }
        sample.received_unix = now;
        let mut machine = self.seen(now);
        machine.sample = Some(sample);
        Ok(machine)
    }

    /// The machine after the server heard from it at `now`, without a new
    /// sample.
    #[must_use]
    pub fn seen(&self, now: u64) -> Machine {
        Machine {
            last_seen_unix: now.max(self.last_seen_unix),
            ..self.clone()
        }
        .bumped()
    }

    /// The machine with its drain set (`true`) or lifted (`false`).
    #[must_use]
    pub fn drained(&self, drain: bool) -> Machine {
        Machine {
            drain,
            ..self.clone()
        }
        .bumped()
    }

    /// The machine with the operator's labels replaced by `labels`; the
    /// ones under `self.` are kept.
    ///
    /// # Errors
    ///
    /// The [`ValidationError`] of a label that breaks a rule, including one
    /// under `self.`, which only the machine announces.
    pub fn with_operator_labels(
        &self,
        labels: BTreeMap<String, String>,
    ) -> Result<Machine, ValidationError> {
        validate_operator_labels("labels", &labels)?;
        let mut all: BTreeMap<String, String> = self
            .labels
            .iter()
            .filter(|(key, _)| super::is_self_label(key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        all.extend(labels);
        super::validate::validate_labels("labels", &all)?;
        Ok(Machine {
            labels: all,
            ..self.clone()
        }
        .bumped())
    }

    /// Whether the server hears from the machine at `now`: offline after
    /// [`Timing::offline_after_seconds`] without contact, stale when its
    /// newest sample is older than [`Timing::stale_after_seconds`] or there
    /// is none, online otherwise.
    #[must_use]
    pub fn connectivity(&self, now: u64, timing: &Timing) -> Connectivity {
        if now.saturating_sub(self.last_seen_unix) > timing.offline_after_seconds {
            return Connectivity::Offline;
        }
        match &self.sample {
            Some(sample)
                if now.saturating_sub(sample.received_unix) <= timing.stale_after_seconds =>
            {
                Connectivity::Online
            }
            _ => Connectivity::Stale,
        }
    }

    /// Whether the scheduler may place new attempts on it at `now`: online
    /// and not drained.
    #[must_use]
    pub fn takes_work(&self, now: u64, timing: &Timing) -> bool {
        !self.drain && self.connectivity(now, timing) == Connectivity::Online
    }

    /// The runner of `kind`, when the machine has one.
    #[must_use]
    pub fn runner(&self, kind: RunnerKind) -> Option<&Runner> {
        self.runners.iter().find(|runner| runner.kind == kind)
    }

    /// The system and architecture the tasks of `runner` run on: the
    /// runner's own platform, or else the machine's.
    #[must_use]
    pub fn platform_of(&self, runner: &Runner) -> Platform {
        runner.platform.unwrap_or(Platform {
            os: self.os,
            arch: self.arch,
        })
    }

    /// The name the audit log records for what this machine does:
    /// `machine:<name>`.
    #[must_use]
    pub fn actor(&self) -> String {
        format!("machine:{}", self.name)
    }
}

/// The physical identity of the host whose system id (the machine id of
/// its installation) is `source`: 64 hexadecimal digits. The agent derives
/// it on the host and the cluster runner from a node's status, with this
/// one function, so the same host is one machine whichever way it joins.
#[must_use]
pub fn physical_identity(source: &str) -> String {
    use sha2::{Digest as _, Sha256};
    use std::fmt::Write as _;
    let digest = Sha256::digest(format!("paapeos-agent machine identity\0{}", source.trim()));
    digest.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The identity is a contract between the agent and the cluster
    /// runner (and every pool that already holds identities): pinned.
    #[test]
    fn the_physical_identity_is_pinned() {
        let id = "0123456789abcdef0123456789abcdef";
        let expected = "fedfab65e58ebd9d86884519fb065d0625d08288528bfef1986f5325c058e8e4";
        assert_eq!(physical_identity(id), expected);
        assert_eq!(physical_identity(&format!(" {id}\n")), expected);
        assert_ne!(physical_identity("another"), expected);
    }

    pub(crate) fn registration() -> Registration {
        Registration::new(
            "node-1",
            "identity-node-1-0000",
            Arch::Amd64,
            Os::Linux,
            4,
            8 << 30,
            vec![RunnerKind::Process, RunnerKind::Container],
        )
    }

    fn timing() -> Timing {
        Timing::default()
    }

    fn sample(seq: u64) -> Sample {
        Sample {
            seq,
            cpu_free_millis: 1000,
            memory_free_bytes: 1 << 30,
            ..Sample::default()
        }
    }

    #[test]
    fn architectures_and_systems_read_their_usual_spellings() {
        for arch in Arch::ALL {
            assert_eq!(arch.slug().parse::<Arch>(), Ok(arch));
            let json = serde_json::to_string(&arch).unwrap();
            assert_eq!(json, format!("\"{}\"", arch.slug()));
            assert_eq!(serde_json::from_str::<Arch>(&json).unwrap(), arch);
        }
        for os in Os::ALL {
            assert_eq!(os.slug().parse::<Os>(), Ok(os));
        }
        assert_eq!("AMD64".parse::<Arch>(), Ok(Arch::Amd64));
        assert_eq!("armv7l".parse::<Arch>(), Ok(Arch::Arm));
        assert_eq!("i686".parse::<Arch>(), Ok(Arch::X86));
        assert!("unknown".parse::<Arch>().is_err());
        assert!("unknown".parse::<Os>().is_err());
        assert_ne!(Arch::current(), Arch::Unknown, "the test machine is known");
        assert_ne!(Os::current(), Os::Unknown, "the test machine is known");
    }

    #[test]
    fn a_machine_on_android_is_a_phone_whatever_its_agent_says() {
        let android = Registration {
            os: Os::Android,
            ..registration()
        };
        android.validate().unwrap();
        assert!(!android.phone && android.is_phone());
        assert!(Machine::new(MachineId(1), android, Origin::Agent, 1).phone);
        assert!(!registration().is_phone());
    }

    #[test]
    fn values_from_a_newer_peer_are_read_as_unknown() {
        let read = |word: &str| serde_json::Value::String(word.to_string());
        assert_eq!(
            serde_json::from_value::<Arch>(read("mips64")).unwrap(),
            Arch::Unknown
        );
        assert_eq!(
            serde_json::from_value::<Os>(read("haiku")).unwrap(),
            Os::Unknown
        );
        assert_eq!(
            serde_json::from_value::<RunnerKind>(read("unikernel")).unwrap(),
            RunnerKind::Unknown
        );
        assert_eq!(
            serde_json::from_value::<Origin>(read("cloud")).unwrap(),
            Origin::Unknown
        );
        assert_eq!(
            serde_json::from_value::<Connectivity>(read("asleep")).unwrap(),
            Connectivity::Unknown
        );
        assert_eq!(
            serde_json::from_value::<Limit>(read("io")).unwrap(),
            Limit::Unknown
        );
    }

    #[test]
    fn a_registration_is_checked() {
        assert!(registration().validate().is_ok());
        let gpu = |id: &str, name: &str| Gpu {
            id: id.into(),
            name: name.into(),
            vendor: None,
            memory_bytes: None,
        };
        let runner = |kind| Runner {
            kind,
            enforces: Enforcement::default(),
            platform: None,
        };
        let allocatable = |cpu_millis, memory_bytes, max_tasks| Allocatable {
            cpu_millis,
            memory_bytes,
            disk_bytes: 0,
            max_tasks,
        };
        let broken: Vec<(&str, Registration)> = vec![
            (
                "name",
                Registration {
                    name: "a b".into(),
                    ..registration()
                },
            ),
            (
                "identity",
                Registration {
                    identity: "short".into(),
                    ..registration()
                },
            ),
            (
                "arch",
                Registration {
                    arch: Arch::Unknown,
                    ..registration()
                },
            ),
            (
                "os",
                Registration {
                    os: Os::Unknown,
                    ..registration()
                },
            ),
            (
                "cpu_cores",
                Registration {
                    cpu_cores: 0,
                    ..registration()
                },
            ),
            (
                "memory_bytes",
                Registration {
                    memory_bytes: 0,
                    ..registration()
                },
            ),
            (
                "runners",
                Registration {
                    runners: vec![],
                    ..registration()
                },
            ),
            (
                "runners[0]",
                Registration {
                    runners: vec![runner(RunnerKind::Unknown)],
                    ..registration()
                },
            ),
            (
                "runners",
                Registration {
                    runners: vec![runner(RunnerKind::Process), runner(RunnerKind::Process)],
                    ..registration()
                },
            ),
            (
                "runners[0].platform",
                Registration {
                    runners: vec![Runner {
                        platform: Some(Platform {
                            os: Os::Linux,
                            arch: Arch::Unknown,
                        }),
                        ..runner(RunnerKind::Container)
                    }],
                    ..registration()
                },
            ),
            (
                "allocatable.cpu_millis",
                Registration {
                    allocatable: Some(allocatable(4001, 1, 1)),
                    ..registration()
                },
            ),
            (
                "allocatable.memory_bytes",
                Registration {
                    allocatable: Some(allocatable(1000, 0, 1)),
                    ..registration()
                },
            ),
            (
                "allocatable.max_tasks",
                Registration {
                    allocatable: Some(allocatable(1000, 1, 0)),
                    ..registration()
                },
            ),
            (
                "allocatable.disk_bytes",
                Registration {
                    allocatable: Some(Allocatable {
                        disk_bytes: 1,
                        ..allocatable(1000, 1, 1)
                    }),
                    ..registration()
                },
            ),
            (
                "gpus[0].name",
                Registration {
                    gpus: vec![gpu("0", " ")],
                    ..registration()
                },
            ),
            (
                "gpus[1].id",
                Registration {
                    gpus: vec![gpu("0", "a"), gpu("0", "b")],
                    ..registration()
                },
            ),
            (
                "os_version",
                Registration {
                    os_version: Some("a\nb".into()),
                    ..registration()
                },
            ),
            (
                "labels.zone",
                Registration {
                    labels: [("zone".to_string(), "attic".to_string())].into(),
                    ..registration()
                },
            ),
        ];
        for (field, registration) in broken {
            let error = registration.validate().expect_err(field);
            assert_eq!(error.field(), field, "{error}");
        }
    }

    #[test]
    fn a_machine_offers_its_allocatable_or_all_of_itself() {
        let whole = Machine::new(MachineId(1), registration(), Origin::Agent, 100);
        assert_eq!(
            whole.allocatable,
            Allocatable {
                cpu_millis: 4000,
                memory_bytes: 8 << 30,
                disk_bytes: 0,
                max_tasks: 4
            }
        );
        let part = Allocatable {
            cpu_millis: 3000,
            memory_bytes: 4 << 30,
            disk_bytes: 0,
            max_tasks: 2,
        };
        let shared = Machine::new(
            MachineId(2),
            Registration {
                allocatable: Some(part),
                ..registration()
            },
            Origin::Agent,
            100,
        );
        assert_eq!(shared.allocatable, part);
        assert_eq!(shared.incarnation, 1);
        assert_eq!(shared.actor(), "machine:node-1");
    }

    #[test]
    fn a_machine_is_stale_until_it_sends_a_fresh_sample_and_offline_without_contact() {
        let timing = timing();
        let machine = Machine::new(MachineId(1), registration(), Origin::Agent, 100);
        assert_eq!(machine.connectivity(100, &timing), Connectivity::Stale);
        assert!(!machine.takes_work(100, &timing));

        let fresh = machine.with_sample(sample(1), 110).unwrap();
        assert_eq!(fresh.connectivity(110, &timing), Connectivity::Online);
        assert!(fresh.takes_work(110, &timing));
        let late = 110 + timing.stale_after_seconds + 1;
        assert_eq!(fresh.connectivity(late, &timing), Connectivity::Stale);
        // Contact without a new sample keeps it in touch but stale.
        let seen = fresh.seen(late);
        assert_eq!(seen.connectivity(late, &timing), Connectivity::Stale);
        let gone = late + timing.offline_after_seconds + 1;
        assert_eq!(seen.connectivity(gone, &timing), Connectivity::Offline);
    }

    #[test]
    fn a_stale_heartbeat_sample_is_ignored() {
        let timing = timing();
        let machine = Machine::new(MachineId(1), registration(), Origin::Agent, 100)
            .with_sample(sample(5), 100)
            .unwrap();
        // An older or repeated sample, arriving later, is refused...
        for seq in [4, 5] {
            assert_eq!(
                machine.with_sample(sample(seq), 150),
                Err(StaleSample {
                    received: seq,
                    kept: 5
                })
            );
        }
        // ...so the machine goes stale on its old sample even though the
        // late one arrived recently.
        let seen = machine.seen(150);
        assert_eq!(seen.sample.as_ref().unwrap().seq, 5);
        assert_eq!(
            seen.connectivity(100 + timing.stale_after_seconds + 1, &timing),
            Connectivity::Stale
        );
        // Freshness is the server's receive time, not the machine's.
        let newer = machine
            .with_sample(
                Sample {
                    received_unix: 1,
                    ..sample(6)
                },
                160,
            )
            .unwrap();
        assert_eq!(newer.sample.unwrap().received_unix, 160);
    }

    #[test]
    fn drain_is_separate_from_connectivity() {
        let timing = timing();
        let machine = Machine::new(MachineId(1), registration(), Origin::Agent, 100)
            .with_sample(sample(1), 100)
            .unwrap();
        let drained = machine.drained(true);
        assert_eq!(drained.connectivity(100, &timing), Connectivity::Online);
        assert!(!drained.takes_work(100, &timing));
        // A drain survives going offline and coming back.
        let back = drained.with_sample(sample(2), 10_000).unwrap();
        assert!(back.drain && !back.takes_work(10_000, &timing));
        let resumed = back.drained(false);
        assert!(resumed.takes_work(10_000, &timing));
    }

    #[test]
    fn every_change_gives_a_new_version() {
        let machine = Machine::new(MachineId(1), registration(), Origin::Agent, 100);
        let changed = [
            machine.seen(101),
            machine.drained(true),
            machine.with_sample(sample(1), 101).unwrap(),
            machine.restarted(registration(), 101),
            machine.reenrolled(registration(), 101),
            machine.with_operator_labels(BTreeMap::new()).unwrap(),
        ];
        for other in changed {
            assert_eq!(other.version, machine.version + 1);
        }
    }

    #[test]
    fn operator_labels_and_self_labels_stay_apart() {
        let mut announced = registration();
        announced
            .labels
            .insert("self.tool.cargo".into(), "1.100".into());
        let machine = Machine::new(MachineId(1), announced, Origin::Agent, 100);
        let labelled = machine
            .with_operator_labels([("zone".to_string(), "attic".to_string())].into())
            .unwrap();
        assert_eq!(labelled.labels.len(), 2);
        assert_eq!(labelled.operator_labels().len(), 1);
        // An operator cannot set a label only the machine announces.
        assert!(machine
            .with_operator_labels([("self.zone".to_string(), "x".to_string())].into())
            .is_err());
        // A restart refreshes what the machine announces and keeps what the
        // operator assigned.
        let restarted = labelled.restarted(registration(), 200);
        assert_eq!(
            restarted.labels.get("zone").map(String::as_str),
            Some("attic")
        );
        assert!(!restarted.labels.contains_key("self.tool.cargo"));
        assert_eq!(restarted.incarnation, 2);
        assert_eq!(restarted.sample, None);
    }

    #[test]
    fn a_second_enrolment_of_the_same_identity_replaces_the_first() {
        let machine = Machine::new(MachineId(3), registration(), Origin::Agent, 100)
            .with_operator_labels([("trusted".to_string(), "yes".to_string())].into())
            .unwrap()
            .drained(true);
        let renamed = Registration {
            name: "node-1b".into(),
            ..registration()
        };
        let again = machine.reenrolled(renamed, 300);
        assert_eq!(again.id, MachineId(3), "the same machine, never a twin");
        assert_eq!(again.name, "node-1b");
        assert_eq!(again.incarnation, machine.incarnation + 1);
        assert!(again.operator_labels().is_empty(), "trust is not inherited");
        assert!(again.drain);
        assert_eq!(again.joined_unix, 100);
    }

    #[test]
    fn a_machine_survives_a_json_round_trip() {
        let mut registration = registration();
        registration.gpus.push(Gpu {
            id: "GPU-0".into(),
            name: "Example GPU 16G".into(),
            vendor: Some("example".into()),
            memory_bytes: Some(16 << 30),
        });
        registration
            .labels
            .insert("self.zone".into(), "attic".into());
        registration.storage_group = Some("shared-1".into());
        let machine = Machine::new(MachineId(9), registration, Origin::Agent, 1)
            .with_sample(sample(1), 2)
            .unwrap();
        let json = serde_json::to_string(&machine).unwrap();
        assert_eq!(serde_json::from_str::<Machine>(&json).unwrap(), machine);
    }
}
