//! The pool's part of the JSON API: what operators, viewers and machines
//! send and get back, under `/api/v1/pool/...` and `/api/v1/tasks/...`.
//!
//! The routes themselves are declared in the web layer's route catalog,
//! the single source of paths and access rules; these are the bodies. Who
//! may call what:
//!
//! - **viewers** read machines, tasks, attempts and logs (always redacted);
//! - **operators** also create enrolment tokens, submit, cancel and retry
//!   tasks, and drain, label and remove machines; every one of these is
//!   audited;
//! - a **machine** (its own credential, role
//!   [`Role::Machine`](crate::model::Role::Machine)) only starts a session,
//!   sends heartbeats, asks for work and reports on its own attempts;
//! - **joining** needs no sign-in, only a single-use enrolment token.
//!
//! Every value that is a secret (an enrolment token, a machine credential,
//! a sensitive environment value) is kept out of `Debug` output, and the
//! read routes only show tasks [redacted](crate::pool::Task::redacted).

use crate::pool::{
    limits, validate_name, Attempt, AttemptKey, AttemptRef, Availability, Connectivity, Input,
    LogChunk, LogCursor, LogStream, Machine, MachineId, MaintenanceReport, Outcome, Registration,
    Requirements, RunnerKind, Sample, Task, TaskId, TaskSpec, TaskState, Timing, ValidationError,
    Verdict,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const HIDDEN: &str = "[hidden]";

/// The clocks an agent follows, from the server's [`Timing`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentTiming {
    /// Send a heartbeat this often.
    pub heartbeat_seconds: u64,
    /// A lease lasts this long after the heartbeat that renewed it was
    /// sent; kill the attempt when it runs out.
    pub lease_seconds: u64,
    /// Hold a request for work open at most this long.
    pub poll_seconds: u64,
}

impl From<&Timing> for AgentTiming {
    fn from(timing: &Timing) -> AgentTiming {
        AgentTiming {
            heartbeat_seconds: timing.heartbeat_seconds,
            lease_seconds: timing.lease_seconds,
            poll_seconds: timing.poll_seconds,
        }
    }
}

// ---------------------------------------------------------------- operators

/// `POST /api/v1/pool/enrolments` (operator): a new single-use enrolment
/// token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct CreateEnrolment {
    /// How long it is valid, between
    /// [`limits::ENROLMENT_TTL_MIN_SECONDS`] and
    /// [`limits::ENROLMENT_TTL_MAX_SECONDS`]; `[pool]
    /// enrolment_ttl_seconds` when not given.
    #[serde(default)]
    pub ttl_seconds: Option<u64>,
    /// What it is for, for the audit log.
    #[serde(default)]
    pub note: Option<String>,
    /// The machine it enrols again, when it is for one already in the pool
    /// (an agent that lost its credential, or a cluster node that gets an
    /// agent): only that machine's physical identity may use it. Without
    /// it, the token only adds new machines.
    #[serde(default)]
    pub machine: Option<MachineId>,
}

impl CreateEnrolment {
    /// Checks the validity and the note.
    ///
    /// # Errors
    ///
    /// The [`ValidationError`] of the field at fault.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if let Some(ttl) = self.ttl_seconds {
            if !(limits::ENROLMENT_TTL_MIN_SECONDS..=limits::ENROLMENT_TTL_MAX_SECONDS)
                .contains(&ttl)
            {
                return Err(ValidationError::OutOfRange {
                    field: "ttl_seconds".into(),
                    min: limits::ENROLMENT_TTL_MIN_SECONDS,
                    max: limits::ENROLMENT_TTL_MAX_SECONDS,
                });
            }
        }
        if let Some(note) = &self.note {
            if note.len() > limits::DESCRIPTION_MAX || note.chars().any(char::is_control) {
                return Err(ValidationError::Characters {
                    field: "note".into(),
                    allowed: "up to 128 bytes of text without control characters",
                });
            }
        }
        Ok(())
    }
}

/// The answer to [`CreateEnrolment`]: the token, shown this once. Only its
/// hash is kept.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrolmentCreated {
    /// The token, to hand to the agent of the machine that joins.
    pub token: String,
    /// When it expires, as an RFC 3339 timestamp in UTC.
    pub expires_at: String,
}

