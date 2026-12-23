//! The rules every name, label and quantity of the pool follows, and the
//! error that says which one was broken.

use std::collections::BTreeMap;

/// The limits of the pool: how long, how many, how much.
///
/// They bound what a client may send (a task with a million arguments is
/// refused before it is stored) and what the server keeps (a task's log).
pub mod limits {
    /// Longest machine or task name, task kind or profile name.
    pub const NAME_MAX: usize = 63;
    /// Most labels on a machine, and most required or preferred labels on a task.
    pub const LABELS_MAX: usize = 32;
    /// Longest label key.
    pub const LABEL_KEY_MAX: usize = 63;
    /// Longest label value.
    pub const LABEL_VALUE_MAX: usize = 63;
    /// Shortest physical identity a machine may announce.
    pub const IDENTITY_MIN: usize = 16;
    /// Longest physical identity a machine may announce.
    pub const IDENTITY_MAX: usize = 128;
    /// Longest GPU device id.
    pub const DEVICE_ID_MAX: usize = 64;
    /// Most processors a machine may announce.
    pub const CPU_CORES_MAX: u32 = 4096;
    /// Most GPUs a machine may announce, or a task may ask for.
    pub const GPUS_MAX: usize = 64;
    /// Longest GPU name, operating system version or agent version.
    pub const DESCRIPTION_MAX: usize = 128;
    /// Most tasks a machine may run at once.
    pub const TASKS_PER_MACHINE_MAX: u32 = 1024;
    /// Longest command, image, working directory, URL or input path, in bytes.
    pub const COMMAND_MAX_BYTES: usize = 4096;
    /// Most arguments of a task.
    pub const ARGS_MAX: usize = 256;
    /// Longest argument, in bytes.
    pub const ARG_MAX_BYTES: usize = 8192;
    /// Most environment variables of a task.
    pub const ENV_MAX: usize = 128;
    /// Longest environment variable name.
    pub const ENV_NAME_MAX: usize = 128;
    /// Longest environment variable value, in bytes.
    pub const ENV_VALUE_MAX_BYTES: usize = 32 * 1024;
    /// Most inputs of a task.
    pub const INPUTS_MAX: usize = 32;
    /// Longest idempotency key.
    pub const IDEMPOTENCY_KEY_MAX: usize = 128;
    /// The time limit of a task that does not set one: one hour.
    pub const TIMEOUT_DEFAULT_SECONDS: u64 = 3600;
    /// The longest time limit a task may set: seven days.
    pub const TIMEOUT_MAX_SECONDS: u64 = 7 * 86_400;
    /// How many attempts a task gets when it does not say: three.
    pub const ATTEMPTS_DEFAULT: u32 = 3;
    /// The most attempts a task may ask for.
    pub const ATTEMPTS_MAX: u32 = 10;
    /// The most attempts a task gets in all, counting those given up or
    /// refused before they started (which `max_attempts` does not count):
    /// past it the task is out of attempts, so that a task no machine ever
    /// starts does not pile up attempts for ever.
    pub const GENERATIONS_MAX: u32 = 100;
    /// How long a machine that refused an attempt of a task for want of
    /// something is not given that task again, unless its agent starts
    /// again first: ten minutes.
    pub const REFUSAL_COOLDOWN_SECONDS: u64 = 600;
    /// The most machines a task remembers as having refused it; the oldest
    /// is forgotten first.
    pub const REFUSALS_KEPT: usize = 64;
    /// Longest reason kept with a task or an attempt (why it failed, was
    /// refused or is waiting), in bytes. Longer reasons are cut.
    pub const REASON_MAX_BYTES: usize = 1024;
    /// Largest chunk of output a runner may send at once, in bytes.
    pub const LOG_CHUNK_MAX_BYTES: usize = 64 * 1024;
    /// Most output kept per task, in bytes, unless the configuration says
    /// otherwise. Beyond it the oldest chunks are dropped.
    pub const TASK_LOG_DEFAULT_BYTES: u64 = 1024 * 1024;
    /// The least memory of a virtual machine task: less does not start a
    /// system.
    pub const VM_MEMORY_MIN_BYTES: u64 = 256 << 20;
    /// Shortest validity of an enrolment token: one minute.
    pub const ENROLMENT_TTL_MIN_SECONDS: u64 = 60;
    /// Longest validity of an enrolment token: seven days.
    pub const ENROLMENT_TTL_MAX_SECONDS: u64 = 7 * 86_400;
    /// Validity of an enrolment token that does not set one: fifteen minutes.
    pub const ENROLMENT_TTL_DEFAULT_SECONDS: u64 = 900;
}

