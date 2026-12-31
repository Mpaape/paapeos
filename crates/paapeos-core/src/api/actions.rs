//! The action catalog, operations and the one error envelope (ADR 23).
//!
//! Every action paapeOS can carry out is described once, as an
//! [`ActionSpec`]: the native ones (restart a workload, the pool's and the
//! apps' life cycle, the communications layer) and the actions an operator
//! granted to installed apps. `GET /api/v1/actions` lists them for the
//! caller, `POST /api/v1/actions/{id}` runs one ([`CallRequest`]), and the
//! MCP tools and the command line are generated from the same list, so a
//! client shows an action created tomorrow without a new build.
//!
//! Running an action gives an [`Operation`]: an id, written down before
//! anything changes, that `GET /api/v1/operations/{id}` answers until it
//! ends. An action that keeps going after its call returned (a restart is
//! only done when every replica is ready again) is followed, so an agent
//! whose call timed out asks the operation instead of guessing.
//!
//! Every refusal of these routes, of the MCP action tools and of the
//! command line is one [`ErrorBody`]: `{kind, message, hint, retry_after?,
//! needs?, docs?}`, whose [`ErrorKind`]s are listed in
//! `docs/reference/errors.md`.

use crate::apps::ParamKind;
use crate::model::Role;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Where an action comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ActionSource {
    /// paapeOS itself.
    Native,
    /// An installed app, which an operator granted the action.
    App {
        /// The app's id.
        app: String,
    },
    /// A source this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

/// One parameter of an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionParam {
    /// Its name, unique in the action.
    pub name: String,
    /// Its type: the ones an app's manifest uses, and
    /// [`ParamKind::Object`] for the native actions that take a structured
    /// value ([`ActionParam::schema`]).
    #[serde(rename = "type")]
    pub kind: ParamKind,
    /// What it is, in English. For an app's action, the app wrote it:
    /// untrusted text.
    #[serde(default)]
    pub description: String,
    /// Whether it must be given.
    #[serde(default)]
    pub required: bool,
    /// For `string`: most characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u32>,
    /// For `integer`: the smallest value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum: Option<i64>,
    /// For `integer`: the largest value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximum: Option<i64>,
    /// For `choice`: the allowed values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// For `object`: its JSON Schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
}

impl ActionParam {
    /// A parameter of `kind`, required, with no limit.
    #[must_use]
    pub fn new(name: &str, kind: ParamKind, description: &str) -> ActionParam {
        ActionParam {
            name: name.to_string(),
            kind,
            description: description.to_string(),
            required: true,
            max_length: None,
            minimum: None,
            maximum: None,
            choices: Vec::new(),
            schema: None,
        }
    }

    /// The same, not required.
    #[must_use]
    pub fn optional(mut self) -> ActionParam {
        self.required = false;
        self
    }

    /// The JSON Schema of the parameter's value.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::api::actions::ActionParam;
    /// use paapeos_core::apps::ParamKind;
    ///
    /// let mut task = ActionParam::new("task", ParamKind::Integer, "The task");
    /// task.minimum = Some(1);
    /// assert_eq!(task.json_schema()["type"], "integer");
    /// assert_eq!(task.json_schema()["minimum"], 1);
    /// ```
    #[must_use]
    pub fn json_schema(&self) -> Value {
        let mut schema = match self.kind {
            ParamKind::String => {
                let mut schema = Map::new();
                schema.insert("type".into(), "string".into());
                if let Some(max) = self.max_length {
                    schema.insert("maxLength".into(), max.into());
                }
                schema
            }
            ParamKind::Integer => {
                let mut schema = Map::new();
                schema.insert("type".into(), "integer".into());
                if let Some(min) = self.minimum {
                    schema.insert("minimum".into(), min.into());
                }
                if let Some(max) = self.maximum {
                    schema.insert("maximum".into(), max.into());
                }
                schema
            }
            ParamKind::Boolean => {
                let mut schema = Map::new();
                schema.insert("type".into(), "boolean".into());
                schema
            }
            ParamKind::Choice => {
                let mut schema = Map::new();
                schema.insert("type".into(), "string".into());
                // Of the values an app offers in its form, only the app knows.
                if !self.choices.is_empty() {
                    schema.insert("enum".into(), self.choices.clone().into());
                }
                schema
            }
            ParamKind::Date => {
                let mut schema = Map::new();
                schema.insert("type".into(), "string".into());
                schema.insert("format".into(), "date".into());
                schema
            }
            // Text and never a number, which would not be exact; or the name
            // an app gave a file; or the chosen ones of several, with commas.
            ParamKind::Decimal
            | ParamKind::Amount
            | ParamKind::Photo
            | ParamKind::File
            | ParamKind::Many => {
                let mut schema = Map::new();
                schema.insert("type".into(), "string".into());
                schema
            }
            ParamKind::Object => match &self.schema {
                Some(Value::Object(schema)) => schema.clone(),
                _ => {
                    let mut schema = Map::new();
                    schema.insert("type".into(), "object".into());
                    schema
                }
            },
            ParamKind::Unknown => Map::new(),
        };
        if !self.description.is_empty() {
            schema.insert("description".into(), self.description.clone().into());
        }
        Value::Object(schema)
    }
}

