//! The operator's policy: the `[pool]` section of the configuration and
//! its profiles, which say what may run on the pool and how big.
//!
//! Submitting a task is remote execution of a command, so every task names
//! a profile, and a profile only allows what the operator wrote down:
//! commands or images, the most it may ask for, the operator labels the
//! machines it uses must have, and the secrets it may refer to. Running
//! any command at all needs a profile that says `free_form = true`.

use super::machine::{Power, Resting, RunnerKind};
use super::task::{
    steers_program, Digest, Isolation, NetworkAccess, Requirements, TaskRequest, TaskSpec,
};
use super::timing::Timing;
use super::validate::{limits, validate_name, validate_operator_labels, ValidationError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// `[pool]`: whether the pool is on, its clocks, and its profiles. Off by
/// default.
///
/// ```toml
/// [pool]
/// enabled = true
///
/// [pool.timing]
/// lease_seconds = 45
///
/// [pool.profiles.builds]
/// commands = ["cargo", "make"]
/// max_cpu_millis = 8000
/// max_memory_bytes = 17179869184
/// machine_labels = { trust = "builds" }
/// ```
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::PoolSettings;
///
/// let off: PoolSettings = toml::from_str("").unwrap();
/// assert!(!off.enabled);
/// let on: PoolSettings = toml::from_str(
///     "enabled = true\n[profiles.builds]\ncommands = [\"cargo\"]\n",
/// )
/// .unwrap();
/// assert!(on.validate().is_ok());
/// assert!(on.profiles["builds"].commands.contains(&"cargo".to_string()));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PoolSettings {
    /// Whether the pool's routes answer and the scheduler runs.
    pub enabled: bool,
    /// `[pool.timing]`: the pool's clocks.
    pub timing: Timing,
    /// Most output kept per task, in bytes.
    pub task_log_bytes: u64,
    /// Most bytes of artifacts kept per task (ADR 29).
    pub artifact_bytes: u64,
    /// Largest input bundle the server keeps, in bytes.
    pub bundle_bytes: u64,
    /// Most bytes of all input bundles together.
    pub bundles_total_bytes: u64,
    /// How many days a bundle nobody uses is kept.
    pub bundle_days: u64,
    /// How long an enrolment token is valid when its creator does not say.
    pub enrolment_ttl_seconds: u64,
    /// `[pool.profiles.<name>]`: what may run.
    pub profiles: BTreeMap<String, Profile>,
    /// `[pool.install]`: the one-line installers (ADR 43).
    pub install: super::InstallSettings,
    /// `[pool.power]`: batteries and heat.
    pub power: PowerSettings,
    /// `[pool.upgrade]`: the upgrades of the machines' agents.
    pub upgrade: super::UpgradeSettings,
}

impl Default for PoolSettings {
    fn default() -> Self {
        PoolSettings {
            enabled: false,
            timing: Timing::default(),
            task_log_bytes: limits::TASK_LOG_DEFAULT_BYTES,
            artifact_bytes: super::TASK_ARTIFACT_DEFAULT_BYTES,
            bundle_bytes: super::BUNDLE_DEFAULT_BYTES,
            bundles_total_bytes: super::BUNDLES_DEFAULT_TOTAL_BYTES,
            bundle_days: super::BUNDLE_DEFAULT_DAYS,
            enrolment_ttl_seconds: limits::ENROLMENT_TTL_DEFAULT_SECONDS,
            profiles: BTreeMap::new(),
            install: super::InstallSettings::default(),
            power: PowerSettings::default(),
            upgrade: super::UpgradeSettings::default(),
        }
    }
}

