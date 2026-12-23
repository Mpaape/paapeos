//! Tasks: what was asked to run, what it needs, and where it stands.
//!
//! A [`Task`] is what was asked; each try at running it on one machine is
//! an [`Attempt`](super::Attempt). The task's state follows its attempts
//! through the pure functions of [`lifecycle`](super::lifecycle).

use super::attempt::RefusalKind;
use super::machine::{Arch, Enforcement, Machine, MachineId, Os, RunnerKind};
use super::policy::PhoneUse;
use super::validate::{
    limits, truncate, validate_labels, validate_name, validate_payload, validate_range,
    validate_text, ValidationError, CLUSTER_LABEL_PREFIX,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A task's number, given when it is submitted and never reused.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::TaskId;
///
/// assert_eq!("42".parse::<TaskId>(), Ok(TaskId(42)));
/// assert_eq!(TaskId(42).to_string(), "42");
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
pub struct TaskId(pub u64);

impl std::fmt::Display for TaskId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::str::FromStr for TaskId {
    type Err = std::num::ParseIntError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse().map(TaskId)
    }
}

/// How soon a task should run. Waiting tasks climb one class every
/// [`Timing::aging_seconds`](super::Timing::aging_seconds), so batch work
/// is never starved forever.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Priority {
    /// Someone is waiting for it.
    Interactive,
    /// The default.
    #[default]
    Normal,
    /// It can wait.
    Batch,
    /// A class this build does not know, sent by a newer client; refused on
    /// submit.
    #[serde(other)]
    Unknown,
}

impl Priority {
    /// The class as a level: 0 for interactive, 1 for normal, 2 for batch
    /// (and anything unknown).
    #[must_use]
    pub fn level(self) -> u64 {
        match self {
            Priority::Interactive => 0,
            Priority::Normal => 1,
            Priority::Batch | Priority::Unknown => 2,
        }
    }

    /// The class's name in the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Priority::Interactive => "interactive",
            Priority::Normal => "normal",
            Priority::Batch => "batch",
            Priority::Unknown => "unknown",
        }
    }
}

/// Whether a task may run again after an attempt whose outcome is not
/// known, or that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RetryPolicy {
    /// Never run it again on its own (the default). An attempt whose
    /// outcome is not known leaves the task `attempt_uncertain`, waiting for
    /// an operator.
    #[default]
    Never,
    /// Running it twice does no harm: after a failed or uncertain attempt it
    /// runs again, up to its `max_attempts`.
    Idempotent,
    /// A policy this build does not know, sent by a newer client; refused on
    /// submit.
    #[serde(other)]
    Unknown,
}

/// Whether the limits a task asks for must be enforced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Isolation {
    /// Only place it on a runner that enforces every limit it asks for. If
    /// there is none, it waits, with the reason; it never runs unenforced.
    Required,
    /// Enforce what the runner can; the rest is a promise the scheduler
    /// keeps by accounting (the default).
    #[default]
    BestEffort,
    /// A mode this build does not know, sent by a newer client; refused on
    /// submit.
    #[serde(other)]
    Unknown,
}

/// Whether a task may use the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum NetworkAccess {
    /// It may (the default).
    #[default]
    Allowed,
    /// It must not: only a runner that cuts the network runs it, whatever
    /// its isolation. A promise of no network that nothing keeps is no
    /// promise.
    None,
    /// A value this build does not know, sent by a newer client; refused on
    /// submit.
    #[serde(other)]
    Unknown,
}

/// The GPUs a task needs. Each one is reserved by device id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GpuRequest {
    /// How many devices.
    pub count: u32,
    /// Who must make them, compared without regard to case.
    #[serde(default)]
    pub vendor: Option<String>,
    /// The least memory each must have.
    #[serde(default)]
    pub min_memory_bytes: Option<u64>,
}

/// What a task needs from the machine that runs it.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::{Isolation, NetworkAccess, Requirements};
///
/// let defaults = Requirements::default();
/// assert_eq!(defaults.cpu_millis, 1000);
/// assert_eq!(defaults.isolation, Isolation::BestEffort);
/// let sealed = Requirements { network: NetworkAccess::None, disk_bytes: 1 << 30, ..defaults };
/// let wanted = sealed.wanted_limits();
/// assert!(wanted.cpu && wanted.memory && wanted.time && wanted.disk && wanted.network);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Requirements {
    /// Processor time, in thousandths of a processor.
    pub cpu_millis: u64,
    /// Memory.
    pub memory_bytes: u64,
    /// Scratch disk for its working directory. 0 needs none.
    pub disk_bytes: u64,
    /// The longest it may run.
    pub timeout_seconds: u64,
    /// The architecture it must run on, when it matters.
    pub arch: Option<Arch>,
    /// The operating system it must run on, when it matters.
    pub os: Option<Os>,
    /// The GPUs it needs.
    pub gpu: Option<GpuRequest>,
    /// Labels the machine must have, with these exact values. Keys under
    /// `self.` match what machines announce; the others what an operator
    /// assigned.
    pub labels: BTreeMap<String, String>,
    /// Labels it would rather have (data locality, say). Only a tie-break
    /// between machines that score the same.
    pub preferred_labels: BTreeMap<String, String>,
    /// The runners it accepts; empty accepts any runner that can carry out
    /// its spec.
    pub runners: Vec<RunnerKind>,
    /// Whether its limits must be enforced.
    pub isolation: Isolation,
    /// Whether it may use the network.
    pub network: NetworkAccess,
    /// Whether phones may run it. The profile's `phones` decides, whatever
    /// a request says.
    pub phones: PhoneUse,
}

impl Default for Requirements {
    fn default() -> Self {
        Requirements {
            cpu_millis: 1000,
            memory_bytes: 512 << 20,
            disk_bytes: 0,
            timeout_seconds: limits::TIMEOUT_DEFAULT_SECONDS,
            arch: None,
            os: None,
            gpu: None,
            labels: BTreeMap::new(),
            preferred_labels: BTreeMap::new(),
            runners: Vec::new(),
            isolation: Isolation::BestEffort,
            network: NetworkAccess::Allowed,
            phones: PhoneUse::Never,
        }
    }
}

impl Requirements {
    /// The limits the task asks for: processor, memory and time always,
    /// disk when it needs scratch space, network when it must have none.
    #[must_use]
    pub fn wanted_limits(&self) -> Enforcement {
        Enforcement {
            cpu: true,
            memory: true,
            disk: self.disk_bytes > 0,
            time: true,
            network: self.network == NetworkAccess::None,
        }
    }