/// What one action is, does and takes: the single description every
/// surface (the API, MCP, the command line, the screens) is drawn from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionSpec {
    /// Its id: a word for a native action (`restart_workload`), and
    /// `app.<app>.<action>` for an app's.
    pub id: String,
    /// Its name for people, in English.
    pub title: String,
    /// What it does, in English. For an app's action, the app wrote the
    /// title and the confirmation: untrusted text.
    pub description: String,
    /// What it takes.
    #[serde(default)]
    pub params: Vec<ActionParam>,
    /// The least role that may run it.
    pub role: Role,
    /// The question a person answers before it runs, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    /// Whether it changes or removes something that is not easily put back.
    #[serde(default)]
    pub destructive: bool,
    /// Whether it can be tried without changing anything (`dry_run`).
    #[serde(default)]
    pub dry_run: bool,
    /// Whether its operation goes on after the call returned, and is
    /// followed until it is done (a restart: until every replica is ready).
    #[serde(default)]
    pub follows: bool,
    /// Where it comes from.
    pub source: ActionSource,
}

impl ActionSpec {
    /// The name of its MCP tool: the id, with each `.` written `__` so
    /// that every MCP client accepts it (`app__finance__mark_paid`).
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::api::actions::ActionSpec;
    ///
    /// assert_eq!(ActionSpec::tool_name("restart_workload"), "restart_workload");
    /// assert_eq!(ActionSpec::tool_name("app.finance.mark_paid"), "app__finance__mark_paid");
    /// ```
    #[must_use]
    pub fn tool_name(id: &str) -> String {
        id.replace('.', "__")
    }

    /// The JSON Schema of its arguments, as an object.
    #[must_use]
    pub fn input_schema(&self) -> Value {
        let mut properties = Map::new();
        let mut required = Vec::new();
        for param in &self.params {
            properties.insert(param.name.clone(), param.json_schema());
            if param.required {
                required.push(Value::from(param.name.clone()));
            }
        }
        serde_json::json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        })
    }
}

/// The native actions that change or remove something not easily put back,
/// by their ids: those the catalog declares [`destructive`], for whoever
/// builds a button without the catalog at hand.
///
/// [`destructive`]: ActionSpec::destructive
const DESTRUCTIVE: &[&str] = &[
    "app_remove",
    "exposure_apply",
    "files_erase",
    "gaming_release",
    "home_act",
    "media_request_cancel",
    "network_act",
    "people_account_unlink",
    "people_end_session",
    "people_remove",
    "people_revoke_credential",
    "pool_cancel",
    "pool_retry",
    "restart_workload",
    "settings_comms_route_remove",
    "settings_service_remove",
    "study_delete_card",
    "study_delete_deck",
    "updates_forget",
    "updates_index_remove",
];

/// Whether the native action `id` changes or removes something that is not
/// easily put back. What an app says of its own is in its manifest.
///
/// # Examples
///
/// ```
/// use paapeos_core::api::actions::is_destructive;
///
/// assert!(is_destructive("study_delete_deck"));
/// assert!(!is_destructive("media_request"));
/// ```
#[must_use]
pub fn is_destructive(id: &str) -> bool {
    DESTRUCTIVE.contains(&id)
}

