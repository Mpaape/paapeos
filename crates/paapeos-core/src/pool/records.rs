//! What the pool's store keeps besides machines, tasks and attempts:
//! enrolment tokens, machine credentials, logs; and the shape of an atomic
//! write.

use super::attempt::Attempt;
use super::machine::{Machine, MachineId, Registration};
use super::task::{Requirements, Task, TaskRequest};
use super::validate::{limits, truncate};
use crate::ports::ProviderError;
use serde::{Deserialize, Serialize};

/// The SHA-256 of a secret the server hands out once (an enrolment token,
/// a machine credential). Only the hash is stored; the secret carries 256
/// random bits, so a fast hash is enough (ADR 10).
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::SecretHash;
///
/// let hash: SecretHash = "00".repeat(32).parse().unwrap();
/// assert_eq!(hash.to_string(), "00".repeat(32));
/// assert!("zz".parse::<SecretHash>().is_err());
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SecretHash(pub [u8; 32]);

impl std::fmt::Debug for SecretHash {
    /// Prints the first bytes only: enough to tell two apart in a test.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "SecretHash({:02x}{:02x}{:02x}{:02x}...)",
            self.0[0], self.0[1], self.0[2], self.0[3]
        )
    }
}

impl std::fmt::Display for SecretHash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

/// The text is not 64 hexadecimal digits.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("a hash is 64 hexadecimal digits")]
pub struct SecretHashError;

impl std::str::FromStr for SecretHash {
    type Err = SecretHashError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.len() != 64 || !text.is_ascii() {
            return Err(SecretHashError);
        }
        let mut bytes = [0u8; 32];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
                .map_err(|_| SecretHashError)?;
        }
        Ok(SecretHash(bytes))
    }
}

impl TryFrom<String> for SecretHash {
    type Error = SecretHashError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<SecretHash> for String {
    fn from(hash: SecretHash) -> String {
        hash.to_string()
    }
}

/// A single-use enrolment token, as the store keeps it (by its hash).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enrolment {
    /// The token's hash.
    pub hash: SecretHash,
    /// Who created it.
    pub created_by: String,
    /// When, in seconds since 1970 (UTC).
    pub created_unix: u64,
    /// After when it is refused.
    pub expires_unix: u64,
    /// What it is for, in the creator's words.
    pub note: Option<String>,
    /// The machine that used it, and when; a used token is refused.
    pub used: Option<(MachineId, u64)>,
    /// The machine it was made for, when an operator made it to enrol one
    /// machine again: only that machine's physical identity may use it.
    /// A token made for no machine only adds new ones.
    #[serde(default)]
    pub machine: Option<MachineId>,
}

impl Enrolment {
    /// Checks that the token may be used at `now`.
    ///
    /// # Errors
    ///
    /// [`EnrolmentError::Used`] or [`EnrolmentError::Expired`].
    pub fn usable(&self, now: u64) -> Result<(), EnrolmentError> {
        if self.used.is_some() {
            return Err(EnrolmentError::Used);
        }
        if now > self.expires_unix {
            return Err(EnrolmentError::Expired);
        }
        Ok(())
    }
}

/// Why an enrolment token was refused. The answer to the machine does not
/// tell these apart, so a guess learns nothing (ADR 10); the audit log
/// does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EnrolmentError {
    /// No token has that hash.
    #[error("no such enrolment token")]
    Unknown,
    /// It was used already.
    #[error("the enrolment token was used already")]
    Used,
    /// It expired.
    #[error("the enrolment token expired")]
    Expired,
    /// It was made to enrol another machine again.
    #[error("the enrolment token was made for another machine")]
    ForAnotherMachine,
}

/// A machine joining with an enrolment token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Join {
    /// The hash of the token it presented.
    pub token: SecretHash,
    /// What it announces.
    pub registration: Registration,
    /// The hash of the credential the server made for it.
    pub credential: SecretHash,
    /// The hash of the credential it held, when it joins again: with a
    /// token made for no machine, the proof that it is the machine of its
    /// physical identity.
    pub previous: Option<SecretHash>,
    /// When, in seconds since 1970 (UTC).
    pub now: u64,
}