    /// The limits a runner must enforce to run the task at all: every one
    /// it asks for with `isolation = "required"`; otherwise only the
    /// network, when it must have none (best effort never means running a
    /// task with no network on a runner that cannot cut it).
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::pool::{Isolation, NetworkAccess, Requirements};
    ///
    /// let relaxed = Requirements::default();
    /// assert_eq!(relaxed.must_enforce(), Default::default());
    /// let offline = Requirements { network: NetworkAccess::None, ..Requirements::default() };
    /// assert!(offline.must_enforce().network && !offline.must_enforce().cpu);
    /// let sealed = Requirements { isolation: Isolation::Required, ..offline };
    /// assert_eq!(sealed.must_enforce(), sealed.wanted_limits());
    /// ```
    #[must_use]
    pub fn must_enforce(&self) -> Enforcement {
        if self.isolation == Isolation::BestEffort {
            Enforcement {
                network: self.network == NetworkAccess::None,
                ..Enforcement::default()
            }
        } else {
            self.wanted_limits()
        }
    }

    /// How many GPUs it needs.
    #[must_use]
    pub fn gpu_count(&self) -> u32 {
        self.gpu.as_ref().map_or(0, |gpu| gpu.count)
    }

    /// Checks every rule; `spec` is the task's, to check that an accepted
    /// runner can carry it out.
    ///
    /// # Errors
    ///
    /// The first [`ValidationError`] found, named under `requirements.`.
    pub fn validate(&self, spec: &TaskSpec) -> Result<(), ValidationError> {
        validate_range(
            "requirements.cpu_millis",
            self.cpu_millis,
            1,
            u64::from(limits::CPU_CORES_MAX) * 1000,
        )?;
        // A virtual machine starts a whole system before the program.
        let least = match spec {
            TaskSpec::VirtualMachine(_) => limits::VM_MEMORY_MIN_BYTES,
            _ => 1,
        };
        validate_range(
            "requirements.memory_bytes",
            self.memory_bytes,
            least,
            u64::MAX,
        )?;
        validate_range(
            "requirements.timeout_seconds",
            self.timeout_seconds,
            1,
            limits::TIMEOUT_MAX_SECONDS,
        )?;
        if self.arch == Some(Arch::Unknown) {
            return Err(unknown("requirements.arch"));
        }
        if self.os == Some(Os::Unknown) {
            return Err(unknown("requirements.os"));
        }
        if let Some(gpu) = &self.gpu {
            validate_range(
                "requirements.gpu.count",
                u64::from(gpu.count),
                1,
                limits::GPUS_MAX as u64,
            )?;
            if let Some(vendor) = &gpu.vendor {
                validate_text("requirements.gpu.vendor", vendor, limits::NAME_MAX)?;
            }
        }
        validate_labels("requirements.labels", &self.labels)?;
        validate_labels("requirements.preferred_labels", &self.preferred_labels)?;
        // The node a machine is: asking for it would pin the task to one
        // machine by hand, which a task never does.
        for (field, labels) in [
            ("requirements.labels", &self.labels),
            ("requirements.preferred_labels", &self.preferred_labels),
        ] {
            if let Some(key) = labels
                .keys()
                .find(|key| key.starts_with(CLUSTER_LABEL_PREFIX))
            {
                return Err(ValidationError::Rule {
                    field: format!("{field}.{key}"),
                    rule: format!(
                        "labels under {CLUSTER_LABEL_PREFIX} name one machine: a task says what it \
                         needs, never where it runs"
                    ),
                });
            }
        }
        for (index, runner) in self.runners.iter().enumerate() {
            if *runner == RunnerKind::Unknown {
                return Err(unknown(&format!("requirements.runners[{index}]")));
            }
            if self.runners[..index].contains(runner) {
                return Err(ValidationError::Rule {
                    field: "requirements.runners".into(),
                    rule: format!("{runner} is listed twice"),
                });
            }
        }
        if !self.runners.is_empty() && !self.runners.iter().any(|runner| runner.runs(spec)) {
            return Err(ValidationError::Rule {
                field: "requirements.runners".into(),
                rule: "no accepted runner can carry out the spec".into(),
            });
        }
        if self.isolation == Isolation::Unknown {
            return Err(unknown("requirements.isolation"));
        }
        if self.network == NetworkAccess::Unknown {
            return Err(unknown("requirements.network"));
        }
        Ok(())
    }
}

fn unknown(field: &str) -> ValidationError {
    ValidationError::Unknown {
        field: field.to_string(),
    }
}

/// Whether a process reads the variable `name` to choose the program it
/// starts or the code it loads: the search path (`PATH`, and `PATHEXT` and
/// `ComSpec` on Windows), and what the dynamic loader or the C library
/// read (`LD_*`, `DYLD_*`, `GCONV_PATH`). Compared without regard to case.
///
/// A task that sets one could run another program than the one its
/// profile allows, so only a `free_form` profile lets a process task set
/// them ([`Profile::admit`](super::Profile::admit)). Inside a container
/// they are harmless.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::steers_program;
///
/// assert!(steers_program("PATH") && steers_program("ld_preload"));
/// assert!(steers_program("DYLD_INSERT_LIBRARIES") && steers_program("ComSpec"));
/// assert!(!steers_program("RUST_LOG") && !steers_program("LDFLAGS"));
/// ```
#[must_use]
pub fn steers_program(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "PATH" | "PATHEXT" | "COMSPEC" | "GCONV_PATH"
    ) || upper.starts_with("LD_")
        || upper.starts_with("DYLD_")
}

/// One environment variable of a task: a value, or the name of a secret the
/// machine resolves itself.
///
/// A value marked `sensitive`, and every secret, never appears in the read
/// API ([`Task::redacted`]) nor in the logs the server keeps (best effort:
/// see [`redact`](super::redact)). A secret's value never travels at all:
/// only its name does, and the machine looks it up.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvVar {
    /// The variable's name: ASCII letters, digits and `_`, not starting
    /// with a digit.
    pub name: String,
    /// Its value, when it is given here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// The name of a secret the machine resolves, when the value is not
    /// given here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// Whether the value must be kept out of the read API and the logs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sensitive: bool,
}

impl std::fmt::Debug for EnvVar {
    /// Never prints a sensitive value.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = match (&self.value, self.sensitive) {
            (Some(_), true) => Some(REDACTED),
            (Some(value), false) => Some(value.as_str()),
            (None, _) => None,
        };
        f.debug_struct("EnvVar")
            .field("name", &self.name)
            .field("value", &value)
            .field("secret", &self.secret)
            .field("sensitive", &self.sensitive)
            .finish()
    }
}

/// What a redacted value reads as.
pub const REDACTED: &str = "[redacted]";

impl EnvVar {
    /// A plain variable.
    #[must_use]
    pub fn plain(name: &str, value: &str) -> EnvVar {
        EnvVar {
            name: name.to_string(),
            value: Some(value.to_string()),
            secret: None,
            sensitive: false,
        }
    }