/// `GET /api/v1/actions`: the actions the server offers, native first,
/// then the apps' in the order of their ids. Every one is listed, with the
/// role it needs, whatever the caller's; but an app's action for members only
/// to whoever may run it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionList {
    /// The actions.
    pub actions: Vec<ActionSpec>,
}

/// `POST /api/v1/actions/{id}`: run an action.
///
/// An `Idempotency-Key` header makes the call safe to send again: the
/// same caller with the same key gets the first call's operation, and the
/// action runs once.
///
/// # Examples
///
/// ```
/// use paapeos_core::api::actions::CallRequest;
///
/// let call: CallRequest = serde_json::from_value(serde_json::json!({
///     "arguments": { "task": 7 }, "dry_run": true
/// }))?;
/// assert!(call.dry_run);
/// assert!(serde_json::from_value::<CallRequest>(serde_json::json!({ "args": {} })).is_err());
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallRequest {
    /// The arguments by name, as the action's [`ActionParam`]s say.
    #[serde(default)]
    pub arguments: Map<String, Value>,
    /// Check and say what would happen, changing nothing and recording
    /// nothing.
    #[serde(default)]
    pub dry_run: bool,
}

/// An operation's id: `op-` and 16 hexadecimal digits.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OperationId(pub String);

impl OperationId {
    /// Whether `text` has the shape of an id, so a path that cannot name
    /// one is refused before anything is looked up.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::api::actions::OperationId;
    ///
    /// assert!(OperationId::parse("op-0123456789abcdef").is_some());
    /// assert!(OperationId::parse("op-../../etc").is_none());
    /// ```
    #[must_use]
    pub fn parse(text: &str) -> Option<OperationId> {
        let hex = text.strip_prefix("op-")?;
        (hex.len() == 16 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| OperationId(text.to_string()))
    }
}

impl std::fmt::Display for OperationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where an operation stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum OperationState {
    /// Written down; nothing changed yet.
    Requested,
    /// Carried out, and followed until it is done (a restart whose
    /// replicas are not all ready yet).
    Running,
    /// Done, and seen done.
    Succeeded,
    /// Tried, and it failed (or did not finish in time).
    Failed,
    /// Refused before anything changed.
    Refused,
    /// Carried out, but its end could not be seen (nothing reads the
    /// cluster, or the server stopped following it). Look before trying
    /// again.
    Uncertain,
    /// A state this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl OperationState {
    /// Whether it will not change again.
    #[must_use]
    pub fn is_final(self) -> bool {
        !matches!(self, OperationState::Requested | OperationState::Running)
    }
}

/// One run of an action: `GET /api/v1/operations/{id}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    /// Its id. The audit events of the run carry it.
    pub id: OperationId,
    /// The action's id.
    pub action: String,
    /// Who asked, as the audit log names them.
    pub actor: String,
    /// Where it stands.
    pub state: OperationState,
    /// Why it stands there, in a sentence; may quote a service or an app
    /// (untrusted text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// What the action answered, as its own route would (the audit event
    /// of a restart, the task submitted...). Never a secret but the one an
    /// action hands out once (a new app's secret).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// The caller's `Idempotency-Key`, when it sent one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    /// When it was requested, unix seconds.
    pub created_unix: u64,
    /// When it last changed, unix seconds.
    pub updated_unix: u64,
}

/// What `POST /api/v1/actions/{id}` answers when it ran or was refused
/// after it was written down: the operation, and whether this was a
/// repeated `Idempotency-Key` (nothing ran again).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallAnswer {
    /// The operation.
    pub operation: Operation,
    /// Whether the key was seen before and nothing ran.
    #[serde(default)]
    pub replayed: bool,
}

/// What a `dry_run` answers: what would happen, and nothing stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DryRun {
    /// The action's id.
    pub action: String,
    /// Always `true`, so the answer is never mistaken for a run.
    pub dry_run: bool,
    /// Whether it would be carried out now.
    pub would_run: bool,
    /// Why, or what it would do, in a sentence.
    pub reason: String,
    /// What the check found, as the action defines it (for `pool_submit`,
    /// the machine the scheduler would choose and every verdict).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Value>,
}

