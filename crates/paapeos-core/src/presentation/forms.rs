//! What a person types into the forms of a screen, read back into the
//! requests of the API.
//!
//! A [`Block::Form`](super::ui::Block::Form) is built by the kernel with the
//! field names below; a front end sends the values back as text, by name;
//! these functions turn them into the request the use case takes
//! ([`CreateEnrolment`](crate::api::pool::CreateEnrolment),
//! [`TaskRequest`](crate::pool::TaskRequest)) or say which field is wrong and
//! why. They hold no rule of their own beyond units and syntax: the request
//! is then checked by
//! [`TaskRequest::validate`](crate::pool::TaskRequest::validate) and by the
//! operator's profile, as every request of the API is.
//!
//! Any front end can use them: the web pages do, and a terminal or desktop
//! front end can read the same fields and send the request to the JSON API.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::presentation::forms::{task, Values};
//!
//! let mut values: Values = task::defaults();
//! values.insert(task::NAME.into(), "nightly".into());
//! values.insert(task::KIND.into(), "build".into());
//! values.insert(task::PROFILE.into(), "builds".into());
//! values.insert(task::COMMAND.into(), "cargo".into());
//! values.insert(task::ARGS.into(), "build\n--release\n".into());
//! values.insert(task::CPU.into(), "1.5".into());
//! let request = task::read(&values).unwrap();
//! assert_eq!(request.requirements.cpu_millis, 1500);
//! assert_eq!(request.requirements.memory_bytes, 512 << 20);
//!
//! values.insert(task::MEMORY.into(), "lots".into());
//! let errors = task::read(&values).unwrap_err();
//! assert_eq!(errors[0].field, task::MEMORY);
//! ```

use std::collections::BTreeMap;

/// The values of a sent form, by field name.
pub type Values = BTreeMap<String, String>;

/// What is wrong with one field of a sent form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldError {
    /// The field's name; empty when the problem is about the form as a whole.
    pub field: String,
    /// What is wrong.
    pub problem: Problem,
}

impl FieldError {
    fn new(field: &str, problem: Problem) -> FieldError {
        FieldError {
            field: field.to_string(),
            problem,
        }
    }
}

/// What is wrong with a field, in words a front end translates.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Problem {
    /// It is empty and must not be.
    Required,
    /// It is not a whole number.
    WholeNumber,
    /// It is not a number of processors, such as `0.5` or `2`.
    Processors,
    /// The number is outside its range.
    Range {
        /// The smallest value.
        min: u64,
        /// The largest value.
        max: u64,
    },
    /// It is not one of the field's choices.
    Choice,
    /// A line is not in the field's format.
    Line {
        /// The line's number, from 1.
        line: usize,
        /// The format lines must have.
        format: LineFormat,
    },
    /// A rule of the request, in the kernel's words (English).
    Rule(String),
}

/// The format of the lines of a field of lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LineFormat {
    /// `KEY=VALUE`.
    Pair,
    /// `git URL COMMIT [PATH]` or `bundle sha256:DIGEST [PATH]`.
    Input,
}

/// Every field that the person left empty is `None`; anything else is its
/// text, trimmed.
fn text<'a>(values: &'a Values, name: &str) -> Option<&'a str> {
    values
        .get(name)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
}

fn required<'a>(values: &'a Values, name: &str, errors: &mut Vec<FieldError>) -> Option<&'a str> {
    let found = text(values, name);
    if found.is_none() {
        errors.push(FieldError::new(name, Problem::Required));
    }
    found
}

/// A whole number from `min` to `max`, or `default` when the field is empty.
fn number(
    values: &Values,
    name: &str,
    default: u64,
    (min, max): (u64, u64),
    errors: &mut Vec<FieldError>,
) -> u64 {
    let Some(raw) = text(values, name) else {
        return default;
    };
    match raw.parse::<u64>() {
        Ok(value) if (min..=max).contains(&value) => value,
        Ok(_) => {
            errors.push(FieldError::new(name, Problem::Range { min, max }));
            default
        }
        Err(_) => {
            errors.push(FieldError::new(name, Problem::WholeNumber));
            default
        }
    }
}