    /// A variable whose value is kept out of the read API and the logs.
    #[must_use]
    pub fn sensitive(name: &str, value: &str) -> EnvVar {
        EnvVar {
            sensitive: true,
            ..EnvVar::plain(name, value)
        }
    }

    /// A variable the machine fills from the secret named `secret`.
    #[must_use]
    pub fn secret(name: &str, secret: &str) -> EnvVar {
        EnvVar {
            name: name.to_string(),
            value: None,
            secret: Some(secret.to_string()),
            sensitive: true,
        }
    }

    /// The variable as the read API shows it: a sensitive value replaced
    /// by [`REDACTED`].
    #[must_use]
    pub fn redacted(&self) -> EnvVar {
        EnvVar {
            value: match (&self.value, self.sensitive) {
                (Some(_), true) => Some(REDACTED.to_string()),
                (value, _) => value.clone(),
            },
            ..self.clone()
        }
    }

    fn validate(&self, field: &str) -> Result<(), ValidationError> {
        let name_ok = !self.name.is_empty()
            && self.name.len() <= limits::ENV_NAME_MAX
            && !self.name.starts_with(|c: char| c.is_ascii_digit())
            && self
                .name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !name_ok {
            return Err(ValidationError::Characters {
                field: format!("{field}.name"),
                allowed: "ASCII letters, digits and '_', not starting with a digit",
            });
        }
        match (&self.value, &self.secret) {
            (Some(value), None) => validate_payload(
                &format!("{field}.value"),
                value,
                limits::ENV_VALUE_MAX_BYTES,
            ),
            (None, Some(secret)) => validate_name(&format!("{field}.secret"), secret),
            _ => Err(ValidationError::Rule {
                field: field.to_string(),
                rule: "needs exactly one of value and secret".into(),
            }),
        }
    }
}

fn validate_env(field: &str, env: &[EnvVar]) -> Result<(), ValidationError> {
    if env.len() > limits::ENV_MAX {
        return Err(ValidationError::TooMany {
            field: field.to_string(),
            max: limits::ENV_MAX,
        });
    }
    for (index, var) in env.iter().enumerate() {
        var.validate(&format!("{field}[{index}]"))?;
        if env[..index].iter().any(|other| other.name == var.name) {
            return Err(ValidationError::Rule {
                field: format!("{field}[{index}].name"),
                rule: format!("{} is set twice", var.name),
            });
        }
    }
    Ok(())
}

fn validate_args(field: &str, args: &[String]) -> Result<(), ValidationError> {
    if args.len() > limits::ARGS_MAX {
        return Err(ValidationError::TooMany {
            field: field.to_string(),
            max: limits::ARGS_MAX,
        });
    }
    for (index, arg) in args.iter().enumerate() {
        validate_payload(&format!("{field}[{index}]"), arg, limits::ARG_MAX_BYTES)?;
    }
    Ok(())
}

fn validate_command(field: &str, command: &str) -> Result<(), ValidationError> {
    if command.trim().is_empty() {
        return Err(ValidationError::Empty {
            field: field.to_string(),
        });
    }
    validate_text(field, command, limits::COMMAND_MAX_BYTES)
}

/// Checks a path inside an attempt's scratch directory: relative, with no
/// `..` component, no drive letter and no control character.
fn validate_relative_path(field: &str, path: &str) -> Result<(), ValidationError> {
    if path.is_empty() {
        return Err(ValidationError::Empty {
            field: field.to_string(),
        });
    }
    validate_text(field, path, limits::COMMAND_MAX_BYTES)?;
    let absolute = path.starts_with(['/', '\\'])
        || path.as_bytes().get(1) == Some(&b':')
        || path.split(['/', '\\']).any(|part| part == "..");
    if absolute {
        return Err(ValidationError::Rule {
            field: field.to_string(),
            rule: "must be a relative path inside the scratch directory, without \"..\"".into(),
        });
    }
    Ok(())
}

/// A process the machine's agent starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessSpec {
    /// The program, by name (looked up in the search path of the machine's
    /// agent, never the task's own `PATH`) or by path.
    pub command: String,
    /// Its arguments, handed over as they are, without a shell.
    #[serde(default)]
    pub args: Vec<String>,
    /// Its environment, added to a minimal one.
    #[serde(default)]
    pub env: Vec<EnvVar>,
    /// Where it starts, relative to the attempt's scratch directory; the
    /// scratch directory itself when not given.
    #[serde(default)]
    pub workdir: Option<String>,
}

impl ProcessSpec {
    /// A process with no argument, environment or working directory.
    #[must_use]
    pub fn new(command: &str) -> ProcessSpec {
        ProcessSpec {
            command: command.to_string(),
            args: Vec::new(),
            env: Vec::new(),
            workdir: None,
        }
    }
}

/// A container started from an image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerSpec {
    /// The image, ideally pinned by digest.
    pub image: String,
    /// The program to run instead of the image's own.
    #[serde(default)]
    pub command: Option<String>,
    /// Its arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// Its environment.
    #[serde(default)]
    pub env: Vec<EnvVar>,
}

impl ContainerSpec {
    /// A container of `image` with its own program and no environment.
    #[must_use]
    pub fn new(image: &str) -> ContainerSpec {
        ContainerSpec {
            image: image.to_string(),
            command: None,
            args: Vec::new(),
            env: Vec::new(),
        }
    }
}

/// A program run in a virtual machine started from an image of a system,
/// and thrown away with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmSpec {
    /// The image, by the digest of its file: the machine that runs the task
    /// looks for the file by it, and checks it before every start.
    pub image: Digest,
    /// The program, run inside the virtual machine as its administrator.
    pub command: String,
    /// Its arguments, handed over as they are.
    #[serde(default)]
    pub args: Vec<String>,
    /// Its environment.
    #[serde(default)]
    pub env: Vec<EnvVar>,
}

impl VmSpec {
    /// `command` in a virtual machine of `image`, with no argument and no
    /// environment.
    #[must_use]
    pub fn new(image: Digest, command: &str) -> VmSpec {
        VmSpec {
            image,
            command: command.to_string(),
            args: Vec::new(),
            env: Vec::new(),
        }
    }
}

/// What a task runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum TaskSpec {
    /// A process of the machine's system.
    Process(ProcessSpec),
    /// A container.
    Container(ContainerSpec),
    /// A program in a virtual machine of its own.
    #[serde(rename = "vm")]
    VirtualMachine(VmSpec),
    /// A kind this build does not know, sent by a newer peer. It is refused
    /// on submit, and an agent refuses to run it.
    #[serde(other)]
    Unknown,
}