/// The kind of an [`ErrorBody`]: a word a client acts on. The list is in
/// `docs/reference/errors.md`, and a test fails when one is missing there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ErrorKind {
    /// Not signed in.
    Unauthorized,
    /// Signed in, but the role, a browser session's CSRF token or a policy
    /// does not allow it.
    Forbidden,
    /// The arguments break a rule; `needs` names the parameter.
    Invalid,
    /// What the call names does not exist.
    NotFound,
    /// No action has that id, or the caller cannot see it.
    UnknownAction,
    /// The thing is not in a state that allows it.
    State,
    /// Someone changed the same records first; asking again may succeed.
    Conflict,
    /// The same `Idempotency-Key` was sent for another action or other
    /// arguments.
    IdempotencyConflict,
    /// The action cannot be tried without running (`dry_run`).
    DryRunUnsupported,
    /// Too many actions in a short time; `retry_after` says when to try.
    TooMany,
    /// The module is switched off; `needs` names the setting.
    Disabled,
    /// No configured service can do it; `needs` names what is missing.
    NotConfigured,
    /// The app was not granted the action.
    NotGranted,
    /// The far end (a cluster, an app, a channel) was tried and failed.
    Failed,
    /// The store or the audit log cannot be used: nothing was done.
    Unavailable,
    /// A kind this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl ErrorKind {
    /// Every kind the server sends.
    pub const ALL: [ErrorKind; 15] = [
        ErrorKind::Unauthorized,
        ErrorKind::Forbidden,
        ErrorKind::Invalid,
        ErrorKind::NotFound,
        ErrorKind::UnknownAction,
        ErrorKind::State,
        ErrorKind::Conflict,
        ErrorKind::IdempotencyConflict,
        ErrorKind::DryRunUnsupported,
        ErrorKind::TooMany,
        ErrorKind::Disabled,
        ErrorKind::NotConfigured,
        ErrorKind::NotGranted,
        ErrorKind::Failed,
        ErrorKind::Unavailable,
    ];

    /// Its word, as the envelope writes it.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            ErrorKind::Unauthorized => "unauthorized",
            ErrorKind::Forbidden => "forbidden",
            ErrorKind::Invalid => "invalid",
            ErrorKind::NotFound => "not_found",
            ErrorKind::UnknownAction => "unknown_action",
            ErrorKind::State => "state",
            ErrorKind::Conflict => "conflict",
            ErrorKind::IdempotencyConflict => "idempotency_conflict",
            ErrorKind::DryRunUnsupported => "dry_run_unsupported",
            ErrorKind::TooMany => "too_many",
            ErrorKind::Disabled => "disabled",
            ErrorKind::NotConfigured => "not_configured",
            ErrorKind::NotGranted => "not_granted",
            ErrorKind::Failed => "failed",
            ErrorKind::Unavailable => "unavailable",
            ErrorKind::Unknown => "unknown",
        }
    }

    /// The HTTP status the API answers with it.
    #[must_use]
    pub fn status(self) -> u16 {
        match self {
            ErrorKind::Unauthorized => 401,
            ErrorKind::Forbidden | ErrorKind::NotGranted => 403,
            ErrorKind::Invalid | ErrorKind::DryRunUnsupported => 400,
            ErrorKind::NotFound | ErrorKind::UnknownAction => 404,
            ErrorKind::State | ErrorKind::Conflict | ErrorKind::IdempotencyConflict => 409,
            ErrorKind::TooMany => 429,
            ErrorKind::Disabled | ErrorKind::NotConfigured | ErrorKind::Unavailable => 503,
            ErrorKind::Failed => 502,
            ErrorKind::Unknown => 500,
        }
    }

    /// What to do about it, in a sentence.
    #[must_use]
    pub fn hint(self) -> &'static str {
        match self {
            ErrorKind::Unauthorized => "send an API token as Authorization: Bearer",
            ErrorKind::Forbidden => "ask an operator, or use an operator's token; a browser session sends its CSRF token in X-CSRF-Token",
            ErrorKind::Invalid => "fix the argument named in needs; GET /api/v1/actions lists what each action takes",
            ErrorKind::NotFound => "check the id; it may have ended and been forgotten",
            ErrorKind::UnknownAction => "GET /api/v1/actions lists the actions this server offers",
            ErrorKind::State => "read its state again before asking",
            ErrorKind::Conflict => "read it again and ask again",
            ErrorKind::IdempotencyConflict => "use a new Idempotency-Key for a different call",
            ErrorKind::DryRunUnsupported => "call it without dry_run, or not at all",
            ErrorKind::TooMany => "wait retry_after seconds, then ask again",
            ErrorKind::Disabled => "the owner switches on the setting named in needs",
            ErrorKind::NotConfigured => "the owner configures what needs names",
            ErrorKind::NotGranted => "an operator updates the app with that grant",
            ErrorKind::Failed => "look at the operation and the service before trying again",
            ErrorKind::Unavailable => "nothing was done; try again later",
            ErrorKind::Unknown => "read message",
        }
    }
}