/// One of `options`, or `default` when the field is empty.
fn choice<'a>(
    values: &'a Values,
    name: &str,
    options: &[&str],
    default: &'a str,
    errors: &mut Vec<FieldError>,
) -> &'a str {
    match text(values, name) {
        None => default,
        Some(value) if options.contains(&value) => value,
        Some(_) => {
            errors.push(FieldError::new(name, Problem::Choice));
            default
        }
    }
}

/// The lines of a field that hold something, without their line breaks,
/// each with its number from 1.
fn lines<'a>(values: &'a Values, name: &str) -> Vec<(usize, &'a str)> {
    values
        .get(name)
        .map(|value| {
            value
                .split('\n')
                .map(|line| line.strip_suffix('\r').unwrap_or(line))
                .enumerate()
                .filter(|(_, line)| !line.trim().is_empty())
                .map(|(index, line)| (index + 1, line))
                .collect()
        })
        .unwrap_or_default()
}

/// `KEY=VALUE` lines, trimmed around the key and the value.
fn pairs(values: &Values, name: &str, errors: &mut Vec<FieldError>) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for (number, line) in lines(values, name) {
        match line.split_once('=') {
            Some((key, value)) if !key.trim().is_empty() => {
                found.push((key.trim().to_string(), value.trim().to_string()));
            }
            _ => errors.push(FieldError::new(
                name,
                Problem::Line {
                    line: number,
                    format: LineFormat::Pair,
                },
            )),
        }
    }
    found
}

/// The form that creates an enrolment token for a machine.
pub mod enrolment {
    use super::{number, text, FieldError, Values};
    use crate::api::pool::CreateEnrolment;
    use crate::pool::limits;

    /// How long the token is valid, in seconds; the server's default when
    /// empty.
    pub const TTL: &str = "ttl";
    /// What the token is for, for the audit log.
    pub const NOTE: &str = "note";
    /// Every field, in order.
    pub const FIELDS: [&str; 2] = [TTL, NOTE];

    /// The request the form asks for.
    ///
    /// # Errors
    ///
    /// The fields that are wrong.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::presentation::forms::{enrolment, Values};
    ///
    /// let values = Values::from([("ttl".to_string(), "900".to_string())]);
    /// assert_eq!(enrolment::read(&values).unwrap().ttl_seconds, Some(900));
    /// assert!(enrolment::read(&Values::new()).unwrap().ttl_seconds.is_none());
    /// ```
    pub fn read(values: &Values) -> Result<CreateEnrolment, Vec<FieldError>> {
        let mut errors = Vec::new();
        let ttl = text(values, TTL).map(|_| {
            number(
                values,
                TTL,
                limits::ENROLMENT_TTL_DEFAULT_SECONDS,
                (
                    limits::ENROLMENT_TTL_MIN_SECONDS,
                    limits::ENROLMENT_TTL_MAX_SECONDS,
                ),
                &mut errors,
            )
        });
        let request = CreateEnrolment {
            ttl_seconds: ttl,
            note: text(values, NOTE).map(str::to_string),
            machine: None,
        };
        if errors.is_empty() {
            if let Err(error) = request.validate() {
                errors.push(super::rule(error.field(), &error.to_string(), &FIELDS));
            }
        }
        if errors.is_empty() {
            Ok(request)
        } else {
            Err(errors)
        }
    }
}

/// The error of a rule the request broke, on the field named like the
/// request's field when the form has one, else on the form as a whole.
fn rule(field: &str, sentence: &str, fields: &[&str]) -> FieldError {
    let name = fields
        .iter()
        .find(|name| **name == field)
        .copied()
        .unwrap_or_default();
    FieldError::new(name, Problem::Rule(sentence.to_string()))
}

/// The form that submits a task to the pool.
pub mod task {
    use super::{choice, lines, number, pairs, required, text, FieldError, Problem, Values};
    use crate::pool::{
        limits, Arch, ContainerSpec, EnvVar, GpuRequest, Input, Isolation, NetworkAccess, PhoneUse,
        Priority, ProcessSpec, Requirements, RetryPolicy, TaskRequest, TaskSpec, ValidationError,
        VmSpec,
    };