impl TaskSpec {
    /// The environment of the spec.
    #[must_use]
    pub fn env(&self) -> &[EnvVar] {
        match self {
            TaskSpec::Process(process) => &process.env,
            TaskSpec::Container(container) => &container.env,
            TaskSpec::VirtualMachine(vm) => &vm.env,
            TaskSpec::Unknown => &[],
        }
    }

    /// The names of the secrets the spec refers to, sorted, each once.
    #[must_use]
    pub fn secrets(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .env()
            .iter()
            .filter_map(|var| var.secret.as_deref())
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    /// The values that must be kept out of the logs: every value marked
    /// sensitive.
    #[must_use]
    pub fn sensitive_values(&self) -> Vec<&str> {
        self.env()
            .iter()
            .filter(|var| var.sensitive)
            .filter_map(|var| var.value.as_deref())
            .collect()
    }

    /// The spec as the read API shows it, with sensitive values redacted.
    #[must_use]
    pub fn redacted(&self) -> TaskSpec {
        let env = |env: &[EnvVar]| env.iter().map(EnvVar::redacted).collect();
        match self {
            TaskSpec::Process(process) => TaskSpec::Process(ProcessSpec {
                env: env(&process.env),
                ..process.clone()
            }),
            TaskSpec::Container(container) => TaskSpec::Container(ContainerSpec {
                env: env(&container.env),
                ..container.clone()
            }),
            TaskSpec::VirtualMachine(vm) => TaskSpec::VirtualMachine(VmSpec {
                env: env(&vm.env),
                ..vm.clone()
            }),
            TaskSpec::Unknown => TaskSpec::Unknown,
        }
    }

    /// Checks every rule of the spec.
    ///
    /// # Errors
    ///
    /// The first [`ValidationError`] found, named under `spec.`.
    pub fn validate(&self) -> Result<(), ValidationError> {
        match self {
            TaskSpec::Process(process) => {
                validate_command("spec.command", &process.command)?;
                validate_args("spec.args", &process.args)?;
                validate_env("spec.env", &process.env)?;
                if let Some(workdir) = &process.workdir {
                    validate_relative_path("spec.workdir", workdir)?;
                }
                Ok(())
            }
            TaskSpec::Container(container) => {
                validate_command("spec.image", &container.image)?;
                if container.image.contains(char::is_whitespace) {
                    return Err(ValidationError::Characters {
                        field: "spec.image".into(),
                        allowed: "an image reference without spaces",
                    });
                }
                if let Some(command) = &container.command {
                    validate_command("spec.command", command)?;
                }
                validate_args("spec.args", &container.args)?;
                validate_env("spec.env", &container.env)
            }
            TaskSpec::VirtualMachine(vm) => {
                validate_command("spec.command", &vm.command)?;
                validate_args("spec.args", &vm.args)?;
                validate_env("spec.env", &vm.env)
            }
            TaskSpec::Unknown => Err(unknown("spec.type")),
        }
    }
}

/// The digest of some content: `sha256:` and 64 lowercase hexadecimal
/// digits.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::Digest;
///
/// let hex = "a".repeat(64);
/// let digest: Digest = format!("sha256:{hex}").parse().unwrap();
/// assert_eq!(digest.sha256_hex(), hex);
/// assert!(digest.verify_sha256(&hex.to_uppercase()).is_ok());
/// assert!(digest.verify_sha256(&"b".repeat(64)).is_err());
/// assert!("md5:abc".parse::<Digest>().is_err());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Digest(String);

impl Digest {
    /// The 64 hexadecimal digits.
    #[must_use]
    pub fn sha256_hex(&self) -> &str {
        &self.0["sha256:".len()..]
    }

    /// Checks content whose SHA-256 the caller computed, as hexadecimal
    /// digits in either case.
    ///
    /// # Errors
    ///
    /// [`InputMismatch`] when the content is not what the digest names: the
    /// agent then refuses to run the task.
    pub fn verify_sha256(&self, actual_hex: &str) -> Result<(), InputMismatch> {
        if actual_hex.eq_ignore_ascii_case(self.sha256_hex()) {
            Ok(())
        } else {
            Err(InputMismatch {
                expected: self.clone(),
                actual: actual_hex.to_ascii_lowercase(),
            })
        }
    }
}

impl std::fmt::Display for Digest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::str::FromStr for Digest {
    type Err = ValidationError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let hex = text.strip_prefix("sha256:").unwrap_or_default();
        if hex.len() == 64
            && hex
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
        {
            Ok(Digest(text.to_string()))
        } else {
            Err(ValidationError::Characters {
                field: "digest".into(),
                allowed: "\"sha256:\" and 64 lowercase hexadecimal digits",
            })
        }
    }
}

impl TryFrom<String> for Digest {
    type Error = ValidationError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<Digest> for String {
    fn from(digest: Digest) -> String {
        digest.0
    }
}

/// Content that is not what its digest names.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the content does not match {expected}: its sha256 is {actual}")]
pub struct InputMismatch {
    /// What the task named.
    pub expected: Digest,
    /// What the content hashes to.
    pub actual: String,
}

/// Something a task needs before it runs. Inputs are immutable and named
/// by their content, so every machine runs the same thing; the agent checks
/// each one before it starts the task and refuses on a mismatch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Input {
    /// An archive stored by the server, named by its digest.
    Bundle {
        /// The archive's digest.
        digest: Digest,
        /// Where to unpack it, relative to the scratch directory; the
        /// scratch directory itself when not given.
        #[serde(default)]
        path: Option<String>,
    },
    /// A commit of a git repository.
    Git {
        /// Where to fetch it from.
        url: String,
        /// The full commit id (40 or 64 hexadecimal digits); never a branch
        /// or a tag, which can move.
        commit: String,
        /// Where to check it out, relative to the scratch directory.
        #[serde(default)]
        path: Option<String>,
    },
    /// A kind this build does not know, sent by a newer peer. Refused on
    /// submit, and by an agent.
    #[serde(other)]
    Unknown,
}

impl Input {
    fn validate(&self, field: &str) -> Result<(), ValidationError> {
        let path = match self {
            Input::Bundle { path, .. } => path,
            Input::Git { url, commit, path } => {
                validate_command(&format!("{field}.url"), url)?;
                let full = matches!(commit.len(), 40 | 64)
                    && commit
                        .chars()
                        .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
                if !full {
                    return Err(ValidationError::Characters {
                        field: format!("{field}.commit"),
                        allowed: "a full commit id: 40 or 64 lowercase hexadecimal digits",
                    });
                }
                path
            }
            Input::Unknown => return Err(unknown(&format!("{field}.type"))),
        };
        if let Some(path) = path {
            validate_relative_path(&format!("{field}.path"), path)?;
        }
        Ok(())
    }
}