impl EnrolmentCreated {
    /// The address of the page that enrols a phone with this token, for a
    /// server reached at `server`. The token is in the fragment, which a
    /// browser never sends: it reaches no log.
    ///
    /// # Examples
    ///
    /// ```
    /// let created = paapeos_core::api::pool::EnrolmentCreated {
    ///     token: "paapeos_enrol_x".into(),
    ///     expires_at: String::new(),
    /// };
    /// assert_eq!(
    ///     created.phone_link("https://paapeos.example.org/"),
    ///     "https://paapeos.example.org/pool/phone#paapeos_enrol_x"
    /// );
    /// ```
    #[must_use]
    pub fn phone_link(&self, server: &str) -> String {
        format!("{}/pool/phone#{}", server.trim_end_matches('/'), self.token)
    }
}

impl std::fmt::Debug for EnrolmentCreated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnrolmentCreated")
            .field("token", &HIDDEN)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// A machine as the API shows it: the record and what the server makes of
/// it now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineView {
    /// The machine.
    #[serde(flatten)]
    pub machine: Machine,
    /// Whether the server hears from it.
    pub connectivity: Connectivity,
    /// What is free on it for a new attempt.
    pub available: Availability,
    /// How many attempts hold its capacity.
    pub attempts: u32,
    /// The newer agent version `[pool.upgrade]` wants it to run, once the
    /// release passed the signature check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wanted_agent_version: Option<String>,
}

/// `GET /api/v1/pool/machines`: every machine of the pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineList {
    /// Whether the pool is on (`[pool] enabled`).
    pub enabled: bool,
    /// The machines, by id.
    pub machines: Vec<MachineView>,
}

/// `POST /api/v1/pool/machines/{id}/drain` (operator): drain a machine, or
/// let it take work again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrainRequest {
    /// `true` to drain, `false` to resume.
    pub drain: bool,
}

/// `PUT /api/v1/pool/machines/{id}/labels` (operator): the operator's
/// labels of a machine, replacing the ones it had. Labels under `self.`
/// come from the machine and are refused here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LabelsRequest {
    /// The labels.
    pub labels: BTreeMap<String, String>,
}

/// The answer to `DELETE /api/v1/pool/machines/{id}` (operator).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineRemoved {
    /// The machine removed.
    pub machine: MachineId,
    /// The attempts it had that were settled with it: abandoned if they had
    /// not started, uncertain if they ran.
    pub attempts: Vec<AttemptKey>,
}

/// The answer to `POST /api/v1/tasks` (operator), whose body is a
/// [`TaskRequest`](crate::pool::TaskRequest).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSubmitted {
    /// The task, redacted.
    pub task: Task,
    /// Whether a task with the same idempotency key existed, and is the one
    /// returned; nothing new was created.
    pub replayed: bool,
}

/// A task in a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSummary {
    /// Its id.
    pub id: TaskId,
    /// Its name.
    pub name: String,
    /// Its kind.
    pub kind: String,
    /// Its profile.
    pub profile: String,
    /// Where it stands.
    pub state: TaskState,
    /// How many attempts it has had.
    pub generation: u32,
    /// The machine of its current attempt.
    pub machine: Option<MachineId>,
    /// Who submitted it.
    pub submitted_by: String,
    /// When, as an RFC 3339 timestamp in UTC.
    pub submitted_at: String,
    /// Why it ended as it did, or waits for an operator.
    pub reason: Option<String>,
    /// Why it waits in the queue.
    pub waiting: Option<String>,
}

impl TaskSummary {
    /// The summary of `task`, whose current attempt (if any) runs on
    /// `machine`.
    #[must_use]
    pub fn of(task: &Task, machine: Option<MachineId>) -> TaskSummary {
        TaskSummary {
            id: task.id,
            name: task.name.clone(),
            kind: task.kind.clone(),
            profile: task.profile.clone(),
            state: task.state,
            generation: task.generation,
            machine,
            submitted_by: task.submitted_by.clone(),
            submitted_at: crate::model::time::rfc3339(task.submitted_unix),
            reason: task.reason.clone(),
            waiting: task.waiting.clone(),
        }
    }
}