/// A value that breaks one of the pool's rules. Names the field, as a path
/// such as `requirements.labels.zone`, and what is wrong with it.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::{validate_name, ValidationError};
///
/// let error = validate_name("name", "").unwrap_err();
/// assert_eq!(error, ValidationError::Empty { field: "name".into() });
/// assert_eq!(error.to_string(), "name is empty");
/// assert_eq!(error.field(), "name");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ValidationError {
    /// The value is empty and must not be.
    #[error("{field} is empty")]
    Empty {
        /// The field.
        field: String,
    },
    /// The value is longer than allowed.
    #[error("{field} is longer than {max}")]
    TooLong {
        /// The field.
        field: String,
        /// The most characters, or bytes for free text.
        max: usize,
    },
    /// The value holds characters that are not allowed.
    #[error("{field} may only hold {allowed}")]
    Characters {
        /// The field.
        field: String,
        /// Which characters are allowed, in words.
        allowed: &'static str,
    },
    /// A number is outside its range.
    #[error("{field} must be between {min} and {max}")]
    OutOfRange {
        /// The field.
        field: String,
        /// The smallest value allowed.
        min: u64,
        /// The largest value allowed.
        max: u64,
    },
    /// A list or map has more entries than allowed.
    #[error("{field} has more than {max} entries")]
    TooMany {
        /// The field.
        field: String,
        /// The most entries.
        max: usize,
    },
    /// A value this build does not know, such as an architecture read as
    /// `unknown`, where a known one is needed.
    #[error("{field} is not a value this server knows")]
    Unknown {
        /// The field.
        field: String,
    },
    /// The value breaks a rule that ties it to another field.
    #[error("{field}: {rule}")]
    Rule {
        /// The field.
        field: String,
        /// The rule, in words.
        rule: String,
    },
}

impl ValidationError {
    /// The field the error is about.
    #[must_use]
    pub fn field(&self) -> &str {
        match self {
            ValidationError::Empty { field }
            | ValidationError::TooLong { field, .. }
            | ValidationError::Characters { field, .. }
            | ValidationError::OutOfRange { field, .. }
            | ValidationError::TooMany { field, .. }
            | ValidationError::Unknown { field }
            | ValidationError::Rule { field, .. } => field,
        }
    }
}

const NAME_CHARACTERS: &str =
    "ASCII letters, digits, '-', '_' and '.', starting with a letter or digit";

/// Checks a machine name, task name or task kind: 1 to
/// [`limits::NAME_MAX`] ASCII letters, digits, `-`, `_` and `.`, starting
/// with a letter or digit.
///
/// # Errors
///
/// The [`ValidationError`] naming `field`.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::validate_name;
///
/// assert!(validate_name("name", "build-01.arm").is_ok());
/// assert!(validate_name("name", "-x").is_err());
/// assert!(validate_name("name", "a b").is_err());
/// ```
pub fn validate_name(field: &str, name: &str) -> Result<(), ValidationError> {
    if name.is_empty() {
        return Err(ValidationError::Empty {
            field: field.to_string(),
        });
    }
    if name.len() > limits::NAME_MAX {
        return Err(ValidationError::TooLong {
            field: field.to_string(),
            max: limits::NAME_MAX,
        });
    }
    let first_ok = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric());
    let rest_ok = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !first_ok || !rest_ok {
        return Err(ValidationError::Characters {
            field: field.to_string(),
            allowed: NAME_CHARACTERS,
        });
    }
    Ok(())
}

/// Checks a set of labels: at most [`limits::LABELS_MAX`]; keys of 1 to
/// [`limits::LABEL_KEY_MAX`] lowercase ASCII letters, digits, `-`, `_`, `.`
/// and `/`, starting and ending with a letter or digit; values of up to
/// [`limits::LABEL_VALUE_MAX`] ASCII letters, digits, `-`, `_` and `.`.
///
/// # Errors
///
/// The [`ValidationError`] naming `field` and the key.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::validate_labels;
/// use std::collections::BTreeMap;
///
/// let mut labels = BTreeMap::new();
/// labels.insert("example.org/zone".to_string(), "attic".to_string());
/// assert!(validate_labels("labels", &labels).is_ok());
/// labels.insert("Zone".to_string(), "x".to_string());
/// assert!(validate_labels("labels", &labels).is_err());
/// ```
pub fn validate_labels(
    field: &str,
    labels: &BTreeMap<String, String>,
) -> Result<(), ValidationError> {
    if labels.len() > limits::LABELS_MAX {
        return Err(ValidationError::TooMany {
            field: field.to_string(),
            max: limits::LABELS_MAX,
        });
    }
    for (key, value) in labels {
        let at = format!("{field}.{key}");
        if key.is_empty() {
            return Err(ValidationError::Empty {
                field: format!("{field} key"),
            });
        }
        if key.len() > limits::LABEL_KEY_MAX {
            return Err(ValidationError::TooLong {
                field: at,
                max: limits::LABEL_KEY_MAX,
            });
        }
        let edge =
            |c: Option<char>| c.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
        let key_ok = edge(key.chars().next())
            && edge(key.chars().last())
            && key.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.' | '/')
            });
        if !key_ok {
            return Err(ValidationError::Characters {
                field: format!("{field} key \"{}\"", key.escape_debug()),
                allowed: "lowercase ASCII letters, digits, '-', '_', '.' and '/', starting and ending with a letter or digit",
            });
        }
        if value.len() > limits::LABEL_VALUE_MAX {
            return Err(ValidationError::TooLong {
                field: at,
                max: limits::LABEL_VALUE_MAX,
            });
        }
        if !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            return Err(ValidationError::Characters {
                field: at,
                allowed: "ASCII letters, digits, '-', '_' and '.'",
            });
        }
    }
    Ok(())
}