/// What a client submits: everything about a task but what the server
/// decides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRequest {
    /// A short name for people, see [`validate_name`].
    pub name: String,
    /// What kind of work it is (`build`, `test`, `backup`...), for grouping.
    pub kind: String,
    /// The operator's profile it runs under (`[pool.profiles.<name>]`),
    /// which says what may run and how big.
    pub profile: String,
    /// What it runs.
    pub spec: TaskSpec,
    /// What it needs before it runs.
    #[serde(default)]
    pub inputs: Vec<Input>,
    /// What it needs from the machine.
    #[serde(default)]
    pub requirements: Requirements,
    /// Whether it may run again on its own.
    #[serde(default)]
    pub retry: RetryPolicy,
    /// How many attempts it may get in all, from 1 to
    /// [`limits::ATTEMPTS_MAX`].
    #[serde(default = "default_attempts")]
    pub max_attempts: u32,
    /// How soon it should run.
    #[serde(default)]
    pub priority: Priority,
    /// A key the client chooses: submitting again with the same key gives
    /// back the task the first submit created, instead of a second one.
    #[serde(default)]
    pub idempotency_key: Option<String>,
    /// A directory of the scratch space, relative to it, whose files the
    /// agent keeps as the attempt's artifacts after a successful run
    /// (ADR 29). A task with one never goes to the cluster runner.
    #[serde(default)]
    pub artifacts: Option<String>,
}

fn default_attempts() -> u32 {
    limits::ATTEMPTS_DEFAULT
}

impl TaskRequest {
    /// A request for `spec` under `profile`, with the default requirements,
    /// policy and priority, no input and no idempotency key.
    #[must_use]
    pub fn new(name: &str, kind: &str, profile: &str, spec: TaskSpec) -> TaskRequest {
        TaskRequest {
            name: name.to_string(),
            kind: kind.to_string(),
            profile: profile.to_string(),
            spec,
            inputs: Vec::new(),
            requirements: Requirements::default(),
            retry: RetryPolicy::Never,
            max_attempts: limits::ATTEMPTS_DEFAULT,
            priority: Priority::Normal,
            idempotency_key: None,
            artifacts: None,
        }
    }

    /// Checks every rule of the request (not the profile's policy, which
    /// [`Profile::admit`](super::Profile::admit) checks).
    ///
    /// # Errors
    ///
    /// The first [`ValidationError`] found.
    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_name("name", &self.name)?;
        validate_name("kind", &self.kind)?;
        validate_name("profile", &self.profile)?;
        self.spec.validate()?;
        if self.inputs.len() > limits::INPUTS_MAX {
            return Err(ValidationError::TooMany {
                field: "inputs".into(),
                max: limits::INPUTS_MAX,
            });
        }
        for (index, input) in self.inputs.iter().enumerate() {
            input.validate(&format!("inputs[{index}]"))?;
        }
        self.requirements.validate(&self.spec)?;
        if self.retry == RetryPolicy::Unknown {
            return Err(unknown("retry"));
        }
        validate_range(
            "max_attempts",
            u64::from(self.max_attempts),
            1,
            u64::from(limits::ATTEMPTS_MAX),
        )?;
        if self.priority == Priority::Unknown {
            return Err(unknown("priority"));
        }
        if let Some(artifacts) = &self.artifacts {
            validate_relative_path("artifacts", artifacts)?;
        }
        if let Some(key) = &self.idempotency_key {
            if key.is_empty() {
                return Err(ValidationError::Empty {
                    field: "idempotency_key".into(),
                });
            }
            validate_text("idempotency_key", key, limits::IDEMPOTENCY_KEY_MAX)?;
        }
        Ok(())
    }
}

/// Where a task stands.
///
/// The first six are on the way; `attempt_uncertain` waits for an operator;
/// the last five are final ([`TaskState::is_final`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TaskState {
    /// Waiting for the scheduler.
    Queued,
    /// The scheduler committed a machine's capacity to its attempt.
    Reserved,
    /// Its attempt was handed to the machine, which has not started it yet.
    Dispatched,
    /// Its attempt runs.
    Running,
    /// The server lost contact with the machine running its attempt; the
    /// outcome is not known until the agent reports or the lease expires.
    Uncertain,
    /// An operator cancelled it while its attempt was handed out; the
    /// machine has not confirmed that it stopped.
    Cancelling,
    /// Its attempt's outcome is not known and its policy is `never`: it
    /// waits for an operator, and never runs again on its own.
    AttemptUncertain,
    /// It ran and succeeded.
    Succeeded,
    /// It ran and failed, and may not run again.
    Failed,
    /// It used every attempt it had.
    AttemptsExhausted,
    /// It was cancelled, and nothing of it runs.
    Cancelled,
    /// It was cancelled, but whether its last attempt stopped, or did its
    /// work, is not known.
    CancelUncertain,
    /// A state this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl TaskState {
    /// Whether nothing more happens to the task.
    #[must_use]
    pub fn is_final(self) -> bool {
        matches!(
            self,
            TaskState::Succeeded
                | TaskState::Failed
                | TaskState::AttemptsExhausted
                | TaskState::Cancelled
                | TaskState::CancelUncertain
        )
    }

    /// The state's name in the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            TaskState::Queued => "queued",
            TaskState::Reserved => "reserved",
            TaskState::Dispatched => "dispatched",
            TaskState::Running => "running",
            TaskState::Uncertain => "uncertain",
            TaskState::Cancelling => "cancelling",
            TaskState::AttemptUncertain => "attempt_uncertain",
            TaskState::Succeeded => "succeeded",
            TaskState::Failed => "failed",
            TaskState::AttemptsExhausted => "attempts_exhausted",
            TaskState::Cancelled => "cancelled",
            TaskState::CancelUncertain => "cancel_uncertain",
            TaskState::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for TaskState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.slug())
    }
}

/// A machine that refused an attempt of a task for want of something (a
/// runner, a limit, an input, a secret): the scheduler does not give it
/// the task again while its agent is at the same start, for at most
/// [`limits::REFUSAL_COOLDOWN_SECONDS`]. An agent that starts again (git
/// installed, a secret added) may take it at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineRefusal {
    /// The machine.
    pub machine: MachineId,
    /// The start of its agent that refused.
    pub incarnation: u64,
    /// Why, as the machine said.
    pub kind: RefusalKind,
    /// What it said, cut to [`limits::REASON_MAX_BYTES`].
    pub message: String,
    /// When, in seconds since 1970 (UTC).
    pub at_unix: u64,
}