impl PoolSettings {
    /// Checks the clocks, the limits and every profile.
    ///
    /// # Errors
    ///
    /// A sentence that names the key at fault.
    pub fn validate(&self) -> Result<(), String> {
        self.timing.validate().map_err(|error| error.to_string())?;
        if self.task_log_bytes < limits::LOG_CHUNK_MAX_BYTES as u64 {
            return Err(format!(
                "pool.task_log_bytes must be at least {}",
                limits::LOG_CHUNK_MAX_BYTES
            ));
        }
        if self.artifact_bytes < super::ARTIFACT_PIECE_MAX_BYTES as u64 {
            return Err(format!(
                "pool.artifact_bytes must be at least {}",
                super::ARTIFACT_PIECE_MAX_BYTES
            ));
        }
        for (key, value) in [
            ("bundle_bytes", self.bundle_bytes),
            ("bundles_total_bytes", self.bundles_total_bytes),
        ] {
            if value < super::BUNDLE_PIECE_MAX_BYTES as u64 {
                return Err(format!(
                    "pool.{key} must be at least {}",
                    super::BUNDLE_PIECE_MAX_BYTES
                ));
            }
        }
        if self.bundle_days == 0 {
            return Err("pool.bundle_days must be at least 1".to_string());
        }
        if !(limits::ENROLMENT_TTL_MIN_SECONDS..=limits::ENROLMENT_TTL_MAX_SECONDS)
            .contains(&self.enrolment_ttl_seconds)
        {
            return Err(format!(
                "pool.enrolment_ttl_seconds must be between {} and {}",
                limits::ENROLMENT_TTL_MIN_SECONDS,
                limits::ENROLMENT_TTL_MAX_SECONDS
            ));
        }
        self.install.validate()?;
        self.power.validate()?;
        self.upgrade.validate()?;
        // The version asked for is the installers', checked as theirs.
        if self.upgrade.mode != super::UpgradeMode::Off && !self.install.enabled {
            return Err("pool.upgrade needs pool.install.enabled = true".to_string());
        }
        for (name, profile) in &self.profiles {
            validate_name("profile", name)
                .and_then(|()| profile.validate())
                .map_err(|error| format!("pool.profiles.{name}: {error}"))?;
        }
        Ok(())
    }

    /// The profile named `name`.
    ///
    /// # Errors
    ///
    /// [`PolicyError::UnknownProfile`] when there is none.
    pub fn profile(&self, name: &str) -> Result<&Profile, PolicyError> {
        self.profiles
            .get(name)
            .ok_or_else(|| PolicyError::UnknownProfile {
                name: name.to_string(),
            })
    }
}

/// One `[pool.profiles.<name>]`: what tasks submitted under it may do.
///
/// Every limit is a most; a profile without `commands`, `images`,
/// `vm_images` or `free_form` allows nothing to run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
pub struct Profile {
    /// The programs a process task may run, compared exactly with its
    /// `command`.
    pub commands: Vec<String>,
    /// The images a container task may use: exact references, or prefixes
    /// ending in `*` (`registry.example.org/team/*`).
    pub images: Vec<String>,
    /// The images a virtual machine task may start from, by the digest of
    /// their files (`sha256:` and 64 hexadecimal digits).
    pub vm_images: Vec<Digest>,
    /// Whether any command or image may run. Remote execution of anything:
    /// only for profiles the operator keeps to trusted callers.
    pub free_form: bool,
    /// The runners its tasks may use; empty allows every runner.
    pub runners: Vec<RunnerKind>,
    /// The most processor time a task may ask for, in thousandths.
    pub max_cpu_millis: Option<u64>,
    /// The most memory.
    pub max_memory_bytes: Option<u64>,
    /// The most scratch disk.
    pub max_disk_bytes: Option<u64>,
    /// The most GPUs (none unless set).
    pub max_gpus: u32,
    /// The longest time limit.
    pub max_timeout_seconds: Option<u64>,
    /// Operator labels every machine that runs its tasks must have. Added
    /// to each task's required labels; labels under `self.` are refused,
    /// since machines announce them.
    pub machine_labels: BTreeMap<String, String>,
    /// The label keys its tasks may require or prefer, besides its
    /// `machine_labels`; `None` allows any. Lets an operator keep a profile
    /// from choosing machines by labels it was not meant to use.
    pub allowed_labels: Option<Vec<String>>,
    /// The secrets its tasks may refer to, by name.
    pub secrets: Vec<String>,
    /// `required` makes every task of the profile require its limits
    /// enforced, whatever it asks.
    pub isolation: Option<Isolation>,
    /// Whether its tasks may use the network (they may unless `false`).
    pub network: Option<bool>,
    /// Whether its tasks may run on phones: `never` (the default),
    /// `allowed` or `only`. With `max_cpu_millis` and the other limits,
    /// `allowed` in a profile of small tasks gives phones only small work.
    pub phones: PhoneUse,
}

