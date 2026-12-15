//! Attempts: one try at running a task on one machine.

use super::machine::MachineId;
use super::schedule::Score;
use super::task::TaskId;
use super::validate::{limits, truncate};
use serde::{Deserialize, Serialize};

/// Which attempt of which task: what outputs, logs and artifacts are
/// stored under. Never the task alone: outputs belong to one attempt.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::{AttemptKey, TaskId};
///
/// let key = AttemptKey { task: TaskId(7), generation: 2 };
/// assert_eq!(key.to_string(), "7/2");
/// ```
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
pub struct AttemptKey {
    /// The task.
    pub task: TaskId,
    /// The attempt's generation: 1 for the first, one more for each next.
    pub generation: u32,
}

impl std::fmt::Display for AttemptKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.task, self.generation)
    }
}

/// The fencing token of an attempt: every call an agent makes about an
/// attempt carries it, and the server only accepts calls whose token names
/// the task's **current** attempt, on the machine and the incarnation that
/// attempt was given to. Anything else comes from an older attempt or an
/// older start of the agent, and is refused and audited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AttemptRef {
    /// The task.
    pub task: TaskId,
    /// The attempt's generation.
    pub generation: u32,
    /// The machine it was given to.
    pub machine: MachineId,
    /// The start of the machine's agent it was given to.
    pub incarnation: u64,
}

impl AttemptRef {
    /// The attempt's key.
    #[must_use]
    pub fn key(&self) -> AttemptKey {
        AttemptKey {
            task: self.task,
            generation: self.generation,
        }
    }
}

impl std::fmt::Display for AttemptRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}/{} on machine {} incarnation {}",
            self.task, self.generation, self.machine, self.incarnation
        )
    }
}

/// What an attempt holds of its machine from the moment it is reserved
/// until it reaches a final state, not until the next heartbeat.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct Commitment {
    /// Processor time, in thousandths of a processor.
    pub cpu_millis: u64,
    /// Memory.
    pub memory_bytes: u64,
    /// Scratch disk.
    pub disk_bytes: u64,
    /// The GPUs it holds, by device id.
    pub gpus: Vec<String>,
}

/// Where an attempt stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AttemptState {
    /// Capacity is committed; the machine has not fetched it.
    Reserved,
    /// The machine fetched it; its agent has not been allowed to start it.
    /// An agent never starts an attempt the server did not accept as
    /// started, so a dispatched attempt has not run.
    Dispatched,
    /// It runs, under a lease the agent renews.
    Running,
    /// The server lost contact (the lease expired, or the machine's agent
    /// started again); its outcome is not known yet.
    Uncertain,
    /// It ran and its program exited with success.
    Succeeded,
    /// It ran and failed: its program exited with an error, or ran out of
    /// time.
    Failed,
    /// The machine refused it before running anything (an input whose
    /// digest does not match, a runner that is missing).
    Refused,
    /// Its agent killed it because it could not renew the lease.
    Fenced,
    /// The lease expired, and the margin after it, without a word from the
    /// machine. Its agent must have killed it; whether it did its work is
    /// not known.
    Expired,
    /// It was cancelled, and its machine confirmed it stopped (or it had
    /// not been handed out).
    Cancelled,
    /// It was never started: the machine did not fetch or start it in time,
    /// or its agent started again before starting it.
    Abandoned,
    /// A state this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl AttemptState {
    /// Whether nothing more happens to the attempt. A final attempt holds no
    /// capacity.
    #[must_use]
    pub fn is_final(self) -> bool {
        !matches!(
            self,
            AttemptState::Reserved
                | AttemptState::Dispatched
                | AttemptState::Running
                | AttemptState::Uncertain
        )
    }

    /// Whether its program may have run, so that its outcome matters to the
    /// task's retry policy.
    #[must_use]
    pub fn may_have_run(self) -> bool {
        matches!(
            self,
            AttemptState::Running
                | AttemptState::Uncertain
                | AttemptState::Succeeded
                | AttemptState::Failed
                | AttemptState::Fenced
                | AttemptState::Expired
        )
    }

    /// The state's name in the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            AttemptState::Reserved => "reserved",
            AttemptState::Dispatched => "dispatched",
            AttemptState::Running => "running",
            AttemptState::Uncertain => "uncertain",
            AttemptState::Succeeded => "succeeded",
            AttemptState::Failed => "failed",
            AttemptState::Refused => "refused",
            AttemptState::Fenced => "fenced",
            AttemptState::Expired => "expired",
            AttemptState::Cancelled => "cancelled",
            AttemptState::Abandoned => "abandoned",
            AttemptState::Unknown => "unknown",
        }
    }
}

impl std::fmt::Display for AttemptState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.slug())
    }
}

/// Why a machine refused an attempt before running anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RefusalKind {
    /// An input's content is not what its digest names. The task fails and
    /// is not run again: the same content would be fetched elsewhere.
    InputMismatch,
    /// An input could not be fetched.
    InputUnavailable,
    /// The runner the attempt needs is missing or broken.
    RunnerUnavailable,
    /// A limit the attempt requires could not be set up.
    LimitUnavailable,
    /// The spec or an input is of a kind the agent does not know.
    Unsupported,
    /// A kind this build does not know, sent by a newer agent.
    #[serde(other)]
    Unknown,
}