    /// The task's name.
    pub const NAME: &str = "name";
    /// What kind of work it is.
    pub const KIND: &str = "kind";
    /// The operator's profile it runs under.
    pub const PROFILE: &str = "profile";
    /// What runs it: `process`, `container` or `vm`.
    pub const RUNNER: &str = "runner";
    /// The program (a process), or the program instead of the image's own.
    /// Sent as `program`: `command` is what a front end sends the form's
    /// [`Command`](crate::presentation::ui::Command) under.
    pub const COMMAND: &str = "program";
    /// The image of a container, or the digest of a virtual machine's.
    pub const IMAGE: &str = "image";
    /// The program's arguments, one on each line.
    pub const ARGS: &str = "args";
    /// Where it starts, relative to the attempt's scratch directory.
    pub const WORKDIR: &str = "workdir";
    /// `NAME=value` lines: environment values anyone who reads tasks sees.
    pub const ENV: &str = "env";
    /// `NAME=secret` lines: variables whose value is a secret the machine
    /// resolves by name.
    pub const SECRETS: &str = "secrets";
    /// `git URL COMMIT [PATH]` and `bundle sha256:DIGEST [PATH]` lines.
    pub const INPUTS: &str = "inputs";
    /// Processors, such as `0.5` or `2`.
    pub const CPU: &str = "cpu";
    /// Memory, in MiB.
    pub const MEMORY: &str = "memory";
    /// Scratch disk, in MiB.
    pub const DISK: &str = "disk";
    /// The longest it may run, in minutes.
    pub const TIMEOUT: &str = "timeout";
    /// How many GPU devices.
    pub const GPUS: &str = "gpus";
    /// The architecture it must run on; empty for any.
    pub const ARCH: &str = "arch";
    /// The operating system it must run on; empty for any.
    pub const OS: &str = "os";
    /// `key=value` lines: labels the machine must have.
    pub const LABELS: &str = "labels";
    /// `key=value` lines: labels it would rather have (only a tie-break).
    pub const PREFERRED: &str = "preferred";
    /// `best_effort` or `required`.
    pub const ISOLATION: &str = "isolation";
    /// `allowed` or `none`.
    pub const NETWORK: &str = "network";
    /// `never` or `idempotent`.
    pub const RETRY: &str = "retry";
    /// How many attempts it may get in all.
    pub const ATTEMPTS: &str = "attempts";
    /// `interactive`, `normal` or `batch`.
    pub const PRIORITY: &str = "priority";
    /// The idempotency key: the same key sent twice gives the same task.
    pub const KEY: &str = "key";

    /// Every field, in the order the form shows them.
    pub const FIELDS: [&str; 26] = [
        NAME, KIND, PROFILE, RUNNER, COMMAND, IMAGE, ARGS, WORKDIR, ENV, SECRETS, INPUTS, CPU,
        MEMORY, DISK, TIMEOUT, GPUS, ARCH, OS, LABELS, PREFERRED, ISOLATION, NETWORK, RETRY,
        ATTEMPTS, PRIORITY, KEY,
    ];

    /// The runners a task of the form can use.
    pub const RUNNERS: [&str; 3] = ["process", "container", "vm"];
    /// The values of [`ISOLATION`].
    pub const ISOLATIONS: [&str; 2] = ["best_effort", "required"];
    /// The values of [`NETWORK`].
    pub const NETWORKS: [&str; 2] = ["allowed", "none"];
    /// The values of [`RETRY`].
    pub const RETRIES: [&str; 2] = ["never", "idempotent"];
    /// The values of [`PRIORITY`].
    pub const PRIORITIES: [&str; 3] = ["interactive", "normal", "batch"];

    const MIB: u64 = 1 << 20;
    /// The most memory or disk the form takes, in MiB: 16 TiB.
    pub const MIB_MAX: u64 = 16 << 20;
    /// The most processors the form takes.
    pub const CPU_MAX: u64 = limits::CPU_CORES_MAX as u64; // u32 into u64: lossless