/// Whether a task may run on a phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PhoneUse {
    /// On other machines only.
    #[default]
    Never,
    /// On phones and other machines.
    Allowed,
    /// On phones only.
    Only,
}

/// Which machines `[pool.power]` rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PowerScope {
    /// Phones only.
    #[default]
    Phones,
    /// Phones, and every machine that reports a battery.
    Battery,
}

/// What a machine running on its battery may be given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OnBattery {
    /// No new task.
    #[default]
    Refuse,
    /// Tasks, while its charge is above `min_battery_percent`.
    Allow,
}

/// How far a temperature has to fall below the limit before a machine that
/// reached it takes work again, in degrees.
const COOLING_MARGIN: i32 = 3;

/// How far a charge has to rise above the least before a machine that fell
/// under it takes work again, in percent.
const CHARGE_MARGIN: u8 = 5;

/// `[pool.power]`: when a machine's battery or heat keeps new tasks away
/// from it. What it already runs goes on.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::{Power, PowerSettings, Resting};
///
/// let rules = PowerSettings::default();
/// let at = |celsius: i32| Power {
///     temperature_millicelsius: Some(celsius * 1000),
///     ..Power::default()
/// };
/// let hot = rules.resting(Resting::default(), Some(&at(45)));
/// assert!(hot.hot);
/// // Not until it is 3 degrees under the limit again.
/// assert!(rules.resting(hot, Some(&at(43))).hot);
/// assert!(!rules.resting(hot, Some(&at(42))).hot);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PowerSettings {
    /// Which machines these rules are for.
    pub apply_to: PowerScope,
    /// Whether an unplugged one takes work.
    pub on_battery: OnBattery,
    /// The charge under which it takes none, plugged in or not.
    pub min_battery_percent: u8,
    /// The temperature from which it takes none.
    pub max_temperature_celsius: u8,
}

impl Default for PowerSettings {
    fn default() -> Self {
        PowerSettings {
            apply_to: PowerScope::Phones,
            on_battery: OnBattery::Refuse,
            min_battery_percent: 20,
            max_temperature_celsius: 45,
        }
    }
}

impl PowerSettings {
    /// Checks the limits.
    ///
    /// # Errors
    ///
    /// A sentence that names the key at fault.
    pub fn validate(&self) -> Result<(), String> {
        if self.min_battery_percent > 100 {
            return Err("pool.power.min_battery_percent must be at most 100".to_string());
        }
        if !(20..=100).contains(&self.max_temperature_celsius) {
            return Err(
                "pool.power.max_temperature_celsius must be between 20 and 100".to_string(),
            );
        }
        Ok(())
    }

    /// The limits a machine that was resting from `before` is resting from
    /// after it reported `power`. A throttled machine is hot. The same
    /// report again gives the same answer.
    #[must_use]
    pub fn resting(&self, before: Resting, power: Option<&Power>) -> Resting {
        let Some(power) = power else {
            return Resting::default();
        };
        let max = i32::from(self.max_temperature_celsius);
        Resting {
            hot: power.throttled
                || power.temperature_millicelsius.is_some_and(|t| {
                    t >= max * 1000 || (before.hot && t > (max - COOLING_MARGIN) * 1000)
                }),
            low: power.battery_percent.is_some_and(|percent| {
                percent < self.min_battery_percent
                    || (before.low && percent < self.enough_battery_percent())
            }),
        }
    }

    /// The charge from which a machine that fell under
    /// `min_battery_percent` takes work again.
    #[must_use]
    pub fn enough_battery_percent(&self) -> u8 {
        self.min_battery_percent
            .saturating_add(CHARGE_MARGIN)
            .min(100)
    }
}