/// The prefix of the labels a machine announces about itself.
///
/// Labels under it (`self.zone`, `self.tool.cargo`) come from the machine
/// and are not trusted for policy: a profile may not require them. Every
/// other label is assigned by an operator through the server, and a machine
/// may not announce one.
pub const SELF_LABEL_PREFIX: &str = "self.";

/// Labels under this prefix describe the cluster node a machine is (the
/// node's name, which the server's cluster runner pins attempts to). Only
/// that runner writes them: an agent may not announce one, and a task may
/// not ask for one, since that would pin it to a machine by hand.
pub const CLUSTER_LABEL_PREFIX: &str = "self.cluster.";

/// Whether `key` is a label the machine announces about itself.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::is_self_label;
///
/// assert!(is_self_label("self.tool.cargo"));
/// assert!(!is_self_label("zone"));
/// assert!(!is_self_label("selfish"));
/// ```
#[must_use]
pub fn is_self_label(key: &str) -> bool {
    key.starts_with(SELF_LABEL_PREFIX)
}

/// Checks the labels a machine announces: [`validate_labels`], and every
/// key under [`SELF_LABEL_PREFIX`].
///
/// # Errors
///
/// The [`ValidationError`] naming `field` and the key.
pub fn validate_self_labels(
    field: &str,
    labels: &BTreeMap<String, String>,
) -> Result<(), ValidationError> {
    validate_labels(field, labels)?;
    match labels.keys().find(|key| !is_self_label(key)) {
        Some(key) => Err(ValidationError::Rule {
            field: format!("{field}.{key}"),
            rule: format!("a machine may only announce labels under \"{SELF_LABEL_PREFIX}\""),
        }),
        None => Ok(()),
    }
}

/// Checks the labels an operator assigns, or a profile requires:
/// [`validate_labels`], and no key under [`SELF_LABEL_PREFIX`].
///
/// # Errors
///
/// The [`ValidationError`] naming `field` and the key.
pub fn validate_operator_labels(
    field: &str,
    labels: &BTreeMap<String, String>,
) -> Result<(), ValidationError> {
    validate_labels(field, labels)?;
    match labels.keys().find(|key| is_self_label(key)) {
        Some(key) => Err(ValidationError::Rule {
            field: format!("{field}.{key}"),
            rule: format!("labels under \"{SELF_LABEL_PREFIX}\" come from the machine"),
        }),
        None => Ok(()),
    }
}

/// Checks an opaque word such as a physical identity or a GPU device id:
/// `min` to `max` ASCII letters, digits, `-`, `_`, `.` and `:`.
///
/// # Errors
///
/// The [`ValidationError`] naming `field`.
pub(crate) fn validate_word(
    field: &str,
    word: &str,
    min: usize,
    max: usize,
) -> Result<(), ValidationError> {
    if word.is_empty() {
        return Err(ValidationError::Empty {
            field: field.to_string(),
        });
    }
    if word.len() < min || word.len() > max {
        return Err(ValidationError::Rule {
            field: field.to_string(),
            rule: format!("must be {min} to {max} characters long"),
        });
    }
    if !word
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    {
        return Err(ValidationError::Characters {
            field: field.to_string(),
            allowed: "ASCII letters, digits, '-', '_', '.' and ':'",
        });
    }
    Ok(())
}

/// Checks free text sent by a client (a command, an argument, a version):
/// at most `max` bytes, and no NUL or other control character but tab.
///
/// # Errors
///
/// The [`ValidationError`] naming `field`.
pub(crate) fn validate_text(field: &str, text: &str, max: usize) -> Result<(), ValidationError> {
    if text.len() > max {
        return Err(ValidationError::TooLong {
            field: field.to_string(),
            max,
        });
    }
    if text.chars().any(|c| c.is_control() && c != '\t') {
        return Err(ValidationError::Characters {
            field: field.to_string(),
            allowed: "text without control characters",
        });
    }
    Ok(())
}