    /// What a new form holds: the defaults of a request.
    #[must_use]
    pub fn defaults() -> Values {
        let requirements = Requirements::default();
        let mut values = Values::new();
        values.insert(RUNNER.into(), "process".into());
        values.insert(CPU.into(), processors(requirements.cpu_millis));
        values.insert(MEMORY.into(), (requirements.memory_bytes / MIB).to_string());
        values.insert(DISK.into(), (requirements.disk_bytes / MIB).to_string());
        values.insert(
            TIMEOUT.into(),
            requirements.timeout_seconds.div_ceil(60).to_string(),
        );
        values.insert(GPUS.into(), "0".into());
        values.insert(ISOLATION.into(), "best_effort".into());
        values.insert(NETWORK.into(), "allowed".into());
        values.insert(RETRY.into(), "never".into());
        values.insert(ATTEMPTS.into(), limits::ATTEMPTS_DEFAULT.to_string());
        values.insert(PRIORITY.into(), "normal".into());
        values
    }

    /// Thousandths of a processor written as processors: `1500` is `1.5`.
    #[must_use]
    pub fn processors(millis: u64) -> String {
        let whole = millis / 1000;
        let part = millis % 1000;
        if part == 0 {
            whole.to_string()
        } else {
            format!("{whole}.{part:03}")
                .trim_end_matches('0')
                .to_string()
        }
    }

    /// Processors written as `2`, `0.5` or `1,25`, in thousandths; at most
    /// three decimals.
    fn millis(text: &str) -> Option<u64> {
        let text = text.replace(',', ".");
        let (whole, part) = text.split_once('.').unwrap_or((text.as_str(), ""));
        if (whole.is_empty() && part.is_empty())
            || part.len() > 3
            || !whole.chars().all(|c| c.is_ascii_digit())
            || !part.chars().all(|c| c.is_ascii_digit())
        {
            return None;
        }
        let whole: u64 = if whole.is_empty() {
            0
        } else {
            whole.parse().ok()?
        };
        let part: u64 = if part.is_empty() {
            0
        } else {
            format!("{part:0<3}").parse().ok()?
        };
        whole.checked_mul(1000)?.checked_add(part)
    }

    fn inputs(values: &Values, errors: &mut Vec<FieldError>) -> Vec<Input> {
        let mut found = Vec::new();
        for (number, line) in lines(values, INPUTS) {
            let words: Vec<&str> = line.split_whitespace().collect();
            let path = |index: usize| words.get(index).map(|path| (*path).to_string());
            let input = match words.as_slice() {
                ["git", url, commit] | ["git", url, commit, _] => Some(Input::Git {
                    url: (*url).to_string(),
                    commit: (*commit).to_string(),
                    path: path(3),
                }),
                ["bundle", digest] | ["bundle", digest, _] => {
                    digest.parse().ok().map(|digest| Input::Bundle {
                        digest,
                        path: path(2),
                    })
                }
                _ => None,
            };
            match input {
                Some(input) => found.push(input),
                None => errors.push(FieldError::new(
                    INPUTS,
                    Problem::Line {
                        line: number,
                        format: super::LineFormat::Input,
                    },
                )),
            }
        }
        found
    }