/// Why a task was refused by its profile.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PolicyError {
    /// No profile has that name.
    #[error("no profile is named \"{name}\"")]
    UnknownProfile {
        /// The name.
        name: String,
    },
    /// The command is not one the profile allows.
    #[error("the profile does not allow the command \"{command}\"")]
    Command {
        /// The command.
        command: String,
    },
    /// The image is not one the profile allows.
    #[error("the profile does not allow the image \"{image}\"")]
    Image {
        /// The image.
        image: String,
    },
    /// The runner is not one the profile allows.
    #[error("the profile does not allow the {runner} runner")]
    Runner {
        /// The runner.
        runner: RunnerKind,
    },
    /// The task asks for more than the profile allows.
    #[error("{field} is more than the profile allows ({max})")]
    TooMuch {
        /// What it asks too much of.
        field: &'static str,
        /// The most allowed.
        max: u64,
    },
    /// The task refers to a secret the profile does not allow.
    #[error("the profile does not allow the secret \"{name}\"")]
    Secret {
        /// The secret.
        name: String,
    },
    /// The task requires a label with another value than the profile's.
    #[error("the label {key} must be \"{wanted}\" under this profile")]
    Label {
        /// The label.
        key: String,
        /// The profile's value.
        wanted: String,
    },
    /// The task requires or prefers a label the profile does not allow.
    #[error("the profile does not allow tasks to choose machines by the label {key}")]
    LabelNotAllowed {
        /// The label.
        key: String,
    },
    /// The task wants the network and the profile forbids it.
    #[error("the profile does not allow network access")]
    Network,
    /// A process task sets a variable that chooses which program starts or
    /// what it loads, and the profile is not `free_form`.
    #[error(
        "the profile does not allow the variable {name}: it can make the process start or load \
         another program than the one allowed; only a free_form profile allows it"
    )]
    Variable {
        /// The variable.
        name: String,
    },
}

fn image_allowed(pattern: &str, image: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => image.starts_with(prefix),
        None => pattern == image,
    }
}

impl Profile {
    /// Checks the profile itself: runners known, labels the operator's own,
    /// secret names valid, maxima above zero.
    ///
    /// # Errors
    ///
    /// The first [`ValidationError`] found.
    pub fn validate(&self) -> Result<(), ValidationError> {
        for (index, runner) in self.runners.iter().enumerate() {
            if *runner == RunnerKind::Unknown {
                return Err(ValidationError::Unknown {
                    field: format!("runners[{index}]"),
                });
            }
        }
        validate_operator_labels("machine_labels", &self.machine_labels)?;
        let allowed: BTreeMap<String, String> = self
            .allowed_labels
            .iter()
            .flatten()
            .map(|key| (key.clone(), String::new()))
            .collect();
        super::validate::validate_labels("allowed_labels", &allowed)?;
        for (index, secret) in self.secrets.iter().enumerate() {
            validate_name(&format!("secrets[{index}]"), secret)?;
        }
        for (index, command) in self.commands.iter().enumerate() {
            if command.trim().is_empty() {
                return Err(ValidationError::Empty {
                    field: format!("commands[{index}]"),
                });
            }
        }
        for (index, image) in self.images.iter().enumerate() {
            if image.trim().is_empty() || image == "*" {
                return Err(ValidationError::Rule {
                    field: format!("images[{index}]"),
                    rule: "must name an image or a prefix; use free_form to allow any".into(),
                });
            }
        }
        if self.isolation == Some(Isolation::Unknown) {
            return Err(ValidationError::Unknown {
                field: "isolation".into(),
            });
        }
        let maxima = [
            ("max_cpu_millis", self.max_cpu_millis),
            ("max_memory_bytes", self.max_memory_bytes),
            ("max_timeout_seconds", self.max_timeout_seconds),
        ];
        if let Some((field, _)) = maxima.iter().find(|(_, max)| *max == Some(0)) {
            return Err(ValidationError::OutOfRange {
                field: (*field).to_string(),
                min: 1,
                max: u64::MAX,
            });
        }
        Ok(())
    }