/// A task of the pool.
///
/// Its state changes only through the functions of
/// [`lifecycle`](super::lifecycle); every change gives a new
/// [`Task::version`], which the store compares when it commits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    /// Its number.
    pub id: TaskId,
    /// Its name.
    pub name: String,
    /// What kind of work it is.
    pub kind: String,
    /// The profile it runs under.
    pub profile: String,
    /// What it runs.
    pub spec: TaskSpec,
    /// What it needs before it runs.
    pub inputs: Vec<Input>,
    /// What it needs from the machine, after its profile's rules were added.
    pub requirements: Requirements,
    /// Whether it may run again on its own.
    pub retry: RetryPolicy,
    /// How many of its attempts may start, in all. An attempt given up or
    /// refused before it started does not count ([`Task::runs`]).
    pub max_attempts: u32,
    /// How soon it should run.
    pub priority: Priority,
    /// The client's idempotency key, when it gave one.
    pub idempotency_key: Option<String>,
    /// Where it stands.
    pub state: TaskState,
    /// How many attempts it has had: the generation of the newest.
    pub generation: u32,
    /// How many of its attempts started (the server accepted their start),
    /// less those its machine then reported as never run: what
    /// `max_attempts` counts.
    #[serde(default)]
    pub runs: u32,
    /// The generation of the attempt in progress, when there is one.
    pub current: Option<u32>,
    /// The machines that lately refused one of its attempts for want of
    /// something, oldest first, one entry per machine, at most
    /// [`limits::REFUSALS_KEPT`] ([`Task::refused_by`]).
    #[serde(default)]
    pub refusals: Vec<MachineRefusal>,
    /// Whether an operator asked to cancel it.
    pub cancel_requested: bool,
    /// Who submitted it, as the audit log names them.
    pub submitted_by: String,
    /// When it was submitted, in seconds since 1970 (UTC).
    pub submitted_unix: u64,
    /// When it last entered the queue; how long it waited is counted from
    /// here, for aging.
    pub queued_unix: u64,
    /// When it last changed.
    pub updated_unix: u64,
    /// When it reached a final state.
    pub finished_unix: Option<u64>,
    /// Why it ended as it did, or waits for an operator.
    pub reason: Option<String>,
    /// Why it waits in the queue (no machine fits, inputs not available),
    /// as the server last found.
    pub waiting: Option<String>,
    /// The record's version, one higher on every change.
    pub version: u64,
    /// The scratch directory whose files are kept as artifacts, when the
    /// task asked for them.
    #[serde(default)]
    pub artifacts: Option<String>,
}

impl Task {
    /// The digests of what the machine that runs the task may have to fetch
    /// from the server: its input bundles, and the image of its virtual
    /// machine.
    pub fn bundles(&self) -> impl Iterator<Item = &Digest> {
        let image = match &self.spec {
            TaskSpec::VirtualMachine(vm) => Some(&vm.image),
            _ => None,
        };
        self.inputs
            .iter()
            .filter_map(|input| match input {
                Input::Bundle { digest, .. } => Some(digest),
                _ => None,
            })
            .chain(image)
    }

    /// The task `request` describes, submitted by `actor` at `now` with the
    /// number `id`: queued, at version 1. `requirements` are the request's
    /// after its profile's rules were added
    /// ([`Profile::admit`](super::Profile::admit)).
    #[must_use]
    pub fn new(
        id: TaskId,
        request: TaskRequest,
        requirements: Requirements,
        actor: &str,
        now: u64,
    ) -> Task {
        Task {
            id,
            name: request.name,
            kind: request.kind,
            profile: request.profile,
            spec: request.spec,
            inputs: request.inputs,
            requirements,
            retry: request.retry,
            max_attempts: request.max_attempts,
            priority: request.priority,
            idempotency_key: request.idempotency_key,
            artifacts: request.artifacts,
            state: TaskState::Queued,
            generation: 0,
            runs: 0,
            current: None,
            refusals: Vec::new(),
            cancel_requested: false,
            submitted_by: actor.to_string(),
            submitted_unix: now,
            queued_unix: now,
            updated_unix: now,
            finished_unix: None,
            reason: None,
            waiting: None,
            version: 1,
        }
    }

    /// The task as the read API shows it: sensitive values redacted.
    #[must_use]
    pub fn redacted(&self) -> Task {
        Task {
            spec: self.spec.redacted(),
            ..self.clone()
        }
    }

    /// Whether another attempt may start: fewer than `max_attempts` started
    /// so far, and fewer than [`limits::GENERATIONS_MAX`] attempts in all.
    ///
    /// An attempt that never started (abandoned, refused) does not use one
    /// of `max_attempts`: an agent that restarts, a laptop that sleeps or a
    /// lost answer must not use up a task that never ran.
    #[must_use]
    pub fn has_attempts_left(&self) -> bool {
        self.runs < self.max_attempts && self.generation < limits::GENERATIONS_MAX
    }

    /// The refusal that keeps `machine` from being given the task at
    /// `now`: one it made at its agent's current start, less than
    /// [`limits::REFUSAL_COOLDOWN_SECONDS`] ago.
    #[must_use]
    pub fn refused_by(&self, machine: &Machine, now: u64) -> Option<&MachineRefusal> {
        self.refusals.iter().find(|refusal| {
            refusal.machine == machine.id
                && refusal.incarnation == machine.incarnation
                && now
                    < refusal
                        .at_unix
                        .saturating_add(limits::REFUSAL_COOLDOWN_SECONDS)
        })
    }

    /// Remembers that a machine refused an attempt, in place of what it
    /// refused before; the oldest are forgotten past
    /// [`limits::REFUSALS_KEPT`].
    pub(crate) fn remember(&mut self, mut refusal: MachineRefusal) {
        refusal.message = truncate(&refusal.message, limits::REASON_MAX_BYTES);
        self.refusals.retain(|kept| kept.machine != refusal.machine);
        self.refusals.push(refusal);
        let extra = self.refusals.len().saturating_sub(limits::REFUSALS_KEPT);
        self.refusals.drain(..extra);
    }