    /// The field of the form that holds the request's `field`, as
    /// [`ValidationError::field`](crate::pool::ValidationError::field)
    /// names it; `None` for the form as a whole. `env_count` is how many
    /// variables came from [`ENV`]; the ones after them came from
    /// [`SECRETS`].
    fn field_of(field: &str, env_count: usize) -> Option<&'static str> {
        let index = |prefix: &str| {
            field
                .strip_prefix(prefix)
                .and_then(|rest| rest.split(']').next())
                .and_then(|number| number.parse::<usize>().ok())
        };
        let found = match field {
            "name" => NAME,
            "kind" => KIND,
            "profile" => PROFILE,
            "spec.image" => IMAGE,
            "spec.command" => COMMAND,
            "spec.workdir" => WORKDIR,
            "spec.type" => RUNNER,
            "retry" => RETRY,
            "max_attempts" => ATTEMPTS,
            "priority" => PRIORITY,
            "idempotency_key" => KEY,
            "requirements.cpu_millis" => CPU,
            "requirements.memory_bytes" => MEMORY,
            "requirements.disk_bytes" => DISK,
            "requirements.timeout_seconds" => TIMEOUT,
            "requirements.arch" => ARCH,
            "requirements.os" => OS,
            "requirements.isolation" => ISOLATION,
            "requirements.network" => NETWORK,
            "requirements.runners" => RUNNER,
            _ if field.starts_with("spec.args") => ARGS,
            _ if field.starts_with("spec.env") => match index("spec.env[") {
                Some(index) if index >= env_count => SECRETS,
                _ => ENV,
            },
            _ if field.starts_with("inputs") => INPUTS,
            _ if field.starts_with("requirements.gpu") => GPUS,
            _ if field.starts_with("requirements.preferred_labels") => PREFERRED,
            _ if field.starts_with("requirements.labels") => LABELS,
            _ => return None,
        };
        Some(found)
    }

    /// The request the form asks for, checked by
    /// [`TaskRequest::validate`].
    ///
    /// # Errors
    ///
    /// Every field that is wrong in units or syntax; when those are right,
    /// the first rule of the request it breaks.
    pub fn read(values: &Values) -> Result<TaskRequest, Vec<FieldError>> {
        let mut errors = Vec::new();
        let name = required(values, NAME, &mut errors).unwrap_or_default();
        let kind = required(values, KIND, &mut errors).unwrap_or_default();
        let profile = required(values, PROFILE, &mut errors).unwrap_or_default();
        let runner = choice(values, RUNNER, &RUNNERS, "process", &mut errors);
        let args: Vec<String> = lines(values, ARGS)
            .into_iter()
            .map(|(_, line)| line.to_string())
            .collect();
        let mut env: Vec<EnvVar> = pairs(values, ENV, &mut errors)
            .iter()
            .map(|(name, value)| EnvVar::plain(name, value))
            .collect();
        let env_count = env.len();
        env.extend(
            pairs(values, SECRETS, &mut errors)
                .iter()
                .map(|(name, secret)| EnvVar::secret(name, secret)),
        );
        let spec = if runner == "container" {
            let image = required(values, IMAGE, &mut errors).unwrap_or_default();
            TaskSpec::Container(ContainerSpec {
                image: image.to_string(),
                command: text(values, COMMAND).map(str::to_string),
                args,
                env,
            })
        } else if runner == "vm" {
            let image = required(values, IMAGE, &mut errors).map(str::parse);
            let command = required(values, COMMAND, &mut errors).unwrap_or_default();
            match image {
                Some(Ok(image)) => TaskSpec::VirtualMachine(VmSpec {
                    image,
                    command: command.to_string(),
                    args,
                    env,
                }),
                Some(Err(error)) => {
                    let error: ValidationError = error;
                    errors.push(FieldError::new(IMAGE, Problem::Rule(error.to_string())));
                    TaskSpec::Unknown
                }
                None => TaskSpec::Unknown,
            }
        } else {
            let command = required(values, COMMAND, &mut errors).unwrap_or_default();
            TaskSpec::Process(ProcessSpec {
                command: command.to_string(),
                args,
                env,
                workdir: text(values, WORKDIR).map(str::to_string),
            })
        };
        let defaults = Requirements::default();
        let cpu_millis = match text(values, CPU) {
            None => defaults.cpu_millis,
            Some(raw) => match millis(raw) {
                Some(millis) if (1..=CPU_MAX * 1000).contains(&millis) => millis,
                _ => {
                    errors.push(FieldError::new(CPU, Problem::Processors));
                    defaults.cpu_millis
                }
            },
        };
        let memory = number(
            values,
            MEMORY,
            defaults.memory_bytes / MIB,
            (1, MIB_MAX),
            &mut errors,
        );
        let disk = number(values, DISK, 0, (0, MIB_MAX), &mut errors);
        let timeout = number(
            values,
            TIMEOUT,
            defaults.timeout_seconds.div_ceil(60),
            (1, limits::TIMEOUT_MAX_SECONDS / 60),
            &mut errors,
        );
        let gpus = number(
            values,
            GPUS,
            0,
            (0, u64::try_from(limits::GPUS_MAX).unwrap_or(u64::MAX)),
            &mut errors,
        );
        let arch = match text(values, ARCH) {
            None => None,
            Some(slug) => match slug.parse::<Arch>() {
                Ok(arch) => Some(arch),
                Err(_) => {
                    errors.push(FieldError::new(ARCH, Problem::Choice));
                    None
                }
            },
        };
        let os = match text(values, OS) {
            None => None,
            Some(slug) => match slug.parse() {
                Ok(os) => Some(os),
                Err(_) => {
                    errors.push(FieldError::new(OS, Problem::Choice));
                    None
                }
            },
        };
        let labels = pairs(values, LABELS, &mut errors).into_iter().collect();
        let preferred_labels = pairs(values, PREFERRED, &mut errors).into_iter().collect();
        let isolation = match choice(values, ISOLATION, &ISOLATIONS, "best_effort", &mut errors) {
            "required" => Isolation::Required,
            _ => Isolation::BestEffort,
        };
        let network = match choice(values, NETWORK, &NETWORKS, "allowed", &mut errors) {
            "none" => NetworkAccess::None,
            _ => NetworkAccess::Allowed,
        };
        let retry = match choice(values, RETRY, &RETRIES, "never", &mut errors) {
            "idempotent" => RetryPolicy::Idempotent,
            _ => RetryPolicy::Never,
        };
        let priority = match choice(values, PRIORITY, &PRIORITIES, "normal", &mut errors) {
            "interactive" => Priority::Interactive,
            "batch" => Priority::Batch,
            _ => Priority::Normal,
        };
        let max_attempts = number(
            values,
            ATTEMPTS,
            u64::from(limits::ATTEMPTS_DEFAULT),
            (1, u64::from(limits::ATTEMPTS_MAX)),
            &mut errors,
        );
        let inputs = inputs(values, &mut errors);
        if !errors.is_empty() {
            return Err(errors);
        }
        let mut request = TaskRequest::new(name, kind, profile, spec);
        request.inputs = inputs;
        request.requirements = Requirements {
            cpu_millis,
            memory_bytes: memory * MIB,
            disk_bytes: disk * MIB,
            timeout_seconds: timeout * 60,
            arch,
            os,
            gpu: (gpus > 0).then(|| GpuRequest {
                count: u32::try_from(gpus).unwrap_or(u32::MAX),
                vendor: None,
                min_memory_bytes: None,
            }),
            labels,
            preferred_labels,
            runners: Vec::new(),
            isolation,
            network,
            phones: PhoneUse::default(),
        };
        request.retry = retry;
        request.max_attempts = u32::try_from(max_attempts).unwrap_or(limits::ATTEMPTS_MAX);
        request.priority = priority;
        request.idempotency_key = text(values, KEY).map(str::to_string);
        match request.validate() {
            Ok(()) => Ok(request),
            Err(error) => Err(vec![FieldError {
                field: field_of(error.field(), env_count)
                    .unwrap_or_default()
                    .to_string(),
                problem: Problem::Rule(error.to_string()),
            }]),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::super::LineFormat;
        use super::*;
        use crate::pool::{Digest, Os};

        fn filled() -> Values {
            let mut values = defaults();
            for (name, value) in [
                (NAME, "nightly"),
                (KIND, "build"),
                (PROFILE, "builds"),
                (COMMAND, "cargo"),
            ] {
                values.insert(name.into(), value.into());
            }
            values
        }

        fn problems(values: &Values) -> Vec<(String, Problem)> {
            read(values)
                .unwrap_err()
                .into_iter()
                .map(|error| (error.field, error.problem))
                .collect()
        }

        #[test]
        fn the_defaults_and_a_name_make_the_default_request() {
            let request = read(&filled()).unwrap();
            let mut expected = TaskRequest::new(
                "nightly",
                "build",
                "builds",
                TaskSpec::Process(ProcessSpec::new("cargo")),
            );
            expected.requirements = Requirements::default();
            assert_eq!(request, expected);
        }

        #[test]
        fn every_field_reaches_the_request() {
            let mut values = filled();
            let hex = "a".repeat(64);
            let commit = "b".repeat(40);
            for (name, value) in [
                (ARGS, "build\r\n\r\n--release\n"),
                (WORKDIR, "src"),
                (ENV, "RUST_LOG = debug\n"),
                (SECRETS, "TOKEN=deploy-token"),
                (
                    INPUTS,
                    &format!("git https://git.example.org/x.git {commit} src\nbundle sha256:{hex}"),
                ),
                (CPU, "0,25"),
                (MEMORY, "2048"),
                (DISK, "100"),
                (TIMEOUT, "90"),
                (GPUS, "1"),
                (ARCH, "arm64"),
                (OS, "linux"),
                (LABELS, "trust=builds"),
                (PREFERRED, "zone = attic"),
                (ISOLATION, "required"),
                (NETWORK, "none"),
                (RETRY, "idempotent"),
                (ATTEMPTS, "5"),
                (PRIORITY, "batch"),
                (KEY, "form-1234"),
            ] {
                values.insert(name.into(), value.to_string());
            }
            let request = read(&values).unwrap();
            let TaskSpec::Process(process) = &request.spec else {
                panic!("a process");
            };
            assert_eq!(process.args, vec!["build", "--release"]);
            assert_eq!(process.workdir.as_deref(), Some("src"));
            assert_eq!(process.env[0], EnvVar::plain("RUST_LOG", "debug"));
            assert_eq!(process.env[1], EnvVar::secret("TOKEN", "deploy-token"));
            assert_eq!(request.inputs.len(), 2);
            assert_eq!(
                request.inputs[1],
                Input::Bundle {
                    digest: format!("sha256:{hex}").parse::<Digest>().unwrap(),
                    path: None
                }
            );
            let needs = &request.requirements;
            assert_eq!(needs.cpu_millis, 250);
            assert_eq!(needs.memory_bytes, 2 << 30);
            assert_eq!(needs.disk_bytes, 100 << 20);
            assert_eq!(needs.timeout_seconds, 90 * 60);
            assert_eq!(needs.gpu.as_ref().map(|gpu| gpu.count), Some(1));
            assert_eq!(needs.arch, Some(Arch::Arm64));
            assert_eq!(needs.os, Some(Os::Linux));
            assert_eq!(needs.labels["trust"], "builds");
            assert_eq!(needs.preferred_labels["zone"], "attic");
            assert_eq!(needs.isolation, Isolation::Required);
            assert_eq!(needs.network, NetworkAccess::None);
            assert_eq!(request.retry, RetryPolicy::Idempotent);
            assert_eq!(request.max_attempts, 5);
            assert_eq!(request.priority, Priority::Batch);
            assert_eq!(request.idempotency_key.as_deref(), Some("form-1234"));
        }

        #[test]
        fn a_container_needs_an_image_and_takes_a_command() {
            let mut values = filled();
            values.insert(RUNNER.into(), "container".into());
            values.remove(COMMAND);
            assert_eq!(
                problems(&values),
                vec![(IMAGE.to_string(), Problem::Required)]
            );
            values.insert(IMAGE.into(), "registry.example.org/tools:1".into());
            values.insert(COMMAND.into(), "make".into());
            let TaskSpec::Container(container) = read(&values).unwrap().spec else {
                panic!("a container");
            };
            assert_eq!(container.image, "registry.example.org/tools:1");
            assert_eq!(container.command.as_deref(), Some("make"));
        }

        #[test]
        fn a_virtual_machine_needs_the_digest_of_an_image_and_a_command() {
            let mut values = filled();
            values.insert(RUNNER.into(), "vm".into());
            values.remove(COMMAND);
            values.insert(IMAGE.into(), "alpine".into());
            let found = problems(&values);
            assert_eq!(found[0], (COMMAND.to_string(), Problem::Required));
            assert!(
                matches!(&found[1], (field, Problem::Rule(rule)) if field == IMAGE && rule.contains("sha256")),
                "{found:?}"
            );
            let digest = format!("sha256:{}", "a".repeat(64));
            values.insert(IMAGE.into(), digest.clone());
            values.insert(COMMAND.into(), "make".into());
            let TaskSpec::VirtualMachine(vm) = read(&values).unwrap().spec else {
                panic!("a virtual machine");
            };
            assert_eq!(vm.image.to_string(), digest);
            assert_eq!(vm.command, "make");
        }

        #[test]
        fn every_wrong_field_is_named_at_once() {
            let mut values = Values::new();
            for (name, value) in [
                (CPU, "two"),
                (MEMORY, "-1"),
                (ATTEMPTS, "99"),
                (RETRY, "always"),
                (ARCH, "z80"),
                (LABELS, "no pair here"),
                (INPUTS, "svn://x 1"),
            ] {
                values.insert(name.into(), value.into());
            }
            let found = problems(&values);
            for (field, problem) in [
                (NAME, Problem::Required),
                (KIND, Problem::Required),
                (PROFILE, Problem::Required),
                (COMMAND, Problem::Required),
                (CPU, Problem::Processors),
                (MEMORY, Problem::WholeNumber),
                (ATTEMPTS, Problem::Range { min: 1, max: 10 }),
                (RETRY, Problem::Choice),
                (ARCH, Problem::Choice),
                (
                    LABELS,
                    Problem::Line {
                        line: 1,
                        format: LineFormat::Pair,
                    },
                ),
                (
                    INPUTS,
                    Problem::Line {
                        line: 1,
                        format: LineFormat::Input,
                    },
                ),
            ] {
                assert!(
                    found.contains(&(field.to_string(), problem.clone())),
                    "{field}: {problem:?} not in {found:?}"
                );
            }
        }

        #[test]
        fn a_rule_of_the_request_lands_on_its_field() {
            let mut values = filled();
            values.insert(NAME.into(), "has spaces".into());
            let found = problems(&values);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].0, NAME);
            assert!(matches!(found[0].1, Problem::Rule(_)));

            let mut values = filled();
            values.insert(SECRETS.into(), "TOKEN=a\nTOKEN=b".into());
            assert_eq!(problems(&values)[0].0, SECRETS);
            let mut values = filled();
            values.insert(
                INPUTS.into(),
                "git https://git.example.org/x.git main".into(),
            );
            assert_eq!(problems(&values)[0].0, INPUTS);
        }

        #[test]
        fn processors_are_read_and_written_in_thousandths() {
            assert_eq!(millis("2"), Some(2000));
            assert_eq!(millis("0.5"), Some(500));
            assert_eq!(millis(".25"), Some(250));
            assert_eq!(millis("1,125"), Some(1125));
            assert_eq!(millis("1.0005"), None);
            assert_eq!(millis("-1"), None);
            assert_eq!(millis("."), None);
            assert_eq!(processors(1500), "1.5");
            assert_eq!(processors(2000), "2");
            assert_eq!(processors(125), "0.125");
            let mut values = filled();
            values.insert(CPU.into(), "0".into());
            assert_eq!(
                problems(&values),
                vec![(CPU.to_string(), Problem::Processors)]
            );
        }

        #[test]
        fn field_names_never_collide_with_what_a_front_end_sends_itself() {
            for name in FIELDS.iter().chain(super::super::enrolment::FIELDS.iter()) {
                assert!(!["command", "csrf"].contains(name), "{name}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_enrolment_takes_a_validity_and_a_note() {
        let values = Values::from([
            (enrolment::TTL.to_string(), "86400".to_string()),
            (
                enrolment::NOTE.to_string(),
                " the attic desktop ".to_string(),
            ),
        ]);
        let request = enrolment::read(&values).unwrap();
        assert_eq!(request.ttl_seconds, Some(86_400));
        assert_eq!(request.note.as_deref(), Some("the attic desktop"));
        let values = Values::from([(enrolment::TTL.to_string(), "5".to_string())]);
        let errors = enrolment::read(&values).unwrap_err();
        assert_eq!(errors[0].field, enrolment::TTL);
        assert!(matches!(errors[0].problem, Problem::Range { .. }));
        let values = Values::from([(enrolment::NOTE.to_string(), "x".repeat(200))]);
        let errors = enrolment::read(&values).unwrap_err();
        assert_eq!(errors[0].field, enrolment::NOTE);
    }
}