/// What a join did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Joined {
    /// The machine, as stored.
    pub machine: Machine,
    /// The machine of the same physical identity that it replaced (same
    /// id, new incarnation), when there was one. Its old credential no
    /// longer works.
    pub replaced: Option<Machine>,
}

/// Why the store refused a write.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    /// A record was not at the version the change expected, or exists when
    /// it should not: someone else changed it first. Read again and decide
    /// again; nothing was written.
    #[error("conflict: {0}")]
    Conflict(String),
    /// An enrolment token was refused.
    #[error(transparent)]
    Enrolment(#[from] EnrolmentError),
    /// Another machine already has that name.
    #[error("a machine named \"{0}\" is already in the pool")]
    NameTaken(String),
    /// A machine of that physical identity is in the pool, and the join
    /// proved neither its credential nor a token made for it.
    #[error("machine {0} already has this physical identity")]
    IdentityTaken(MachineId),
    /// What the change names does not exist.
    #[error("not found: {0}")]
    NotFound(String),
    /// The store itself failed.
    #[error(transparent)]
    Store(#[from] ProviderError),
}

/// What the pool's write ports return.
pub type StoreResult<T> = Result<T, StoreError>;

/// One record to write, and the version the store must find first: `None`
/// when it must not exist yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write<T> {
    /// The record.
    pub record: T,
    /// The version it must have now, `None` for a new record.
    pub expected: Option<u64>,
}

impl<T> Write<T> {
    /// A new record.
    #[must_use]
    pub fn create(record: T) -> Write<T> {
        Write {
            record,
            expected: None,
        }
    }

    /// A change of a record that must be at `expected`.
    #[must_use]
    pub fn update(record: T, expected: u64) -> Write<T> {
        Write {
            record,
            expected: Some(expected),
        }
    }
}

/// Changes written in one transaction: every record is compared with the
/// version it must have, and if one does not match nothing is written.
/// This is how a reservation is atomic: the task, the new attempt and the
/// machine's version move together, so two schedulers (or two passes)
/// working from the same view can never both win.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Changes {
    /// Tasks to write.
    pub tasks: Vec<Write<Task>>,
    /// Attempts to write.
    pub attempts: Vec<Write<Attempt>>,
    /// Machines to write.
    pub machines: Vec<Write<Machine>>,
}

impl Changes {
    /// Nothing to write.
    #[must_use]
    pub fn new() -> Changes {
        Changes::default()
    }

    /// Adds a change of `task`, which was at `expected`.
    #[must_use]
    pub fn task(mut self, task: Task, expected: u64) -> Changes {
        self.tasks.push(Write::update(task, expected));
        self
    }

    /// Adds `attempt`: new when its version is 1, else a change of the
    /// version before it.
    #[must_use]
    pub fn attempt(mut self, attempt: Attempt) -> Changes {
        let write = if attempt.version <= 1 {
            Write::create(attempt)
        } else {
            let expected = attempt.version - 1;
            Write::update(attempt, expected)
        };
        self.attempts.push(write);
        self
    }

    /// Adds a change of `machine`, which was at `expected`.
    #[must_use]
    pub fn machine(mut self, machine: Machine, expected: u64) -> Changes {
        self.machines.push(Write::update(machine, expected));
        self
    }

    /// Whether there is nothing to write.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty() && self.attempts.is_empty() && self.machines.is_empty()
    }
}

/// A task to store, already checked and admitted by its profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submission {
    /// The request.
    pub request: TaskRequest,
    /// The requirements its profile admitted.
    pub requirements: Requirements,
    /// Who submitted it.
    pub actor: String,
    /// When, in seconds since 1970 (UTC).
    pub now: u64,
}

/// What a submit did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submitted {
    /// The task.
    pub task: Task,
    /// Whether it existed already under the same idempotency key, so
    /// nothing new was created.
    pub replayed: bool,
}