/// `GET /api/v1/tasks?active=true&before=<id>&limit=<n>`: tasks, newest
/// first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskList {
    /// Whether the pool is on.
    pub enabled: bool,
    /// The tasks.
    pub tasks: Vec<TaskSummary>,
    /// The `before` that gives the next page, when there is one.
    pub next: Option<TaskId>,
}

/// `GET /api/v1/tasks/{id}`: one task, its attempts, and why it went where
/// it went (or waits).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDetail {
    /// The task, redacted.
    pub task: Task,
    /// Its attempts, oldest first. Outputs and artifacts belong to them.
    pub attempts: Vec<Attempt>,
    /// For a waiting task, what the scheduler last thought of every
    /// machine, with each one's score or reasons; for a placed one, the
    /// verdicts of the pass that placed it when the server still has them.
    #[serde(default)]
    pub why: Vec<Verdict>,
}

/// The answer to `POST /api/v1/tasks/{id}/cancel` and
/// `POST /api/v1/tasks/{id}/retry` (operator).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskChanged {
    /// The task as it is now, redacted.
    pub task: Task,
}

/// One chunk of a task's output, with its attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskLogChunk {
    /// The attempt it came from.
    pub attempt: AttemptKey,
    /// The chunk.
    #[serde(flatten)]
    pub chunk: LogChunk,
}

/// `GET /api/v1/tasks/{id}/logs?after_generation=<g>&after_seq=<n>`: a
/// task's output, oldest first, redacted on a best-effort basis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskLogs {
    /// The chunks.
    pub chunks: Vec<TaskLogChunk>,
    /// Where the next read starts, when there may be more.
    pub next: Option<LogCursor>,
}

// ---------------------------------------------------------------- machines

/// `POST /api/v1/pool/join` (no sign-in): a machine joins with a
/// single-use enrolment token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinRequest {
    /// The enrolment token.
    pub token: String,
    /// What the machine is and offers.
    pub registration: Registration,
    /// The machine's credential, when it joins again from where it had
    /// joined: the proof that it is the machine of this physical identity.
    /// A machine already in the pool is enrolled again only with it, or
    /// with a token made for that machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

impl std::fmt::Debug for JoinRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinRequest")
            .field("token", &HIDDEN)
            .field("registration", &self.registration)
            .field("credential", &self.credential.as_ref().map(|_| HIDDEN))
            .finish()
    }
}

/// The answer to [`JoinRequest`]: the machine's own credential, shown this
/// once. The agent keeps it in a file only its user can read.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinResponse {
    /// The machine's id.
    pub machine: MachineId,
    /// Its name in the pool.
    pub name: String,
    /// Its credential, a bearer token with the machine's role.
    pub credential: String,
    /// The server's clocks.
    pub timing: AgentTiming,
}

impl std::fmt::Debug for JoinResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinResponse")
            .field("machine", &self.machine)
            .field("name", &self.name)
            .field("credential", &HIDDEN)
            .field("timing", &self.timing)
            .finish()
    }
}

/// `POST /api/v1/pool/session` (machine): the agent started. It announces
/// the machine again and gets a new incarnation; whatever the previous
/// start of the agent had is no longer heard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionRequest {
    /// What the machine is and offers now.
    pub registration: Registration,
}

/// The answer to [`SessionRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionResponse {
    /// The machine's id.
    pub machine: MachineId,
    /// The incarnation every later call of this start must name.
    pub incarnation: u64,
    /// The server's clocks.
    pub timing: AgentTiming,
}