/// The one error envelope of the action routes, the MCP action tools and
/// the command line. `error` repeats `message`, for clients that read only
/// that field, as every refusal of the API has carried since 0.9.
///
/// # Examples
///
/// ```
/// use paapeos_core::api::actions::{ErrorBody, ErrorKind};
///
/// let body = ErrorBody::new(ErrorKind::TooMany, "slow down").retry_after(30);
/// let json = serde_json::to_value(&body)?;
/// assert_eq!(json["kind"], "too_many");
/// assert_eq!(json["retry_after"], 30);
/// assert_eq!(json["error"], "slow down");
/// assert!(json["hint"].as_str().is_some());
/// let newer: ErrorBody = serde_json::from_value(serde_json::json!({
///     "kind": "quota", "message": "m", "hint": "h"
/// }))?;
/// assert_eq!(newer.kind, ErrorKind::Unknown);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// The kind.
    pub kind: ErrorKind,
    /// What happened, in a sentence. May quote a service or an app.
    pub message: String,
    /// What to do about it.
    #[serde(default)]
    pub hint: String,
    /// Seconds to wait before asking again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after: Option<u64>,
    /// What is missing: a parameter, a setting, a role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs: Option<String>,
    /// Where to read more, a path of the documentation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs: Option<String>,
    /// The message again.
    #[serde(default)]
    pub error: String,
}

impl ErrorBody {
    /// An envelope of `kind`, with its usual hint.
    #[must_use]
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> ErrorBody {
        let message = message.into();
        ErrorBody {
            kind,
            hint: kind.hint().to_string(),
            retry_after: None,
            needs: None,
            docs: Some(format!("docs/reference/errors.md#{}", kind.slug())),
            error: message.clone(),
            message,
        }
    }

    /// With `retry_after`, at least one second.
    #[must_use]
    pub fn retry_after(mut self, seconds: u64) -> ErrorBody {
        self.retry_after = Some(seconds.max(1));
        self
    }

    /// With `needs`.
    #[must_use]
    pub fn needs(mut self, needs: impl Into<String>) -> ErrorBody {
        self.needs = Some(needs.into());
        self
    }
}

impl std::fmt::Display for ErrorBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind.slug(), self.message)
    }
}

impl From<crate::api::pool::PoolRefusalKind> for ErrorKind {
    fn from(kind: crate::api::pool::PoolRefusalKind) -> ErrorKind {
        use crate::api::pool::PoolRefusalKind as P;
        match kind {
            P::Disabled => ErrorKind::Disabled,
            P::Invalid | P::Enrolment => ErrorKind::Invalid,
            P::Policy => ErrorKind::Forbidden,
            P::NotCurrent | P::OldIncarnation | P::State => ErrorKind::State,
            P::Conflict => ErrorKind::Conflict,
            P::NotFound => ErrorKind::NotFound,
            _ => ErrorKind::Unknown,
        }
    }
}

impl From<crate::api::apps::AppRefusalKind> for ErrorKind {
    fn from(kind: crate::api::apps::AppRefusalKind) -> ErrorKind {
        use crate::api::apps::AppRefusalKind as A;
        match kind {
            A::Forbidden | A::HostNotAllowed => ErrorKind::Forbidden,
            A::Off => ErrorKind::Disabled,
            A::Invalid => ErrorKind::Invalid,
            A::NotFound | A::NotOffered => ErrorKind::NotFound,
            A::Conflict => ErrorKind::Conflict,
            A::Unreachable => ErrorKind::Failed,
            A::Disabled => ErrorKind::State,
            A::NotGranted => ErrorKind::NotGranted,
            A::TooMany => ErrorKind::TooMany,
            _ => ErrorKind::Unknown,
        }
    }
}