/// Which tasks to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskQuery {
    /// Only tasks that are not final.
    pub active_only: bool,
    /// Only tasks with a lower id (for the next page), newest first.
    pub before: Option<super::TaskId>,
    /// At most this many.
    pub limit: usize,
}

impl TaskQuery {
    /// Whether `task` is one the query asks for (not counting the limit).
    #[must_use]
    pub fn matches(&self, task: &Task) -> bool {
        (!self.active_only || !task.state.is_final())
            && self.before.is_none_or(|before| task.id < before)
    }
}

/// Which stream a piece of output came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LogStream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
    /// What the agent itself says about the attempt.
    Agent,
    /// A stream this build does not know, sent by a newer agent.
    #[serde(other)]
    Unknown,
}

/// A piece of an attempt's output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogChunk {
    /// Its number in the attempt's output, from the agent, increasing. A
    /// chunk with a number already stored is a resend and is ignored.
    pub seq: u64,
    /// The stream.
    pub stream: LogStream,
    /// When the server received it, in seconds since 1970 (UTC).
    pub received_unix: u64,
    /// The text, at most [`limits::LOG_CHUNK_MAX_BYTES`], after
    /// [`redact`].
    pub text: String,
}

/// Where a reader of a task's output got to: the last chunk it read.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
pub struct LogCursor {
    /// The attempt's generation.
    pub generation: u32,
    /// The chunk's number.
    pub seq: u64,
}

/// `text` with every one of `secrets` replaced by
/// [`REDACTED`](super::REDACTED), cut to [`limits::LOG_CHUNK_MAX_BYTES`].
///
/// Best effort, and the documentation says so: a secret split across two
/// chunks, encoded, or shorter than four bytes (which would blank out
/// ordinary words) is not caught. Secrets that never travel (resolved on
/// the machine) cannot be redacted by the server at all, so the agent
/// redacts them before sending.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::redact;
///
/// assert_eq!(redact("token=hunter22 ok", &["hunter22"]), "token=[redacted] ok");
/// assert_eq!(redact("a b c", &["b"]), "a b c", "too short to redact");
/// ```
#[must_use]
pub fn redact(text: &str, secrets: &[&str]) -> String {
    let mut text = text.to_string();
    for secret in secrets {
        if secret.len() >= 4 {
            text = text.replace(secret, super::REDACTED);
        }
    }
    truncate(&text, limits::LOG_CHUNK_MAX_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_reads_and_writes_hexadecimal() {
        let hash = SecretHash([0xab; 32]);
        let json = serde_json::to_string(&hash).unwrap();
        assert_eq!(json, format!("\"{}\"", "ab".repeat(32)));
        assert_eq!(serde_json::from_str::<SecretHash>(&json).unwrap(), hash);
        assert!(serde_json::from_str::<SecretHash>("\"ab\"").is_err());
        assert!(format!("{hash:?}").len() < 30, "debug output stays short");
    }

    #[test]
    fn a_token_is_used_once_and_expires() {
        let mut enrolment = Enrolment {
            hash: SecretHash([1; 32]),
            created_by: "operator".into(),
            created_unix: 100,
            expires_unix: 200,
            note: None,
            used: None,
            machine: None,
        };
        assert_eq!(enrolment.usable(200), Ok(()));
        assert_eq!(enrolment.usable(201), Err(EnrolmentError::Expired));
        enrolment.used = Some((MachineId(1), 150));
        assert_eq!(enrolment.usable(150), Err(EnrolmentError::Used));
    }

    #[test]
    fn redaction_is_best_effort_and_bounded() {
        let long = "x".repeat(limits::LOG_CHUNK_MAX_BYTES + 10);
        assert_eq!(redact(&long, &[]).len(), limits::LOG_CHUNK_MAX_BYTES);
        assert_eq!(
            redact("pass s3cr3t and s3cr3t", &["s3cr3t"]),
            "pass [redacted] and [redacted]"
        );
        // Split across chunks: not caught, as documented.
        assert_eq!(redact("s3c", &["s3cr3t"]), "s3c");
    }
}