/// How an attempt ended, as its machine reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Outcome {
    /// The program exited with success.
    Succeeded {
        /// Its exit code, when the system gives one.
        #[serde(default)]
        exit_code: Option<i32>,
    },
    /// The program exited with an error, was killed, or ran out of time.
    Failed {
        /// Its exit code, when it exited.
        #[serde(default)]
        exit_code: Option<i32>,
        /// What happened, in words.
        reason: String,
    },
    /// Nothing ran: the machine refused it.
    Refused {
        /// Why.
        kind: RefusalKind,
        /// What happened, in words.
        reason: String,
    },
    /// The agent killed it because it could not renew the lease in time.
    Fenced {
        /// What happened, in words.
        reason: String,
    },
    /// It stopped because it was cancelled.
    Cancelled,
    /// An outcome this build does not know, sent by a newer agent. Treated
    /// as a fenced attempt: something ran, and how it ended is not known.
    #[serde(other)]
    Unknown,
}

/// One try at running a task on one machine.
///
/// Its state changes only through the functions of
/// [`lifecycle`](super::lifecycle); every change gives a new
/// [`Attempt::version`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    /// The task.
    pub task: TaskId,
    /// Its generation.
    pub generation: u32,
    /// The machine it was placed on.
    pub machine: MachineId,
    /// The start of the machine's agent it belongs to.
    pub incarnation: u64,
    /// Where it stands.
    pub state: AttemptState,
    /// What it holds of the machine until it is final.
    pub commitment: Commitment,
    /// Why the scheduler chose its machine.
    pub score: Option<Score>,
    /// When it was reserved, in seconds since 1970 (UTC).
    pub reserved_unix: u64,
    /// When its machine fetched it.
    pub dispatched_unix: Option<u64>,
    /// When it started.
    pub started_unix: Option<u64>,
    /// When it became final.
    pub finished_unix: Option<u64>,
    /// Until when it may stay as it is: the reservation's or the dispatch's
    /// deadline, or the lease while it runs or is uncertain.
    pub deadline_unix: u64,
    /// Since when the server has not known how it is doing.
    pub uncertain_since_unix: Option<u64>,
    /// Its program's exit code, when it exited.
    pub exit_code: Option<i32>,
    /// Why it ended as it did.
    pub reason: Option<String>,
    /// The record's version, one higher on every change.
    pub version: u64,
}

impl Attempt {
    /// Its key.
    #[must_use]
    pub fn key(&self) -> AttemptKey {
        AttemptKey {
            task: self.task,
            generation: self.generation,
        }
    }

    /// Its fencing token.
    #[must_use]
    pub fn reference(&self) -> AttemptRef {
        AttemptRef {
            task: self.task,
            generation: self.generation,
            machine: self.machine,
            incarnation: self.incarnation,
        }
    }

    /// Whether it still holds its machine's capacity.
    #[must_use]
    pub fn holds_capacity(&self) -> bool {
        !self.state.is_final()
    }

    /// The attempt moved to `state` at `now`, one version higher.
    #[must_use]
    pub(crate) fn moved(&self, state: AttemptState, now: u64) -> Attempt {
        let mut next = self.clone();
        next.state = state;
        next.version += 1;
        if state.is_final() {
            next.finished_unix = Some(now);
        }
        next
    }

    /// The attempt with `reason`, cut to [`limits::REASON_MAX_BYTES`].
    #[must_use]
    pub(crate) fn because(mut self, reason: &str) -> Attempt {
        self.reason = Some(truncate(reason, limits::REASON_MAX_BYTES));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_states_hold_no_capacity() {
        let active = [
            AttemptState::Reserved,
            AttemptState::Dispatched,
            AttemptState::Running,
            AttemptState::Uncertain,
        ];
        let finals = [
            AttemptState::Succeeded,
            AttemptState::Failed,
            AttemptState::Refused,
            AttemptState::Fenced,
            AttemptState::Expired,
            AttemptState::Cancelled,
            AttemptState::Abandoned,
            AttemptState::Unknown,
        ];
        for state in active {
            assert!(!state.is_final(), "{state}");
        }
        for state in finals {
            assert!(state.is_final(), "{state}");
        }
        assert!(!AttemptState::Dispatched.may_have_run());
        assert!(!AttemptState::Refused.may_have_run());
        assert!(AttemptState::Fenced.may_have_run());
    }

    #[test]
    fn outcomes_read_from_a_newer_agent_are_unknown() {
        let outcome: Outcome =
            serde_json::from_str(r#"{"outcome": "suspended", "why": "x"}"#).unwrap();
        assert_eq!(outcome, Outcome::Unknown);
        let failed: Outcome = serde_json::from_str(
            r#"{"outcome": "failed", "exit_code": 2, "reason": "make: error"}"#,
        )
        .unwrap();
        assert_eq!(
            failed,
            Outcome::Failed {
                exit_code: Some(2),
                reason: "make: error".into()
            }
        );
        let kind: RefusalKind = serde_json::from_str("\"quota\"").unwrap();
        assert_eq!(kind, RefusalKind::Unknown);
    }

    #[test]
    fn keys_and_references_print_what_they_name() {
        let reference = AttemptRef {
            task: TaskId(3),
            generation: 2,
            machine: MachineId(9),
            incarnation: 4,
        };
        assert_eq!(reference.key().to_string(), "3/2");
        assert_eq!(reference.to_string(), "3/2 on machine 9 incarnation 4");
    }
}