/// Checks text that is handed to a program as it is (an argument, an
/// environment value): at most `max` bytes and no NUL, which no operating
/// system can pass on. Line breaks are allowed.
///
/// # Errors
///
/// The [`ValidationError`] naming `field`.
pub(crate) fn validate_payload(field: &str, text: &str, max: usize) -> Result<(), ValidationError> {
    if text.len() > max {
        return Err(ValidationError::TooLong {
            field: field.to_string(),
            max,
        });
    }
    if text.contains('\0') {
        return Err(ValidationError::Characters {
            field: field.to_string(),
            allowed: "text without NUL characters",
        });
    }
    Ok(())
}

/// Checks that `value` is in `min..=max`.
pub(crate) fn validate_range(
    field: &str,
    value: u64,
    min: u64,
    max: u64,
) -> Result<(), ValidationError> {
    if value < min || value > max {
        return Err(ValidationError::OutOfRange {
            field: field.to_string(),
            min,
            max,
        });
    }
    Ok(())
}

/// `text` cut to at most `max` bytes, on a character boundary.
#[must_use]
pub(crate) fn truncate(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn names_follow_the_rules() {
        for good in ["a", "node-1", "Build_02.arm", &"x".repeat(limits::NAME_MAX)] {
            assert!(validate_name("name", good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "-a",
            ".a",
            "a b",
            "a/b",
            "ação",
            &"x".repeat(limits::NAME_MAX + 1),
        ] {
            assert!(validate_name("name", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn labels_follow_the_rules() {
        assert!(validate_labels("labels", &labels(&[("zone", "attic"), ("gpu", "")])).is_ok());
        assert!(validate_labels("labels", &labels(&[("example.org/disk", "ssd")])).is_ok());
        for bad in [
            labels(&[("", "x")]),
            labels(&[("Zone", "x")]),
            labels(&[("zone-", "x")]),
            labels(&[("zone", "a b")]),
            labels(&[("zone", "a=b")]),
            labels(&[(&"k".repeat(limits::LABEL_KEY_MAX + 1), "x")]),
            labels(&[("zone", &"v".repeat(limits::LABEL_VALUE_MAX + 1))]),
        ] {
            assert!(validate_labels("labels", &bad).is_err(), "{bad:?}");
        }
        let many: BTreeMap<String, String> = (0..=limits::LABELS_MAX)
            .map(|i| (format!("k{i}"), String::new()))
            .collect();
        assert!(matches!(
            validate_labels("labels", &many),
            Err(ValidationError::TooMany { .. })
        ));
    }

    #[test]
    fn errors_name_their_field() {
        let error =
            validate_labels("requirements.labels", &labels(&[("zone", "a b")])).unwrap_err();
        assert_eq!(error.field(), "requirements.labels.zone");
        assert!(error
            .to_string()
            .starts_with("requirements.labels.zone may only hold"));
    }

    #[test]
    fn text_has_no_control_characters_and_a_length() {
        assert!(validate_text("t", "echo\thi", 10).is_ok());
        assert!(validate_text("t", "a\0b", 10).is_err());
        assert!(validate_text("t", "a\nb", 10).is_err());
        assert!(validate_text("t", "12345678901", 10).is_err());
        assert!(validate_payload("t", "line 1\nline 2", 20).is_ok());
        assert!(validate_payload("t", "a\0b", 20).is_err());
        assert!(validate_payload("t", "12345678901", 10).is_err());
    }

    #[test]
    fn label_trust_follows_the_prefix() {
        let announced = labels(&[("self.tool.cargo", "1.100"), ("self.zone", "attic")]);
        assert!(validate_self_labels("labels", &announced).is_ok());
        assert!(validate_operator_labels("labels", &announced).is_err());
        let assigned = labels(&[("zone", "attic"), ("tool.cargo", "1.100")]);
        assert!(validate_operator_labels("labels", &assigned).is_ok());
        let error = validate_self_labels("labels", &assigned).unwrap_err();
        assert_eq!(error.field(), "labels.tool.cargo");
    }

    #[test]
    fn words_have_a_length_and_characters() {
        assert!(validate_word("id", "GPU-0:a.b_c", 1, 64).is_ok());
        assert!(validate_word("id", "", 1, 64).is_err());
        assert!(validate_word("id", "short", 16, 64).is_err());
        assert!(validate_word("id", "a b", 1, 64).is_err());
    }

    #[test]
    fn truncation_keeps_whole_characters() {
        assert_eq!(truncate("ação", 2), "a");
        assert_eq!(truncate("ação", 3), "aç");
        assert_eq!(truncate("abc", 10), "abc");
    }
}