/// `POST /api/v1/pool/heartbeat` (machine): load, and the attempts the
/// agent holds (running, or finished and not yet reported).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeartbeatRequest {
    /// The incarnation of this start of the agent.
    pub incarnation: u64,
    /// A new sample of the machine's load; the server sets when it
    /// received it.
    pub sample: Sample,
    /// The attempts it holds.
    #[serde(default)]
    pub held: Vec<AttemptRef>,
    /// The system's packages and pending updates, sent only to a server
    /// whose answers say `wants_packages`: when the package database
    /// changed, and once a day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packages: Option<crate::updates::packages::PackageReport>,
    /// How the security updates the last answer asked for stand
    /// (`maintenance`), sent only while an answer names a run. An end is
    /// sent once a package report read after it was: `packages` of the same
    /// heartbeat, or of the next one that carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance: Option<MaintenanceReport>,
    /// What the machine sees of the network it is on, and the times it was
    /// asked to measure (ADR 94): sent only to a server whose answers say
    /// `wants_network`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<crate::detect::report::NetworkReport>,
}

/// The answer to [`HeartbeatRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeartbeatResponse {
    /// The held attempts whose lease runs [`AgentTiming::lease_seconds`]
    /// more, counted from when the heartbeat was sent.
    pub renewed: Vec<AttemptRef>,
    /// Kill these and forget them: the server does not know them, or they
    /// are no longer current. Report nothing for them.
    pub fence: Vec<AttemptRef>,
    /// Stop these: they were cancelled. Report them `cancelled`.
    pub cancel: Vec<AttemptRef>,
    /// Whether the sample was older than one the server has, and ignored.
    pub sample_ignored: bool,
    /// The server's clocks.
    pub timing: AgentTiming,
    /// The agent version the server asks this machine to run now
    /// (`[pool.upgrade]`), from a release whose signature it checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade: Option<String>,
    /// Whether the server keeps package reports, and so takes them in
    /// heartbeats. An older server says nothing, and refuses the field.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wants_packages: bool,
    /// The run of security updates the server asks this machine for
    /// (ADR 56), named until it ended: only of a machine whose package
    /// report says it can (`can_apply`). It says nothing of what to install.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance: Option<String>,
    /// Whether the server measures its own network (`[network] measure`),
    /// and so takes `network` in heartbeats. An older server says nothing,
    /// and refuses the field.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wants_network: bool,
    /// Whom this machine is to time now, named until its result came. One
    /// machine of a network measures at a time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measure: Option<crate::detect::report::Turn>,
}

/// `POST /api/v1/pool/work` (machine): ask for an attempt to run; the
/// server holds the request open until it has one or the wait ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkRequest {
    /// The incarnation of this start of the agent.
    pub incarnation: u64,
    /// The longest to wait, at most [`AgentTiming::poll_seconds`].
    pub wait_seconds: u64,
}

/// An attempt handed to a machine. The agent checks every input's digest,
/// then asks to start it ([`StartRequest`]), and only runs it once the
/// server accepts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dispatch {
    /// The attempt: name it in every call about it.
    pub attempt: AttemptRef,
    /// The task's name, for the agent's log.
    pub name: String,
    /// What to run. Sensitive values are here, for this machine only;
    /// secrets only by name, for the machine to resolve.
    pub spec: TaskSpec,
    /// What to fetch and check first.
    pub inputs: Vec<Input>,
    /// What it may use; the runner enforces what it can.
    pub requirements: Requirements,
    /// The runner that runs it.
    pub runner: RunnerKind,
    /// The GPU devices it may use, by id.
    pub gpus: Vec<String>,
    /// The scratch directory whose files to upload as artifacts after a
    /// successful run (ADR 29).
    #[serde(default)]
    pub artifacts: Option<String>,
}

/// The answer to [`WorkRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkResponse {
    /// The attempt to run, or nothing when the wait ended first.
    pub work: Option<Dispatch>,
}

/// `POST /api/v1/pool/attempts/start` (machine): may the agent run it now?
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartRequest {
    /// The attempt.
    pub attempt: AttemptRef,
}

/// The answer to [`StartRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartResponse {
    /// Run it (`true`), or forget it: it was cancelled meanwhile.
    pub run: bool,
    /// Its lease runs this long from when the request was sent.
    pub lease_seconds: u64,
}

/// A piece of output an agent sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogPiece {
    /// Its number in the attempt's output, increasing; a resend keeps it.
    pub seq: u64,
    /// The stream.
    pub stream: LogStream,
    /// The text, at most [`limits::LOG_CHUNK_MAX_BYTES`].
    pub text: String,
}