    /// Admits `request` under this profile: the spec, the runners, the
    /// sizes, the secrets and the network must be allowed. Returns the
    /// requirements the task runs with: the request's, with the profile's
    /// machine labels added and its isolation and network rules applied.
    ///
    /// # Errors
    ///
    /// The first [`PolicyError`] found.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::pool::{ProcessSpec, Profile, TaskRequest, TaskSpec};
    ///
    /// let builds = Profile { commands: vec!["cargo".into()], ..Profile::default() };
    /// let build = TaskRequest::new("b", "build", "builds", TaskSpec::Process(ProcessSpec::new("cargo")));
    /// assert!(builds.admit(&build).is_ok());
    /// let shell = TaskRequest::new("s", "x", "builds", TaskSpec::Process(ProcessSpec::new("sh")));
    /// assert!(builds.admit(&shell).is_err());
    /// ```
    pub fn admit(&self, request: &TaskRequest) -> Result<Requirements, PolicyError> {
        if !self.free_form {
            match &request.spec {
                TaskSpec::Process(process) => {
                    if !self.commands.contains(&process.command) {
                        return Err(PolicyError::Command {
                            command: process.command.clone(),
                        });
                    }
                    // `PATH=.` or `LD_PRELOAD` would run another program
                    // under the allowed name.
                    if let Some(var) = process.env.iter().find(|var| steers_program(&var.name)) {
                        return Err(PolicyError::Variable {
                            name: var.name.clone(),
                        });
                    }
                }
                TaskSpec::Container(container) => {
                    let allowed = self
                        .images
                        .iter()
                        .any(|pattern| image_allowed(pattern, &container.image));
                    if !allowed {
                        return Err(PolicyError::Image {
                            image: container.image.clone(),
                        });
                    }
                }
                TaskSpec::VirtualMachine(vm) => {
                    if !self.vm_images.contains(&vm.image) {
                        return Err(PolicyError::Image {
                            image: vm.image.to_string(),
                        });
                    }
                }
                TaskSpec::Unknown => {
                    return Err(PolicyError::Command {
                        command: "unknown".into(),
                    })
                }
            }
        }
        let mut requirements = request.requirements.clone();
        if !self.runners.is_empty() {
            if let Some(runner) = requirements
                .runners
                .iter()
                .find(|runner| !self.runners.contains(runner))
            {
                return Err(PolicyError::Runner { runner: *runner });
            }
            if requirements.runners.is_empty() {
                requirements.runners.clone_from(&self.runners);
            }
        }
        let sizes = [
            (
                "requirements.cpu_millis",
                requirements.cpu_millis,
                self.max_cpu_millis,
            ),
            (
                "requirements.memory_bytes",
                requirements.memory_bytes,
                self.max_memory_bytes,
            ),
            (
                "requirements.disk_bytes",
                requirements.disk_bytes,
                self.max_disk_bytes,
            ),
            (
                "requirements.timeout_seconds",
                requirements.timeout_seconds,
                self.max_timeout_seconds,
            ),
            (
                "requirements.gpu.count",
                u64::from(requirements.gpu_count()),
                Some(u64::from(self.max_gpus)),
            ),
        ];
        for (field, asked, max) in sizes {
            if let Some(max) = max {
                if asked > max {
                    return Err(PolicyError::TooMuch { field, max });
                }
            }
        }
        if let Some(name) = request
            .spec
            .secrets()
            .into_iter()
            .find(|name| !self.secrets.iter().any(|allowed| allowed == name))
        {
            return Err(PolicyError::Secret {
                name: name.to_string(),
            });
        }
        if let Some(allowed) = &self.allowed_labels {
            if let Some(key) = requirements
                .labels
                .keys()
                .chain(requirements.preferred_labels.keys())
                .find(|key| !allowed.contains(key) && !self.machine_labels.contains_key(*key))
            {
                return Err(PolicyError::LabelNotAllowed { key: key.clone() });
            }
        }
        for (key, wanted) in &self.machine_labels {
            match requirements.labels.get(key) {
                Some(asked) if asked != wanted => {
                    return Err(PolicyError::Label {
                        key: key.clone(),
                        wanted: wanted.clone(),
                    })
                }
                _ => {
                    requirements.labels.insert(key.clone(), wanted.clone());
                }
            }
        }
        if self.network == Some(false) {
            if requirements.network == NetworkAccess::Allowed {
                return Err(PolicyError::Network);
            }
            requirements.network = NetworkAccess::None;
        }
        if self.isolation == Some(Isolation::Required) {
            requirements.isolation = Isolation::Required;
        }
        requirements.phones = self.phones;
        Ok(requirements)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::{ContainerSpec, EnvVar, GpuRequest, ProcessSpec, VmSpec};

    fn process(command: &str) -> TaskRequest {
        TaskRequest::new(
            "t",
            "build",
            "builds",
            TaskSpec::Process(ProcessSpec::new(command)),
        )
    }

    fn container(image: &str) -> TaskRequest {
        TaskRequest::new(
            "t",
            "build",
            "builds",
            TaskSpec::Container(ContainerSpec::new(image)),
        )
    }

    fn builds() -> Profile {
        Profile {
            commands: vec!["cargo".into()],
            images: vec![
                "registry.example.org/ci:1".into(),
                "registry.example.org/team/*".into(),
            ],
            max_cpu_millis: Some(4000),
            max_memory_bytes: Some(8 << 30),
            machine_labels: [("trust".to_string(), "builds".to_string())].into(),
            secrets: vec!["registry-token".into()],
            ..Profile::default()
        }
    }

    #[test]
    fn only_what_the_profile_names_may_run() {
        let profile = builds();
        assert!(profile.admit(&process("cargo")).is_ok());
        assert_eq!(
            profile.admit(&process("/bin/sh")),
            Err(PolicyError::Command {
                command: "/bin/sh".into()
            })
        );
        assert!(profile
            .admit(&container("registry.example.org/ci:1"))
            .is_ok());
        assert!(profile
            .admit(&container("registry.example.org/team/web:2"))
            .is_ok());
        assert!(profile
            .admit(&container("registry.example.org/ci:2"))
            .is_err());
        assert!(profile
            .admit(&container("registry.example.org/other/x"))
            .is_err());
        // Free-form commands need a profile that says so.
        let open = Profile {
            free_form: true,
            ..Profile::default()
        };
        assert!(open.admit(&process("/bin/sh")).is_ok());
        assert!(Profile::default().admit(&process("cargo")).is_err());
    }

    /// An allowed command name cannot be made to start another program
    /// through the variables that choose it or what it loads.
    #[test]
    fn an_allowed_command_cannot_be_steered_to_another_program() {
        let profile = builds();
        for name in [
            "PATH",
            "Path",
            "LD_PRELOAD",
            "LD_LIBRARY_PATH",
            "DYLD_INSERT_LIBRARIES",
            "PATHEXT",
            "ComSpec",
            "GCONV_PATH",
        ] {
            let mut steered = process("cargo");
            let TaskSpec::Process(spec) = &mut steered.spec else {
                unreachable!()
            };
            spec.env = vec![EnvVar::plain(name, ".")];
            assert_eq!(
                profile.admit(&steered),
                Err(PolicyError::Variable { name: name.into() }),
                "{name}"
            );
            // A free-form profile runs anything anyway.
            let open = Profile {
                free_form: true,
                ..Profile::default()
            };
            assert!(open.admit(&steered).is_ok(), "{name}");
        }
        let mut plain = process("cargo");
        let TaskSpec::Process(spec) = &mut plain.spec else {
            unreachable!()
        };
        spec.env = vec![EnvVar::plain("RUST_LOG", "info")];
        assert!(profile.admit(&plain).is_ok());
        // Inside a container these variables reach the container only.
        let mut image = container("registry.example.org/ci:1");
        let TaskSpec::Container(spec) = &mut image.spec else {
            unreachable!()
        };
        spec.env = vec![EnvVar::plain("LD_LIBRARY_PATH", "/opt/lib")];
        assert!(profile.admit(&image).is_ok());
    }

    #[test]
    fn a_virtual_machine_starts_only_from_an_image_the_profile_names() {
        let digest =
            |digit: &str| -> Digest { format!("sha256:{}", digit.repeat(64)).parse().unwrap() };
        let task = |image: Digest| {
            let spec = TaskSpec::VirtualMachine(VmSpec::new(image, "cargo"));
            TaskRequest::new("t", "build", "builds", spec)
        };
        let profile: Profile =
            toml::from_str(&format!("vm_images = [\"{}\"]", digest("a"))).unwrap();
        assert!(profile.admit(&task(digest("a"))).is_ok());
        assert_eq!(
            profile.admit(&task(digest("b"))),
            Err(PolicyError::Image {
                image: digest("b").to_string()
            })
        );
        // A command the profile allows says nothing about an image.
        assert!(builds().admit(&task(digest("a"))).is_err());
        assert!(toml::from_str::<Profile>("vm_images = [\"alpine\"]").is_err());
    }

    #[test]
    fn sizes_secrets_runners_and_network_are_bounded() {
        let profile = builds();
        let mut big = process("cargo");
        big.requirements.cpu_millis = 4001;
        assert_eq!(
            profile.admit(&big),
            Err(PolicyError::TooMuch {
                field: "requirements.cpu_millis",
                max: 4000
            })
        );
        let mut gpu = process("cargo");
        gpu.requirements.gpu = Some(GpuRequest {
            count: 1,
            vendor: None,
            min_memory_bytes: None,
        });
        assert!(matches!(
            profile.admit(&gpu),
            Err(PolicyError::TooMuch { .. })
        ));

        let mut secret = process("cargo");
        if let TaskSpec::Process(spec) = &mut secret.spec {
            spec.env = vec![EnvVar::secret("TOKEN", "deploy-key")];
        }
        assert_eq!(
            profile.admit(&secret),
            Err(PolicyError::Secret {
                name: "deploy-key".into()
            })
        );
        if let TaskSpec::Process(spec) = &mut secret.spec {
            spec.env = vec![EnvVar::secret("TOKEN", "registry-token")];
        }
        assert!(profile.admit(&secret).is_ok());

        let processes_only = Profile {
            runners: vec![RunnerKind::Process],
            ..builds()
        };
        let mut wants_container = process("cargo");
        wants_container.requirements.runners = vec![RunnerKind::Process, RunnerKind::Container];
        assert!(processes_only.admit(&wants_container).is_err());
        let admitted = processes_only.admit(&process("cargo")).unwrap();
        assert_eq!(admitted.runners, vec![RunnerKind::Process]);

        let offline = Profile {
            network: Some(false),
            ..builds()
        };
        assert_eq!(offline.admit(&process("cargo")), Err(PolicyError::Network));
        let mut sealed = process("cargo");
        sealed.requirements.network = NetworkAccess::None;
        assert!(offline.admit(&sealed).is_ok());
    }

    #[test]
    fn the_profile_adds_its_labels_and_isolation() {
        let strict = Profile {
            isolation: Some(Isolation::Required),
            ..builds()
        };
        let admitted = strict.admit(&process("cargo")).unwrap();
        assert_eq!(admitted.isolation, Isolation::Required);
        assert_eq!(
            admitted.labels.get("trust").map(String::as_str),
            Some("builds")
        );
        let mut elsewhere = process("cargo");
        elsewhere
            .requirements
            .labels
            .insert("trust".into(), "anything".into());
        assert!(matches!(
            strict.admit(&elsewhere),
            Err(PolicyError::Label { .. })
        ));
    }

    /// C3: a profile may list the labels its tasks choose machines by.
    #[test]
    fn a_profile_may_limit_the_labels_its_tasks_choose_by() {
        let limited = Profile {
            allowed_labels: Some(vec!["zone".into(), "self.tool.cargo".into()]),
            ..builds()
        };
        let mut fine = process("cargo");
        fine.requirements
            .labels
            .insert("self.tool.cargo".into(), "1.100".into());
        fine.requirements
            .preferred_labels
            .insert("zone".into(), "a".into());
        // Its own machine label is always allowed.
        fine.requirements
            .labels
            .insert("trust".into(), "builds".into());
        assert!(limited.admit(&fine).is_ok());
        for preferred in [false, true] {
            let mut other = process("cargo");
            let labels = if preferred {
                &mut other.requirements.preferred_labels
            } else {
                &mut other.requirements.labels
            };
            labels.insert("gpu.room".into(), "b".into());
            assert_eq!(
                limited.admit(&other),
                Err(PolicyError::LabelNotAllowed {
                    key: "gpu.room".into()
                })
            );
        }
        assert!(Profile {
            allowed_labels: Some(vec![String::new()]),
            ..builds()
        }
        .validate()
        .is_err());
    }

    #[test]
    fn a_profile_may_not_trust_what_machines_announce() {
        let trusting = Profile {
            machine_labels: [("self.trust".to_string(), "yes".to_string())].into(),
            ..Profile::default()
        };
        assert!(trusting.validate().is_err());
        let any_image = Profile {
            images: vec!["*".into()],
            ..Profile::default()
        };
        assert!(any_image.validate().is_err());
        assert!(builds().validate().is_ok());
    }

    #[test]
    fn settings_are_checked_and_profiles_found_by_name() {
        let settings: PoolSettings = toml::from_str(
            r#"
            enabled = true
            [timing]
            heartbeat_seconds = 5
            lease_seconds = 30
            [profiles.builds]
            commands = ["cargo"]
            machine_labels = { trust = "builds" }
            "#,
        )
        .unwrap();
        assert_eq!(settings.timing.heartbeat_seconds, 5);
        assert_eq!(settings.enrolment_ttl_seconds, 900);
        assert_eq!(settings.validate(), Ok(()));
        assert!(settings.profile("builds").is_ok());
        assert_eq!(
            settings.profile("other"),
            Err(PolicyError::UnknownProfile {
                name: "other".into()
            })
        );
        let broken: PoolSettings =
            toml::from_str("[profiles.\"a b\"]\ncommands = [\"x\"]\n").unwrap();
        assert!(broken.validate().is_err());
        let short_lease: PoolSettings = toml::from_str("[timing]\nlease_seconds = 5\n").unwrap();
        assert!(short_lease.validate().is_err());
        assert!(toml::from_str::<PoolSettings>("enable = true\n").is_err());
    }

    #[test]
    fn the_profile_says_whether_phones_take_its_tasks() {
        let mut request = process("cargo");
        // What a request says does not widen the profile.
        request.requirements.phones = PhoneUse::Only;
        assert_eq!(builds().admit(&request).unwrap().phones, PhoneUse::Never);
        for (written, phones) in [("allowed", PhoneUse::Allowed), ("only", PhoneUse::Only)] {
            let profile: Profile =
                toml::from_str(&format!("commands = [\"cargo\"]\nphones = \"{written}\"\n"))
                    .unwrap();
            assert_eq!(profile.admit(&process("cargo")).unwrap().phones, phones);
        }
        assert!(toml::from_str::<Profile>("phones = \"sometimes\"\n").is_err());
    }

    #[test]
    fn the_power_rules_are_checked_and_have_a_margin() {
        let rules: PoolSettings = toml::from_str(
            "[power]\napply_to = \"battery\"\non_battery = \"allow\"\nmin_battery_percent = 30\n",
        )
        .unwrap();
        rules.validate().unwrap();
        assert_eq!(rules.power.apply_to, PowerScope::Battery);
        assert_eq!(rules.power.max_temperature_celsius, 45);
        let charge = |percent| Power {
            battery_percent: Some(percent),
            ..Power::default()
        };
        let low = rules.power.resting(Resting::default(), Some(&charge(29)));
        assert!(low.low);
        assert!(rules.power.resting(low, Some(&charge(34))).low);
        assert!(!rules.power.resting(low, Some(&charge(35))).low);
        assert!(
            !rules
                .power
                .resting(Resting::default(), Some(&charge(30)))
                .low
        );
        for wrong in [
            "[power]\nmin_battery_percent = 101\n",
            "[power]\nmax_temperature_celsius = 5\n",
        ] {
            let settings: PoolSettings = toml::from_str(wrong).unwrap();
            assert!(settings.validate().is_err(), "{wrong}");
        }
    }
}