    /// The task with why it waits set to `waiting` (cut to
    /// [`limits::REASON_MAX_BYTES`]), or cleared. The version only moves
    /// when the reason changed.
    #[must_use]
    pub fn with_waiting(&self, waiting: Option<&str>, now: u64) -> Task {
        let waiting = waiting.map(|text| truncate(text, limits::REASON_MAX_BYTES));
        if waiting == self.waiting {
            return self.clone();
        }
        Task {
            waiting,
            updated_unix: now,
            version: self.version + 1,
            ..self.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> TaskRequest {
        let mut spec = ProcessSpec::new("cargo");
        spec.args = vec!["build".into(), "--release".into()];
        spec.env = vec![
            EnvVar::plain("RUST_LOG", "info"),
            EnvVar::sensitive("API_TOKEN", "s3cr3t-value"),
            EnvVar::secret("REGISTRY_TOKEN", "registry-token"),
        ];
        TaskRequest::new("build-1", "build", "builds", TaskSpec::Process(spec))
    }

    /// A task never names a machine: the label the cluster runner writes
    /// with a node's name cannot be asked for, required or preferred.
    #[test]
    fn a_task_cannot_ask_for_a_cluster_node_by_name() {
        for preferred in [false, true] {
            let mut pinned = request();
            let labels = if preferred {
                &mut pinned.requirements.preferred_labels
            } else {
                &mut pinned.requirements.labels
            };
            labels.insert("self.cluster.node".into(), "node-b".into());
            let error = pinned.validate().unwrap_err();
            assert!(
                matches!(&error, ValidationError::Rule { field, .. } if field.ends_with("self.cluster.node")),
                "{error:?}"
            );
        }
        let mut tool = request();
        tool.requirements
            .labels
            .insert("self.tool.cargo".into(), "1.100".into());
        assert_eq!(tool.validate(), Ok(()));
    }

    #[test]
    fn a_good_request_is_accepted() {
        assert_eq!(request().validate(), Ok(()));
        let mut container = TaskRequest::new(
            "web",
            "test",
            "builds",
            TaskSpec::Container(ContainerSpec::new("registry.example.org/web@sha256:00")),
        );
        container.inputs = vec![
            Input::Bundle {
                digest: format!("sha256:{}", "0".repeat(64)).parse().unwrap(),
                path: Some("src".into()),
            },
            Input::Git {
                url: "https://git.example.org/team/repo.git".into(),
                commit: "a".repeat(40),
                path: None,
            },
        ];
        assert_eq!(container.validate(), Ok(()));
    }

    #[test]
    fn a_virtual_machine_has_its_name_its_image_and_room_for_a_system() {
        let image: Digest = format!("sha256:{}", "a".repeat(64)).parse().unwrap();
        let mut spec = VmSpec::new(image.clone(), "make");
        spec.env = vec![EnvVar::sensitive("API_TOKEN", "s3cr3t-value")];
        let spec = TaskSpec::VirtualMachine(spec);
        let text = serde_json::to_value(&spec).unwrap();
        assert_eq!(text["type"], "vm");
        assert_eq!(text["image"], image.to_string());
        assert_eq!(serde_json::from_value::<TaskSpec>(text).unwrap(), spec);
        assert_eq!(spec.sensitive_values(), ["s3cr3t-value"]);
        assert!(!format!("{:?}", spec.redacted()).contains("s3cr3t-value"));

        let mut wanted = TaskRequest { spec, ..request() };
        assert_eq!(wanted.validate(), Ok(()));
        wanted.requirements.memory_bytes = limits::VM_MEMORY_MIN_BYTES - 1;
        let error = wanted.validate().unwrap_err();
        assert!(error.to_string().contains("memory_bytes"), "{error}");
        wanted.requirements.memory_bytes = limits::VM_MEMORY_MIN_BYTES;

        let requirements = wanted.requirements.clone();
        let mut task = Task::new(TaskId(1), wanted, requirements, "ana", 1);
        assert_eq!(task.bundles().collect::<Vec<_>>(), [&image]);
        assert!(RunnerKind::VirtualMachine.takes(&task));
        assert!(!RunnerKind::Container.takes(&task));
        task.requirements.gpu = Some(GpuRequest {
            count: 1,
            vendor: None,
            min_memory_bytes: None,
        });
        assert!(!RunnerKind::VirtualMachine.takes(&task), "it hands no GPU");
    }

    #[test]
    fn each_rule_names_its_field() {
        let with_spec = |spec: TaskSpec| TaskRequest { spec, ..request() };
        let with_requirements = |requirements: Requirements| TaskRequest {
            requirements,
            ..request()
        };
        let process = |change: &dyn Fn(&mut ProcessSpec)| {
            let mut spec = ProcessSpec::new("cargo");
            change(&mut spec);
            with_spec(TaskSpec::Process(spec))
        };
        let cases: Vec<(&str, TaskRequest)> = vec![
            (
                "name",
                TaskRequest {
                    name: String::new(),
                    ..request()
                },
            ),
            (
                "kind",
                TaskRequest {
                    kind: "a b".into(),
                    ..request()
                },
            ),
            (
                "profile",
                TaskRequest {
                    profile: "-x".into(),
                    ..request()
                },
            ),
            ("spec.type", with_spec(TaskSpec::Unknown)),
            ("spec.command", process(&|spec| spec.command = " ".into())),
            (
                "spec.args[0]",
                process(&|spec| spec.args = vec!["a\0b".into()]),
            ),
            (
                "spec.env[0].name",
                process(&|spec| spec.env = vec![EnvVar::plain("1X", "y")]),
            ),
            (
                "spec.env[1].name",
                process(&|spec| spec.env = vec![EnvVar::plain("X", "1"), EnvVar::plain("X", "2")]),
            ),
            (
                "spec.env[0]",
                process(&|spec| {
                    spec.env = vec![EnvVar {
                        secret: Some("s".into()),
                        ..EnvVar::plain("X", "1")
                    }]
                }),
            ),
            (
                "spec.workdir",
                process(&|spec| spec.workdir = Some("../etc".into())),
            ),
            (
                "spec.workdir",
                process(&|spec| spec.workdir = Some("/etc".into())),
            ),
            (
                "spec.workdir",
                process(&|spec| spec.workdir = Some("C:\\x".into())),
            ),
            (
                "spec.image",
                with_spec(TaskSpec::Container(ContainerSpec::new("a b"))),
            ),
            (
                "inputs[0].commit",
                TaskRequest {
                    inputs: vec![Input::Git {
                        url: "https://git.example.org/r.git".into(),
                        commit: "main".into(),
                        path: None,
                    }],
                    ..request()
                },
            ),
            (
                "inputs[0].type",
                TaskRequest {
                    inputs: vec![Input::Unknown],
                    ..request()
                },
            ),
            (
                "requirements.cpu_millis",
                with_requirements(Requirements {
                    cpu_millis: 0,
                    ..Requirements::default()
                }),
            ),
            (
                "requirements.timeout_seconds",
                with_requirements(Requirements {
                    timeout_seconds: limits::TIMEOUT_MAX_SECONDS + 1,
                    ..Requirements::default()
                }),
            ),
            (
                "requirements.arch",
                with_requirements(Requirements {
                    arch: Some(Arch::Unknown),
                    ..Requirements::default()
                }),
            ),
            (
                "requirements.gpu.count",
                with_requirements(Requirements {
                    gpu: Some(GpuRequest {
                        count: 0,
                        vendor: None,
                        min_memory_bytes: None,
                    }),
                    ..Requirements::default()
                }),
            ),
            (
                "requirements.runners",
                with_requirements(Requirements {
                    runners: vec![RunnerKind::Container],
                    ..Requirements::default()
                }),
            ),
            (
                "requirements.isolation",
                with_requirements(Requirements {
                    isolation: Isolation::Unknown,
                    ..Requirements::default()
                }),
            ),
            (
                "retry",
                TaskRequest {
                    retry: RetryPolicy::Unknown,
                    ..request()
                },
            ),
            (
                "max_attempts",
                TaskRequest {
                    max_attempts: 0,
                    ..request()
                },
            ),
            (
                "max_attempts",
                TaskRequest {
                    max_attempts: limits::ATTEMPTS_MAX + 1,
                    ..request()
                },
            ),
            (
                "priority",
                TaskRequest {
                    priority: Priority::Unknown,
                    ..request()
                },
            ),
            (
                "idempotency_key",
                TaskRequest {
                    idempotency_key: Some(String::new()),
                    ..request()
                },
            ),
        ];
        for (field, request) in cases {
            let error = request.validate().expect_err(field);
            assert_eq!(error.field(), field, "{error}");
        }
    }

    #[test]
    fn sensitive_values_stay_out_of_the_read_api_and_debug_output() {
        let task = Task::new(
            TaskId(1),
            request(),
            Requirements::default(),
            "operator",
            10,
        );
        let shown = serde_json::to_string(&task.redacted()).unwrap();
        assert!(!shown.contains("s3cr3t-value"), "{shown}");
        assert!(shown.contains(REDACTED));
        assert!(
            shown.contains("registry-token"),
            "a secret's name is not secret"
        );
        assert!(!format!("{:?}", task.spec).contains("s3cr3t-value"));
        assert_eq!(task.spec.sensitive_values(), vec!["s3cr3t-value"]);
        assert_eq!(task.spec.secrets(), vec!["registry-token"]);
        // What the machine gets keeps the value.
        assert!(serde_json::to_string(&task.spec)
            .unwrap()
            .contains("s3cr3t-value"));
    }

    #[test]
    fn a_digest_is_checked_before_anything_runs() {
        let good = format!("sha256:{}", "ab".repeat(32));
        let digest: Digest = good.parse().unwrap();
        assert_eq!(
            serde_json::to_string(&digest).unwrap(),
            format!("\"{good}\"")
        );
        assert!(serde_json::from_str::<Digest>("\"sha256:xyz\"").is_err());
        assert!(format!("sha256:{}", "AB".repeat(32))
            .parse::<Digest>()
            .is_err());
        let tampered = "cd".repeat(32);
        let error = digest.verify_sha256(&tampered).unwrap_err();
        assert_eq!(error.actual, tampered);
        assert!(error.to_string().contains("does not match"));
    }

    #[test]
    fn unknown_kinds_from_a_newer_peer_are_read_and_refused() {
        let spec: TaskSpec = serde_json::from_str(r#"{"type": "wasm", "module": "x"}"#).unwrap();
        assert_eq!(spec, TaskSpec::Unknown);
        let input: Input = serde_json::from_str(r#"{"type": "torrent"}"#).unwrap();
        assert_eq!(input, Input::Unknown);
        let state: TaskState = serde_json::from_str("\"paused\"").unwrap();
        assert_eq!(state, TaskState::Unknown);
        assert!(!state.is_final());
        let priority: Priority = serde_json::from_str("\"urgent\"").unwrap();
        assert_eq!(priority, Priority::Unknown);
    }

    #[test]
    fn a_minimal_request_reads_with_defaults() {
        let request: TaskRequest = serde_json::from_str(
            r#"{"name": "t", "kind": "build", "profile": "builds",
                "spec": {"type": "process", "command": "make"}}"#,
        )
        .unwrap();
        assert_eq!(request.retry, RetryPolicy::Never);
        assert_eq!(request.max_attempts, limits::ATTEMPTS_DEFAULT);
        assert_eq!(request.priority, Priority::Normal);
        assert_eq!(request.requirements, Requirements::default());
        assert_eq!(request.validate(), Ok(()));
    }

    #[test]
    fn waiting_reasons_are_cut_and_only_change_the_version_when_they_change() {
        let task = Task::new(TaskId(1), request(), Requirements::default(), "op", 10);
        let waiting = task.with_waiting(Some(&"x".repeat(5000)), 11);
        assert_eq!(
            waiting.waiting.as_ref().unwrap().len(),
            limits::REASON_MAX_BYTES
        );
        assert_eq!(waiting.version, 2);
        let same = waiting.with_waiting(Some(&"x".repeat(5000)), 12);
        assert_eq!(same.version, 2);
        assert_eq!(same.with_waiting(None, 13).version, 3);
    }

    /// A task keeps one refusal per machine, the newest, and a bounded
    /// number of them; a task stored before they existed reads with none.
    #[test]
    fn refusals_are_kept_one_per_machine_and_bounded() {
        let mut task = Task::new(TaskId(1), request(), Requirements::default(), "op", 10);
        let refusal = |machine: u64, at_unix: u64| MachineRefusal {
            machine: MachineId(machine),
            incarnation: 1,
            kind: RefusalKind::InputUnavailable,
            message: "x".repeat(5000),
            at_unix,
        };
        task.remember(refusal(1, 10));
        task.remember(refusal(1, 20));
        assert_eq!(task.refusals.len(), 1);
        assert_eq!(task.refusals[0].at_unix, 20);
        assert_eq!(task.refusals[0].message.len(), limits::REASON_MAX_BYTES);
        for machine in 2..=(limits::REFUSALS_KEPT as u64 + 5) {
            task.remember(refusal(machine, 30));
        }
        assert_eq!(task.refusals.len(), limits::REFUSALS_KEPT);
        assert!(task.refusals.iter().all(|kept| kept.machine.0 > 5));

        let mut stored = serde_json::to_value(&task).unwrap();
        let fields = stored.as_object_mut().unwrap();
        fields.remove("refusals");
        fields.remove("runs");
        let old: Task = serde_json::from_value(stored).unwrap();
        assert!(old.refusals.is_empty());
        assert_eq!(old.runs, 0);
    }

    #[test]
    fn states_say_whether_they_are_final() {
        let finals = [
            TaskState::Succeeded,
            TaskState::Failed,
            TaskState::AttemptsExhausted,
            TaskState::Cancelled,
            TaskState::CancelUncertain,
        ];
        for state in finals {
            assert!(state.is_final(), "{state}");
        }
        for state in [
            TaskState::Queued,
            TaskState::Reserved,
            TaskState::Dispatched,
            TaskState::Running,
            TaskState::Uncertain,
            TaskState::Cancelling,
            TaskState::AttemptUncertain,
        ] {
            assert!(!state.is_final(), "{state}");
            let json = serde_json::to_string(&state).unwrap();
            assert_eq!(json, format!("\"{}\"", state.slug()));
        }
    }
}