/// The query of `PUT /api/v1/pool/attempts/artifacts` (machine): one piece
/// of a file an attempt leaves behind (ADR 29). The body is the piece's
/// bytes, at most [`ARTIFACT_PIECE_MAX_BYTES`](crate::pool::ARTIFACT_PIECE_MAX_BYTES).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactPiece {
    /// The attempt's task.
    pub task: u64,
    /// The attempt's generation.
    pub generation: u32,
    /// The machine that runs it.
    pub machine: u64,
    /// The incarnation of the agent's start.
    pub incarnation: u64,
    /// The file's name, relative to the task's artifact directory.
    pub name: String,
    /// Where the piece starts in the file.
    pub offset: u64,
    /// The whole file's SHA-256, sent with its last piece.
    #[serde(default)]
    pub sha256: Option<String>,
}

impl ArtifactPiece {
    /// The attempt it names.
    #[must_use]
    pub fn attempt(&self) -> AttemptRef {
        AttemptRef {
            task: TaskId(self.task),
            generation: self.generation,
            machine: MachineId(self.machine),
            incarnation: self.incarnation,
        }
    }
}

/// The answer to [`ArtifactPiece`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactAnswer {
    /// How many bytes of the file the server has.
    pub bytes: u64,
    /// The file, once its last piece arrived and matched its digest.
    #[serde(default)]
    pub artifact: Option<crate::pool::ArtifactInfo>,
}

/// `GET /api/v1/tasks/{id}/artifacts` (viewer): the files a task's attempts
/// left, oldest attempt first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactList {
    /// Whether the pool is on.
    pub enabled: bool,
    /// The files.
    pub artifacts: Vec<crate::pool::ArtifactInfo>,
}

/// The query of `PUT /api/v1/pool/bundles/{digest}` (operator): one piece
/// of an input bundle. The body is the piece's bytes, at most
/// [`BUNDLE_PIECE_MAX_BYTES`](crate::pool::BUNDLE_PIECE_MAX_BYTES).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundlePiece {
    /// Where the piece starts in the bundle.
    pub offset: u64,
    /// Whether this is the last piece: the whole is then checked against
    /// the digest that names it.
    #[serde(default)]
    pub last: bool,
}

/// The answer to [`BundlePiece`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleAnswer {
    /// How many bytes of the bundle the server has.
    pub bytes: u64,
    /// The bundle, once it is complete and matched its digest. A bundle
    /// already kept is answered so to any piece.
    #[serde(default)]
    pub bundle: Option<crate::pool::BundleInfo>,
}

/// `GET /api/v1/pool/bundles` (viewer): the bundles the server keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleList {
    /// Whether the pool is on.
    pub enabled: bool,
    /// The bundles, by digest.
    pub bundles: Vec<crate::pool::BundleInfo>,
}

/// The answer to `DELETE /api/v1/pool/bundles/{digest}` (operator).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleRemoved {
    /// The bundle that was removed.
    pub digest: crate::pool::Digest,
}

/// `POST /api/v1/pool/attempts/logs` (machine): output of an attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogsRequest {
    /// The attempt.
    pub attempt: AttemptRef,
    /// The pieces, in order.
    pub pieces: Vec<LogPiece>,
}

impl LogsRequest {
    /// Checks the size of every piece.
    ///
    /// # Errors
    ///
    /// The [`ValidationError`] of the first piece that is too long.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.pieces.len() > limits::ARGS_MAX {
            return Err(ValidationError::TooMany {
                field: "pieces".into(),
                max: limits::ARGS_MAX,
            });
        }
        match self
            .pieces
            .iter()
            .position(|piece| piece.text.len() > limits::LOG_CHUNK_MAX_BYTES)
        {
            Some(index) => Err(ValidationError::TooLong {
                field: format!("pieces[{index}].text"),
                max: limits::LOG_CHUNK_MAX_BYTES,
            }),
            None => Ok(()),
        }
    }
}

/// The answer to [`LogsRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogsResponse {
    /// How many pieces were new; the others were resends.
    pub accepted: u32,
}