impl From<crate::api::comms::CommsRefusalKind> for ErrorKind {
    fn from(kind: crate::api::comms::CommsRefusalKind) -> ErrorKind {
        use crate::api::comms::CommsRefusalKind as C;
        match kind {
            C::Disabled => ErrorKind::Disabled,
            C::Forbidden => ErrorKind::Forbidden,
            C::Invalid | C::Unroutable => ErrorKind::Invalid,
            C::NotFound => ErrorKind::NotFound,
            C::State => ErrorKind::State,
            C::TooMany => ErrorKind::TooMany,
            _ => ErrorKind::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ERRORS: &str = include_str!("../../../../docs/reference/errors.md");

    #[test]
    fn every_error_kind_is_documented() {
        for kind in ErrorKind::ALL {
            let heading = format!("### `{}`", kind.slug());
            assert!(
                ERRORS.contains(&heading),
                "docs/reference/errors.md has no heading {heading}"
            );
            let json = serde_json::to_value(kind).unwrap();
            assert_eq!(json, kind.slug(), "the slug and the JSON word differ");
            assert_ne!(kind.status(), 500, "{} has no status", kind.slug());
        }
    }

    #[test]
    fn every_refusal_kind_of_the_use_cases_maps_to_a_documented_kind() {
        use crate::api::apps::AppRefusalKind as A;
        use crate::api::comms::CommsRefusalKind as C;
        use crate::api::pool::PoolRefusalKind as P;
        let pool = [
            P::Disabled,
            P::Invalid,
            P::Policy,
            P::Enrolment,
            P::NotCurrent,
            P::OldIncarnation,
            P::State,
            P::Conflict,
            P::NotFound,
        ];
        let apps = [
            A::Forbidden,
            A::Off,
            A::Invalid,
            A::NotFound,
            A::Conflict,
            A::HostNotAllowed,
            A::Unreachable,
            A::Disabled,
            A::NotGranted,
            A::NotOffered,
            A::TooMany,
        ];
        let comms = [
            C::Disabled,
            C::Forbidden,
            C::Invalid,
            C::NotFound,
            C::State,
            C::Unroutable,
            C::TooMany,
        ];
        let kinds = pool
            .into_iter()
            .map(ErrorKind::from)
            .chain(apps.into_iter().map(ErrorKind::from))
            .chain(comms.into_iter().map(ErrorKind::from));
        for kind in kinds {
            assert!(ErrorKind::ALL.contains(&kind), "{kind:?} is not documented");
        }
    }

    #[test]
    fn operations_read_back_and_newer_states_are_unknown() {
        let operation = Operation {
            id: OperationId("op-0000000000000001".into()),
            action: "restart_workload".into(),
            actor: "ops".into(),
            state: OperationState::Running,
            detail: Some("1 of 2 replicas ready".into()),
            result: None,
            idempotency_key: Some("k".into()),
            created_unix: 1,
            updated_unix: 2,
        };
        let json = serde_json::to_value(&operation).unwrap();
        assert_eq!(json["state"], "running");
        assert_eq!(
            serde_json::from_value::<Operation>(json).unwrap(),
            operation
        );
        let newer: OperationState = serde_json::from_value(serde_json::json!("paused")).unwrap();
        assert_eq!(newer, OperationState::Unknown);
        assert!(newer.is_final() && !OperationState::Running.is_final());
    }

    #[test]
    fn a_spec_gives_the_schema_of_its_arguments() {
        let mut kind = ActionParam::new("kind", ParamKind::Choice, "");
        kind.choices = vec!["Deployment".into()];
        let spec = ActionSpec {
            id: "restart_workload".into(),
            title: "Restart".into(),
            description: "d".into(),
            params: vec![
                kind,
                ActionParam::new("note", ParamKind::String, "").optional(),
            ],
            role: Role::Operator,
            confirm: None,
            destructive: true,
            dry_run: true,
            follows: true,
            source: ActionSource::Native,
        };
        let schema = spec.input_schema();
        assert_eq!(schema["properties"]["kind"]["enum"][0], "Deployment");
        assert_eq!(schema["required"], serde_json::json!(["kind"]));
        let json = serde_json::to_value(&spec).unwrap();
        assert_eq!(json["role"], "operator");
        assert_eq!(json["source"]["kind"], "native");
        assert_eq!(serde_json::from_value::<ActionSpec>(json).unwrap(), spec);
    }
}