/// `POST /api/v1/pool/attempts/report` (machine): how an attempt ended.
/// The agent sends it again until it is answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportRequest {
    /// The attempt.
    pub attempt: AttemptRef,
    /// How it ended.
    pub outcome: Outcome,
}

/// The answer to [`ReportRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportResponse {
    /// What became of the task.
    pub task: TaskState,
}

// ---------------------------------------------------------------- refusals

/// Why the server refused a call of the pool, as a word a client can act
/// on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PoolRefusalKind {
    /// The pool is off (`[pool] enabled = false`).
    Disabled,
    /// The body breaks a rule.
    Invalid,
    /// The task's profile does not allow it.
    Policy,
    /// The enrolment token is not usable. Which of unknown, used or expired
    /// is not said.
    Enrolment,
    /// The call names an attempt that is not the task's current one: an
    /// older attempt, another machine, or a final one. The agent must kill
    /// and forget it.
    NotCurrent,
    /// The call comes from an older start of the agent. The agent must
    /// start a new session.
    OldIncarnation,
    /// The task or attempt is not in a state that allows it.
    State,
    /// Someone changed the same records first; asking again may succeed.
    Conflict,
    /// What the call names does not exist.
    NotFound,
    /// A kind this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl PoolRefusalKind {
    /// Whether asking again, unchanged, may get past the refusal: a
    /// conflict with another writer. Every other kind is final for the
    /// call as it is.
    #[must_use]
    pub fn is_transient(self) -> bool {
        matches!(self, PoolRefusalKind::Conflict)
    }
}

/// The body of a refused call of the pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolRefusal {
    /// Why, as a word.
    pub kind: PoolRefusalKind,
    /// Why, as a sentence for people. Never a secret.
    pub message: String,
}

/// A [`PoolRefusal`] as the server sends it: its message also under
/// `error`, the field every other refusal of the API carries, so a client
/// that reads only that still says why. A client reads it as a
/// [`PoolRefusal`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolRefusalBody {
    /// The message again, for clients that read only `error`.
    pub error: String,
    /// The refusal.
    #[serde(flatten)]
    pub refusal: PoolRefusal,
}

impl From<PoolRefusal> for PoolRefusalBody {
    fn from(refusal: PoolRefusal) -> PoolRefusalBody {
        PoolRefusalBody {
            error: refusal.message.clone(),
            refusal,
        }
    }
}

/// What `GET /api/v1/tasks` takes, as its query string: the one definition
/// the server reads and the clients write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TasksQuery {
    /// Only tasks that are not final.
    pub active: bool,
    /// Only tasks older than this one: the `next` of the previous page.
    pub before: Option<TaskId>,
    /// At most this many; the server's default when not given.
    pub limit: Option<usize>,
}

impl TasksQuery {
    /// The query string, without `?`; empty when every field is left out.
    #[must_use]
    pub fn query_string(&self) -> String {
        let mut parts = Vec::new();
        if self.active {
            parts.push("active=true".to_string());
        }
        if let Some(before) = self.before {
            parts.push(format!("before={}", before.0));
        }
        if let Some(limit) = self.limit {
            parts.push(format!("limit={limit}"));
        }
        parts.join("&")
    }
}

/// What `GET /api/v1/tasks/{id}/logs` takes, as its query string: the
/// output after a cursor (both of its parts, or neither), and how much.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LogsQuery {
    /// The generation of the cursor.
    pub after_generation: Option<u32>,
    /// The sequence number of the cursor.
    pub after_seq: Option<u64>,
    /// At most this many chunks; the server's default when not given.
    pub limit: Option<usize>,
}

impl LogsQuery {
    /// The output after `cursor`, from the start when `None`.
    #[must_use]
    pub fn after(cursor: Option<LogCursor>) -> LogsQuery {
        LogsQuery {
            after_generation: cursor.map(|cursor| cursor.generation),
            after_seq: cursor.map(|cursor| cursor.seq),
            limit: None,
        }
    }

    /// The cursor it names, `None` for the start.
    ///
    /// # Errors
    ///
    /// A [`ValidationError`] when only one of its two parts is given.
    pub fn cursor(&self) -> Result<Option<LogCursor>, ValidationError> {
        match (self.after_generation, self.after_seq) {
            (Some(generation), Some(seq)) => Ok(Some(LogCursor { generation, seq })),
            (None, None) => Ok(None),
            _ => Err(ValidationError::Rule {
                field: "after_generation".into(),
                rule: "give both after_generation and after_seq, or neither".into(),
            }),
        }
    }

    /// The query string, without `?`; empty when every field is left out.
    #[must_use]
    pub fn query_string(&self) -> String {
        let mut parts = Vec::new();
        if let Some(generation) = self.after_generation {
            parts.push(format!("after_generation={generation}"));
        }
        if let Some(seq) = self.after_seq {
            parts.push(format!("after_seq={seq}"));
        }
        if let Some(limit) = self.limit {
            parts.push(format!("limit={limit}"));
        }
        parts.join("&")
    }
}

/// Checks a machine name sent on its own (a rename), as a registration
/// checks it.
///
/// # Errors
///
/// The [`ValidationError`] of the name.
pub fn validate_machine_name(name: &str) -> Result<(), ValidationError> {
    validate_name("name", name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::{Arch, EnvVar, Os, ProcessSpec, TaskRequest};

    fn registration() -> Registration {
        Registration::new(
            "node-1",
            "identity-node-1-0000",
            Arch::Arm64,
            Os::Linux,
            4,
            4 << 30,
            vec![RunnerKind::Process],
        )
    }

    #[test]
    fn a_refusal_body_carries_error_and_reads_as_a_refusal() {
        let refusal = PoolRefusal {
            kind: PoolRefusalKind::NotCurrent,
            message: "not the current attempt".into(),
        };
        let body = serde_json::to_value(PoolRefusalBody::from(refusal.clone())).unwrap();
        assert_eq!(
            body,
            serde_json::json!({
                "error": "not the current attempt",
                "kind": "not_current",
                "message": "not the current attempt",
            })
        );
        let read: PoolRefusal = serde_json::from_value(body).unwrap();
        assert_eq!(read, refusal);
    }

    #[test]
    fn the_queries_write_what_they_read() {
        assert_eq!(TasksQuery::default().query_string(), "");
        let tasks = TasksQuery {
            active: true,
            before: Some(TaskId(9)),
            limit: Some(20),
        };
        assert_eq!(tasks.query_string(), "active=true&before=9&limit=20");
        let cursor = LogCursor {
            generation: 2,
            seq: 40,
        };
        let logs = LogsQuery::after(Some(cursor));
        assert_eq!(logs.query_string(), "after_generation=2&after_seq=40");
        assert_eq!(logs.cursor(), Ok(Some(cursor)));
        assert_eq!(LogsQuery::default().cursor(), Ok(None));
        let half = LogsQuery {
            after_seq: Some(1),
            ..LogsQuery::default()
        };
        assert!(half.cursor().is_err());
    }

    #[test]
    fn only_a_conflict_is_worth_asking_again() {
        assert!(PoolRefusalKind::Conflict.is_transient());
        for kind in [
            PoolRefusalKind::Disabled,
            PoolRefusalKind::Invalid,
            PoolRefusalKind::Policy,
            PoolRefusalKind::Enrolment,
            PoolRefusalKind::NotCurrent,
            PoolRefusalKind::OldIncarnation,
            PoolRefusalKind::State,
            PoolRefusalKind::NotFound,
            PoolRefusalKind::Unknown,
        ] {
            assert!(!kind.is_transient(), "{kind:?}");
        }
    }

    #[test]
    fn secrets_stay_out_of_debug_output() {
        let created = EnrolmentCreated {
            token: "pe_enrol_secret".into(),
            expires_at: "2026-01-01T00:00:00Z".into(),
        };
        let join = JoinRequest {
            token: "pe_enrol_secret".into(),
            registration: registration(),
            credential: None,
        };
        let joined = JoinResponse {
            machine: MachineId(1),
            name: "node-1".into(),
            credential: "pe_machine_secret".into(),
            timing: AgentTiming::from(&Timing::default()),
        };
        for shown in [
            format!("{created:?}"),
            format!("{join:?}"),
            format!("{joined:?}"),
        ] {
            assert!(!shown.contains("secret"), "{shown}");
            assert!(shown.contains(HIDDEN));
        }
        // The wire carries them: the client needs them once.
        assert!(serde_json::to_string(&joined)
            .unwrap()
            .contains("pe_machine_secret"));
    }

    #[test]
    fn a_dispatch_carries_sensitive_values_but_never_prints_them() {
        let mut spec = ProcessSpec::new("deploy");
        spec.env = vec![
            EnvVar::sensitive("TOKEN", "hunter22-value"),
            EnvVar::secret("KEY", "deploy-key"),
        ];
        let dispatch = Dispatch {
            attempt: AttemptRef {
                task: TaskId(1),
                generation: 1,
                machine: MachineId(1),
                incarnation: 1,
            },
            name: "deploy".into(),
            spec: TaskSpec::Process(spec),
            inputs: Vec::new(),
            requirements: Requirements::default(),
            runner: RunnerKind::Process,
            gpus: Vec::new(),
            artifacts: None,
        };
        assert!(!format!("{dispatch:?}").contains("hunter22-value"));
        let json = serde_json::to_string(&dispatch).unwrap();
        assert!(json.contains("hunter22-value"));
        assert_eq!(serde_json::from_str::<Dispatch>(&json).unwrap(), dispatch);
    }

    #[test]
    fn bodies_refuse_unknown_fields_and_check_their_limits() {
        assert!(serde_json::from_str::<DrainRequest>(r#"{"drain": true, "x": 1}"#).is_err());
        assert!(CreateEnrolment::default().validate().is_ok());
        let short = CreateEnrolment {
            ttl_seconds: Some(1),
            note: None,
            machine: None,
        };
        assert!(short.validate().is_err());
        let noisy = CreateEnrolment {
            ttl_seconds: None,
            note: Some("a\nb".into()),
            machine: None,
        };
        assert!(noisy.validate().is_err());
        let logs = LogsRequest {
            attempt: AttemptRef {
                task: TaskId(1),
                generation: 1,
                machine: MachineId(1),
                incarnation: 1,
            },
            pieces: vec![LogPiece {
                seq: 1,
                stream: LogStream::Stdout,
                text: "x".repeat(limits::LOG_CHUNK_MAX_BYTES + 1),
            }],
        };
        assert_eq!(logs.validate().unwrap_err().field(), "pieces[0].text");
        assert!(validate_machine_name("node 1").is_err());
    }

    #[test]
    fn a_submitted_task_and_a_refusal_survive_a_round_trip() {
        let request = TaskRequest::new(
            "b",
            "build",
            "builds",
            TaskSpec::Process(ProcessSpec::new("cargo")),
        );
        let task = Task::new(TaskId(3), request.clone(), request.requirements, "op", 1);
        let submitted = TaskSubmitted {
            task: task.redacted(),
            replayed: false,
        };
        let json = serde_json::to_string(&submitted).unwrap();
        assert_eq!(
            serde_json::from_str::<TaskSubmitted>(&json).unwrap(),
            submitted
        );
        assert_eq!(
            TaskSummary::of(&task, None).submitted_at,
            "1970-01-01T00:00:01Z"
        );
        let refusal: PoolRefusal =
            serde_json::from_str(r#"{"kind": "rate_limited", "message": "slow down"}"#).unwrap();
        assert_eq!(refusal.kind, PoolRefusalKind::Unknown);
    }

    #[test]
    fn a_machine_view_flattens_the_machine() {
        let machine = Machine::new(MachineId(2), registration(), crate::pool::Origin::Agent, 5);
        let view = MachineView {
            machine,
            connectivity: Connectivity::Stale,
            available: Availability::default(),
            attempts: 0,
            wanted_agent_version: None,
        };
        let json = serde_json::to_value(&view).unwrap();
        assert_eq!(json["name"], "node-1");
        assert_eq!(json["connectivity"], "stale");
        assert_eq!(serde_json::from_value::<MachineView>(json).unwrap(), view);
    }
}
