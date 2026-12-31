//! The action catalog and its one execution path (ADR 23).
//!
//! [`Service::catalog`] lists every action the server offers: the native
//! ones ([`catalog::native`]) of the modules that are on, and the actions
//! an operator granted to enabled apps. [`Service::call`] runs one, the
//! same way whoever asks (the JSON API, MCP, the command line, a screen's
//! button):
//!
//! 1. the action is looked up and its arguments checked against its spec;
//! 2. a dry run checks that the caller may (a rule of access on the service
//!    the call is about, or their role: ADR 49) and says what would happen,
//!    storing nothing;
//! 3. otherwise an [`Operation`] is written down (`requested`), or the one
//!    the caller's `Idempotency-Key` started is answered, and nothing runs
//!    again;
//! 4. the use case runs inside the operation, so every audit event it
//!    writes (its own role check, refusal, `requested` and outcome) carries
//!    the operation's id;
//! 5. an action that goes on after it returned is followed: a restart is
//!    `running` until every replica of the workload is ready again.
//!
//! The use cases keep their access checks, throttles and audit: the catalog
//! adds none of its own on top of a run, and takes none away.

// An envelope is a few strings; refusals are the rare path, and boxing
// them would only add noise to every `?`.
#![allow(clippy::result_large_err)]

mod attention_calls;
pub mod catalog;
mod files_calls;
mod media_calls;
pub mod operations;
pub(crate) mod resource;
mod security_calls;
mod settings_calls;
pub use settings_calls::PROOF;
mod tagging;
#[cfg(test)]
mod tests;
mod updates;

pub use operations::{Begun, Operations};
pub use security_calls::confirmed;
pub(crate) use security_calls::refused_reach;
pub(crate) use tagging::current as operation_now;
pub use tagging::{tagged, within};

use crate::access::Decision;
use crate::events::SubscriptionError;
use crate::updates::told_app;
use crate::{ActionError, Service};
use catalog::*;
use paapeos_core::api::actions::{
    ActionSource, ActionSpec, CallAnswer, CallRequest, DryRun, ErrorBody, ErrorKind, Operation,
    OperationId, OperationState,
};
use paapeos_core::apps::ParamKind;
use paapeos_core::events::Topic;
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal, WorkloadKind, WorkloadRef};
use paapeos_core::people::Asker;
use paapeos_core::ports::{AuditLog, ClusterProvider};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::service::Capability;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How a restart is followed until every replica is ready again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Follow {
    /// Time between two looks at the cluster; the first look waits too,
    /// so the restart has begun.
    pub interval: Duration,
    /// How long it may take before the operation fails.
    pub deadline: Duration,
}

impl Default for Follow {
    /// A look every 3 s, for at most 10 minutes.
    fn default() -> Follow {
        Follow {
            interval: Duration::from_secs(3),
            deadline: Duration::from_secs(600),
        }
    }
}

/// What a call gave.
#[derive(Debug, Clone, PartialEq)]
pub enum Called {
    /// It ran (or the key's earlier run is answered).
    Ran(CallAnswer),
    /// A dry run: what would happen, nothing stored.
    DryRun(DryRun),
}

/// Why a call came back without running: the envelope, and the operation
/// when one was written down before the refusal (its `result` holds what
/// the use case answered, such as the audit event of a refused restart).
#[derive(Debug, Clone, PartialEq)]
pub struct CallError {
    /// The envelope.
    pub body: ErrorBody,
    /// The operation, refused, failed or uncertain.
    pub operation: Option<Operation>,
}

impl From<ErrorBody> for CallError {
    fn from(body: ErrorBody) -> CallError {
        CallError {
            body,
            operation: None,
        }
    }
}

/// What a use case gave, before it is an operation.
struct Ran {
    state: OperationState,
    detail: Option<String>,
    result: Option<Value>,
}

/// Why a use case refused or could not run, with what it answered.
struct Refused {
    body: ErrorBody,
    result: Option<Value>,
}

impl From<ErrorBody> for Refused {
    fn from(body: ErrorBody) -> Refused {
        Refused { body, result: None }
    }
}

fn done(result: Value) -> Ran {
    Ran {
        state: OperationState::Succeeded,
        detail: None,
        result: Some(result),
    }
}

fn json_of<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// `text` cut to `max` characters, without control characters, to quote
/// what a caller sent in a message.
fn quoted(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect()
}

fn pool_error(error: crate::pool::PoolError) -> ErrorBody {
    match error {
        crate::pool::PoolError::Refused(refusal) => {
            let kind = ErrorKind::from(refusal.kind);
            let body = ErrorBody::new(kind, refusal.message);
            if kind == ErrorKind::Forbidden {
                body.needs("role operator")
            } else {
                body
            }
        }
        crate::pool::PoolError::Unavailable(message) => {
            ErrorBody::new(ErrorKind::Unavailable, message)
        }
    }
}

fn app_error(error: crate::apps::AppError) -> ErrorBody {
    match error {
        crate::apps::AppError::Refused(refusal) => {
            let body = ErrorBody::new(ErrorKind::from(refusal.kind), refusal.message);
            match refusal.field {
                Some(field) => body.needs(field),
                None => body,
            }
        }
        crate::apps::AppError::Unavailable(message) => {
            ErrorBody::new(ErrorKind::Unavailable, message)
        }
    }
}

fn comms_error(error: crate::comms::CommsError) -> ErrorBody {
    match error {
        crate::comms::CommsError::Refused(refusal) => {
            ErrorBody::new(ErrorKind::from(refusal.kind), refusal.message)
        }
        crate::comms::CommsError::Unavailable(message) => {
            ErrorBody::new(ErrorKind::Unavailable, message)
        }
    }
}

fn not_chosen(error: SubscriptionError) -> ErrorBody {
    let kind = match &error {
        SubscriptionError::Invalid(_) => ErrorKind::Invalid,
        SubscriptionError::NotTheirs(_) => ErrorKind::Forbidden,
        SubscriptionError::Unavailable(_) => ErrorKind::Unavailable,
    };
    ErrorBody::new(kind, error.to_string())
}

fn studio_error(error: crate::studio::StudioError) -> ErrorBody {
    use crate::studio::StudioErrorKind;
    let body = |kind| ErrorBody::new(kind, error.message.clone());
    match error.kind {
        StudioErrorKind::Forbidden => body(ErrorKind::Forbidden).needs("role operator"),
        StudioErrorKind::NotFound => body(ErrorKind::NotFound),
        StudioErrorKind::Invalid => body(ErrorKind::Invalid),
        StudioErrorKind::NotConfigured => body(ErrorKind::NotConfigured).needs("[studio]"),
        StudioErrorKind::TooMany => body(ErrorKind::TooMany),
        StudioErrorKind::Failed => body(ErrorKind::Failed),
        StudioErrorKind::NotAudited => body(ErrorKind::Unavailable),
    }
}

fn messages_error(refusal: paapeos_core::messages::MessagesRefusal) -> ErrorBody {
    use paapeos_core::messages::MessagesRefusalKind as Kind;
    let kind = match refusal.kind {
        Kind::Anonymous => ErrorKind::Unauthorized,
        Kind::NotFound => ErrorKind::NotFound,
        Kind::Invalid => ErrorKind::Invalid,
        Kind::Encrypted => ErrorKind::State,
        Kind::TooMany => ErrorKind::TooMany,
        _ => ErrorKind::Failed,
    };
    ErrorBody::new(kind, refusal.message)
}

fn study_error(refusal: paapeos_core::study::StudyRefusal) -> ErrorBody {
    use paapeos_core::study::StudyRefusalKind as Kind;
    let kind = match refusal.kind {
        Kind::Anonymous => ErrorKind::Unauthorized,
        Kind::NotFound => ErrorKind::NotFound,
        Kind::Invalid => ErrorKind::Invalid,
        Kind::Full => ErrorKind::State,
        _ => ErrorKind::Unavailable,
    };
    ErrorBody::new(kind, refusal.message)
}

fn off(setting: &str, what: &str) -> ErrorBody {
    ErrorBody::new(ErrorKind::Disabled, format!("{what} is off on this server")).needs(setting)
}

/// The arguments as `T`, or why not.
fn read<T: serde::de::DeserializeOwned>(arguments: &Map<String, Value>) -> Result<T, ErrorBody> {
    paapeos_core::strict::json_value(Value::Object(arguments.clone())).map_err(|error| {
        ErrorBody::new(
            ErrorKind::Invalid,
            format!("the arguments are not valid: {error}"),
        )
    })
}

/// The arguments of a restart as a client before ADR 24 sends them
/// (`namespace`, `Deployment`), in neutral words; any other action's as
/// they are.
fn older_restart(id: &str, mut arguments: Map<String, Value>) -> Map<String, Value> {
    if id != RESTART {
        return arguments;
    }
    if !arguments.contains_key("scope") {
        if let Some(namespace) = arguments.remove("namespace") {
            arguments.insert("scope".to_string(), namespace);
        }
    }
    let neutral = arguments
        .get("kind")
        .and_then(Value::as_str)
        .and_then(|kind| kind.parse::<WorkloadKind>().ok());
    if let Some(kind) = neutral {
        arguments.insert("kind".to_string(), Value::from(kind.as_str()));
    }
    arguments
}

/// Takes the topics of installed apps out of what a person chooses to be told
/// of: which apps there are is not known to the catalog. Whether each is
/// theirs to choose is asked where it is kept.
fn topics_of_apps(spec: &ActionSpec, arguments: &mut Map<String, Value>) -> Map<String, Value> {
    if spec.id != NOTIFICATIONS_CHOOSE {
        return Map::new();
    }
    let (of_apps, rest) = std::mem::take(arguments)
        .into_iter()
        .partition(|(name, on)| {
            matches!(name.parse(), Ok(Topic::App(_) | Topic::Mine(_)))
                && (on == "yes" || on == "no")
        });
    *arguments = rest;
    of_apps
}

/// Checks `arguments` against the parameters of `spec`: no unknown name,
/// every required one, each of its type and within its limits. `null` is
/// taken as absent, and dropped.
fn check(
    spec: &ActionSpec,
    arguments: Map<String, Value>,
) -> Result<Map<String, Value>, ErrorBody> {
    let bad = |name: &str, message: String| ErrorBody::new(ErrorKind::Invalid, message).needs(name);
    let mut arguments = arguments;
    arguments.retain(|_, value| !value.is_null());
    let of_apps = topics_of_apps(spec, &mut arguments);
    if let Some(unknown) = arguments
        .keys()
        .find(|name| !spec.params.iter().any(|param| param.name == **name))
    {
        let unknown = quoted(unknown, 64);
        return Err(bad(
            &unknown,
            format!("{} has no parameter \"{unknown}\"", spec.id),
        ));
    }
    let mut checked = of_apps;
    for param in &spec.params {
        let name = param.name.as_str();
        let Some(value) = arguments.remove(name).filter(|value| !value.is_null()) else {
            if param.required && param.kind.is_file() {
                return Err(bad(name, crate::apps::file_not_given(name)));
            }
            if param.required {
                return Err(bad(name, format!("{name} is required")));
            }
            continue;
        };
        let valid = match param.kind {
            ParamKind::String => value.as_str().is_some_and(|text| {
                param
                    .max_length
                    .is_none_or(|max| text.chars().count() <= max as usize)
            }),
            ParamKind::Integer => value.as_i64().is_some_and(|number| {
                param.minimum.is_none_or(|min| number >= min)
                    && param.maximum.is_none_or(|max| number <= max)
            }),
            ParamKind::Boolean => value.is_boolean(),
            // The app's own declaration, which has their bounds, is held to
            // them where its action runs.
            ParamKind::Date
            | ParamKind::Decimal
            | ParamKind::Amount
            | ParamKind::Photo
            | ParamKind::File
            | ParamKind::Many => value.is_string(),
            ParamKind::Choice if param.choices.is_empty() => value.is_string(),
            ParamKind::Choice => value
                .as_str()
                .is_some_and(|text| param.choices.iter().any(|choice| choice == text)),
            ParamKind::Object => {
                let is = |wanted: &str| match wanted {
                    "array" => value.is_array(),
                    "number" => value.is_number(),
                    "string" => value.is_string(),
                    _ => value.is_object(),
                };
                // One type, or a list of them (a value that may be given
                // as a list or as lines of text).
                match param.schema.as_ref().and_then(|schema| schema.get("type")) {
                    Some(Value::String(wanted)) => is(wanted),
                    Some(Value::Array(types)) => types.iter().filter_map(Value::as_str).any(is),
                    _ => value.is_object(),
                }
            }
            ParamKind::Unknown => false,
        };
        if !valid {
            return Err(bad(
                name,
                format!("{name} is not a valid value for its type"),
            ));
        }
        checked.insert(name.to_string(), value);
    }
    Ok(checked)
}

/// What an action answered, without the secret it hands out once: the
/// operation keeps this, the first answer has the whole.
fn kept(result: &Value) -> Value {
    let mut kept = result.clone();
    if let Value::Object(fields) = &mut kept {
        for secret in ["secret", "token"] {
            if fields.contains_key(secret) {
                fields.insert(secret.to_string(), Value::from("(answered once, not kept)"));
            }
        }
    }
    kept
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RestartArguments {
    /// The `[[services]]` id; may be left out when one service restarts.
    #[serde(default)]
    source: String,
    /// The scope; `namespace` from a client before ADR 24.
    #[serde(alias = "namespace")]
    scope: String,
    kind: String,
    name: String,
}

impl RestartArguments {
    fn parts(self) -> Result<(WorkloadKind, WorkloadRef), ErrorBody> {
        let kind = self
            .kind
            .parse::<WorkloadKind>()
            .map_err(|error| ErrorBody::new(ErrorKind::Invalid, error.to_string()).needs("kind"))?;
        Ok((kind, WorkloadRef::new(self.source, self.scope, self.name)))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ComputerArgument {
    computer: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReleaseArguments {
    computer: String,
    #[serde(default)]
    confirm: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectArguments {
    converter: String,
    console: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetArguments {
    converter: String,
    setting: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConverterArgument {
    converter: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskArgument {
    task: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DrainArguments {
    machine: u64,
    drain: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdArgument {
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateArguments {
    id: String,
    #[serde(default)]
    manifest: Option<String>,
    #[serde(default)]
    grants: Option<paapeos_core::apps::Grants>,
}

/// A conversation of an inbox, with what the action on it takes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConversationArguments {
    inbox: String,
    conversation: String,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NameArgument {
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewCardArguments {
    deck: u64,
    front: String,
    back: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateCardArguments {
    card: u64,
    front: String,
    back: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewArguments {
    card: u64,
    grade: paapeos_core::study::Grade,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeckArgument {
    deck: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CardArgument {
    card: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildArguments {
    project: String,
    export: String,
    commit: String,
}

/// Never for the caller's own device: only that device asks for itself.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WatchArguments {
    source: String,
    item: String,
    player: String,
    resume: Option<bool>,
}

impl WatchArguments {
    fn parts(self) -> (String, crate::media_watch::WatchRequest) {
        let request = crate::media_watch::WatchRequest {
            item: self.item,
            player: Some(self.player),
            own: false,
            platform: None,
            resume: self.resume.unwrap_or(true),
        };
        (self.source, request)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeliveryArgument {
    id: u64,
}

/// How an action on a gaming computer that nothing follows ended: `done`
/// says it when it succeeded.
fn gaming_ended(answer: crate::gaming::GamingAnswer, done: Option<String>) -> Result<Ran, Refused> {
    let result = Some(json_of(&answer.event));
    let (state, detail) = match answer.event.outcome {
        AuditOutcome::Succeeded => (OperationState::Succeeded, done),
        AuditOutcome::Failed(reason) => (OperationState::Failed, Some(reason)),
        AuditOutcome::Refused(reason) => {
            let (kind, needs) = answer.refusal.unwrap_or((ErrorKind::Forbidden, ""));
            let mut body = ErrorBody::new(kind, reason);
            if !needs.is_empty() {
                body = body.needs(needs);
            }
            return Err(Refused { body, result });
        }
        _ => (OperationState::Uncertain, None),
    };
    Ok(Ran {
        state,
        detail,
        result,
    })
}

impl Service {
    /// With `follow` for restarts, instead of [`Follow::default`].
    #[must_use]
    pub fn with_follow(mut self, follow: Follow) -> Service {
        self.follow = follow;
        self
    }

    /// Every action this server offers now: the native ones of the modules
    /// that are on, then the actions operators granted to enabled apps,
    /// whoever may run them.
    pub async fn catalog(&self) -> Vec<ActionSpec> {
        self.listed(None).await
    }

    /// The [`catalog`](Self::catalog) as `asker` reads it: an app's action
    /// for members is listed to whoever may run it and to nobody else.
    pub async fn catalog_for(&self, asker: &Asker) -> Vec<ActionSpec> {
        self.listed(Some(asker)).await
    }

    async fn listed(&self, asker: Option<&Asker>) -> Vec<ActionSpec> {
        let mut specs: Vec<ActionSpec> = native()
            .into_iter()
            .filter(|spec| self.offers(&spec.id) && self.offers_to(asker, &spec.id))
            .collect();
        if let Some(apps) = self.installed_apps().filter(|apps| apps.enabled()) {
            specs.extend(apps.action_specs(asker).await);
        }
        specs
    }

    /// Whether the native action `id` belongs to a module that is on.
    fn offers(&self, id: &str) -> bool {
        if id.starts_with("pool_") {
            self.pool().is_some()
        } else if id.starts_with("app_") {
            self.installed_apps().is_some_and(|apps| apps.enabled())
        } else if id.starts_with("comms_") {
            self.comms().is_some()
        } else if id == EXPOSURE_DECLARE {
            !self.services.is_empty()
        } else if id == EXPOSURE_APPLY {
            self.exposure_settings().apply && !self.providers.enforcers.is_empty()
        } else if id == CERTIFICATES_RENEW {
            !self.providers.renewers.is_empty()
        } else if id == NETWORK_ACT {
            !self.providers.filters.is_empty() || !self.providers.access.is_empty()
        } else if id == NETWORKING_SPEEDTEST {
            self.networking.speedtest.enabled
        } else if id == HOME_ACT {
            self.providers.home.is_some()
        } else if id == MEDIA_WATCH {
            self.providers
                .media
                .iter()
                .any(|provider| provider.catalog_id().is_some())
        } else if id == MEDIA_REQUEST {
            self.providers
                .requests
                .iter()
                .any(|provider| provider.request_id().is_some())
        } else if id == MEDIA_REQUEST_CANCEL {
            self.providers
                .requests
                .iter()
                .any(|provider| provider.request_id().is_some() && provider.withdraws())
        } else if id == MEDIA_SUBTITLE {
            self.providers
                .subtitles
                .iter()
                .any(|provider| provider.subtitle_id().is_some())
        } else if id == GAMING_RELEASE {
            let mut computers = self.providers.gaming.iter();
            computers.any(|one| one.provider.can_release())
        } else if id.starts_with("gaming_") {
            !self.providers.gaming.is_empty()
        } else if id == GAMES_SEND {
            !self.providers.games.is_empty() || !self.providers.gaming.is_empty()
        } else if id.starts_with("consoles_") {
            !self.providers.converters.is_empty()
        } else if id.starts_with("files_") {
            self.files_written(None)
        } else if id.starts_with("messages_") {
            !self.providers.inboxes.is_empty()
        } else if id.starts_with("study_") {
            self.study.is_some()
        } else if id == PACKAGES_READ {
            self.has_packages() && self.state_store.is_some()
        } else if id.starts_with("updates_") {
            self.updates().is_some()
        } else if id == STUDIO_IMAGE {
            !self.studio.workflows.is_empty()
        } else if id == STUDIO_VIDEO {
            self.studio.videos.configured() && self.pool().is_some()
        } else if id == STUDIO_BUILD {
            self.studio.games.configured() && self.pool().is_some()
        } else if id.starts_with("notifications_") {
            self.notifier().is_some()
        } else if id.starts_with("attention_") {
            self.audit_log.is_some()
        } else if id == REPORTS_SOLVE {
            self.state_store.is_some()
        } else {
            true
        }
    }

    /// Whether the native action `id` is listed to `asker`: one on files
    /// only to whoever may do it in some source.
    fn offers_to(&self, asker: Option<&Asker>, id: &str) -> bool {
        match asker {
            Some(asker) if id.starts_with("files_") => {
                self.files_written(Some((asker, file_right(id))))
            }
            _ => true,
        }
    }

    /// The action `id`: a native one, whether or not its module is on, or
    /// an app's while the catalog offers it.
    pub async fn action(&self, id: &str) -> Option<ActionSpec> {
        if id.starts_with("app.") {
            return self.catalog().await.into_iter().find(|spec| spec.id == id);
        }
        // A native action of a module that is off is still found: running
        // it says which setting turns the module on.
        native().into_iter().find(|spec| spec.id == id)
    }

    /// The operation `id`, for the caller who started it. Another caller
    /// gets `None`, as for an id that does not exist: an operation may
    /// hold what an action answered for its caller alone.
    pub fn operation(&self, caller: &Principal, id: &str) -> Option<Operation> {
        let id = OperationId::parse(id)?;
        self.operations
            .get(&id)
            .filter(|operation| operation.actor == caller.name)
    }

    /// The newest `limit` operations `caller` started, newest first.
    pub fn operations_of(&self, caller: &Principal, limit: usize) -> Vec<Operation> {
        self.operations.of(&caller.name, limit)
    }

    /// Runs the action `id` for `actor`. See the [module](self) for the
    /// steps. `key` is the caller's `Idempotency-Key`; `lang` the language
    /// an app, a refused reach or an operation that follows a player answers in.
    ///
    /// # Errors
    ///
    /// A [`CallError`] whose envelope says why it did not run (or why the
    /// run could not be recorded), with the operation when one was
    /// written down.
    pub async fn call(
        &self,
        asker: &Asker,
        id: &str,
        request: CallRequest,
        key: Option<&str>,
        lang: &str,
    ) -> Result<Called, CallError> {
        let Some(actor) = asker.principal() else {
            return Err(ErrorBody::new(ErrorKind::Unauthorized, "sign in to run an action").into());
        };
        let Some(spec) = self.action(id).await else {
            return Err(ErrorBody::new(
                ErrorKind::UnknownAction,
                format!("this server offers no action \"{}\"", quoted(id, 128)),
            )
            .into());
        };
        // An app's action checks its parameters itself, and audits a
        // refusal; a native one is checked here, before anything is
        // written, as its own route always did.
        let arguments = match spec.source {
            ActionSource::Native => check(&spec, older_restart(&spec.id, request.arguments))?,
            _ => request.arguments,
        };
        if request.dry_run {
            if !spec.dry_run {
                return Err(ErrorBody::new(
                    ErrorKind::DryRunUnsupported,
                    format!("{} cannot be tried without running it", spec.id),
                )
                .into());
            }
            let resource = self.resource_of(&spec.id, &arguments);
            let decision = match &resource {
                Some((id, capability)) => self.may_act_on(actor, id, *capability),
                None if actor.role < spec.role || !actor.role.may_read() => Decision::ByRole,
                None => Decision::Allowed,
            };
            match decision {
                Decision::ByRole => {
                    return Err(ErrorBody::new(
                        ErrorKind::Forbidden,
                        format!("{} needs the role {}", spec.id, json_of(&spec.role)),
                    )
                    .needs(format!(
                        "role {}",
                        json_of(&spec.role).as_str().unwrap_or("operator")
                    ))
                    .into());
                }
                Decision::ByRule => {
                    let id = resource.map(|(id, _)| id).unwrap_or_default();
                    let reason = crate::access::only_shown(&id);
                    return Err(ErrorBody::new(ErrorKind::Forbidden, reason)
                        .needs("[access]")
                        .into());
                }
                // One hidden from them is not there for the use case.
                Decision::Allowed | Decision::Hidden => {}
            }
            return self
                .dry_run(asker, actor, &spec, arguments, lang)
                .await
                .map(Called::DryRun)
                .map_err(CallError::from);
        }
        if let Some(key) = key {
            if !operations::valid_key(key) {
                return Err(ErrorBody::new(
                    ErrorKind::Invalid,
                    "the Idempotency-Key must be 1 to 128 visible ASCII characters",
                )
                .needs("Idempotency-Key")
                .into());
            }
        }
        let operation =
            match self
                .operations
                .begin(&actor.name, &spec.id, &arguments, key, time::now_unix())
            {
                Begun::New(operation) => operation,
                Begun::Replayed(operation) => {
                    return Ok(Called::Ran(CallAnswer {
                        operation,
                        replayed: true,
                    }))
                }
                Begun::Conflict => {
                    return Err(ErrorBody::new(
                        ErrorKind::IdempotencyConflict,
                        "this Idempotency-Key was used for another call",
                    )
                    .needs("Idempotency-Key")
                    .into())
                }
            };
        // What following a subtitle's search takes, kept before the run.
        let searched = (spec.id == MEDIA_SUBTITLE).then(|| arguments.clone());
        let ran = within(
            &operation.id.0,
            self.run(asker, actor, &spec, arguments, key, lang),
        )
        .await;
        let now = time::now_unix();
        match ran {
            Ok(ran) => {
                let stored = ran.result.as_ref().map(kept);
                let updated = self
                    .operations
                    .set(&operation.id, ran.state, ran.detail, stored, now)
                    .unwrap_or(operation);
                if let Some(searched) = searched.filter(|_| ran.state == OperationState::Running) {
                    self.follow_subtitle(&updated, searched, lang);
                } else if spec.id.starts_with("files_") {
                    // The work ends the operation itself.
                } else if spec.follows && ran.state == OperationState::Running {
                    match ran
                        .result
                        .as_ref()
                        .and_then(|result| result["watch"].as_str())
                    {
                        Some(watch) => {
                            let lang = Lang::parse(lang).unwrap_or(Lang::En);
                            self.follow_watch(&updated, watch.to_string(), lang);
                        }
                        None => self.follow_restart(&updated),
                    }
                }
                let mut answer = updated;
                if ran.result.is_some() {
                    answer.result = ran.result;
                }
                Ok(Called::Ran(CallAnswer {
                    operation: answer,
                    replayed: false,
                }))
            }
            Err(refused) => {
                let state = match refused.body.kind {
                    ErrorKind::Failed => OperationState::Failed,
                    // The request may have been carried out before its
                    // result could not be written.
                    ErrorKind::Unavailable => OperationState::Uncertain,
                    _ => OperationState::Refused,
                };
                if state == OperationState::Refused {
                    if let Some(key) = key {
                        self.operations.release(&actor.name, key);
                    }
                }
                let updated = self.operations.set(
                    &operation.id,
                    state,
                    Some(refused.body.message.clone()),
                    refused.result,
                    now,
                );
                Err(CallError {
                    body: refused.body,
                    operation: updated,
                })
            }
        }
    }

    /// Runs the use case of `spec`, inside its operation.
    async fn run(
        &self,
        asker: &Asker,
        actor: &Principal,
        spec: &ActionSpec,
        arguments: Map<String, Value>,
        key: Option<&str>,
        lang: &str,
    ) -> Result<Ran, Refused> {
        if let ActionSource::App { app } = &spec.source {
            let action = spec
                .id
                .strip_prefix(&format!("app.{app}."))
                .unwrap_or_default();
            let Some(apps) = self.installed_apps() else {
                return Err(off("[app_platform] enabled", "installing apps").into());
            };
            let done = apps
                .run_action(asker, actor, app, action, arguments, lang)
                .await
                .map_err(app_error)?;
            let state = match done.event.outcome {
                AuditOutcome::Succeeded => OperationState::Succeeded,
                _ => OperationState::Failed,
            };
            return Ok(Ran {
                state,
                detail: done.message.clone(),
                result: Some(json_of(&done)),
            });
        }
        match spec.id.as_str() {
            RESTART => self.run_restart(actor, arguments).await,
            NETWORK_ACT => self.run_network(actor, arguments).await,
            EXPOSURE_DECLARE | EXPOSURE_APPLY | CERTIFICATES_RENEW => {
                self.run_exposure(actor, &spec.id, &arguments, lang).await
            }
            NETWORKING_SPEEDTEST => self.run_networking_speedtest(actor).await,
            HOME_ACT => self.run_home(asker, actor, arguments).await,
            MEDIA_WATCH => self.run_watch(asker, arguments, lang).await,
            MEDIA_REQUEST => self.run_media_request(actor, arguments, lang).await,
            MEDIA_REQUEST_CANCEL => self.run_media_request_cancel(actor, arguments, lang).await,
            MEDIA_SUBTITLE => self.run_media_subtitle(actor, arguments, lang).await,
            REPORTS_SOLVE => self.run_reports_solve(actor, &arguments).await,
            PACKAGES_READ => self.run_packages_read(actor, &arguments).await,
            ATTENTION_STOP | ATTENTION_RESUME => {
                self.run_attention(actor, &spec.id, &arguments).await
            }
            GAMING_WAKE | GAMING_WAKE_CANCEL => self.run_gaming(asker, &spec.id, arguments).await,
            GAMING_PLAY => self.run_gaming_play(asker, arguments, lang).await,
            GAMING_RELEASE => self.run_gaming_release(asker, arguments, lang).await,
            GAMES_SEND => self.run_games_send(asker, arguments, lang).await,
            CONSOLES_SELECT | CONSOLES_SET | CONSOLES_RESTORE => {
                self.run_consoles(asker, &spec.id, arguments).await
            }
            id if id.starts_with("files_") => self.run_files(asker, id, arguments).await,
            id if id.starts_with("messages_") => self.run_messages(asker, id, arguments).await,
            id if id.starts_with("study_") => self.run_study(asker, id, arguments).await,
            id if id.starts_with("updates_") => self.run_updates(actor, id, arguments).await,
            STUDIO_IMAGE => {
                let request = read(&arguments)?;
                let generated = self.generate_image(actor, &request).await;
                Ok(done(json_of(&generated.map_err(studio_error)?)))
            }
            STUDIO_VIDEO => {
                let request = read(&arguments)?;
                let submitted = self.submit_video(actor, &request).await;
                Ok(done(json_of(&submitted.map_err(studio_error)?)))
            }
            STUDIO_BUILD => {
                let build: BuildArguments = read(&arguments)?;
                let request = paapeos_core::studio::games::BuildRequest {
                    export: build.export,
                    commit: build.commit,
                };
                let submitted = self.build_game(actor, &build.project, &request).await;
                Ok(done(json_of(&submitted.map_err(studio_error)?)))
            }
            id if id.starts_with("pool_") => {
                let Some(pool) = self.pool() else {
                    return Err(off("[pool] enabled", "the machine pool").into());
                };
                let result = match id {
                    POOL_ENROL => {
                        let request = read(&arguments)?;
                        json_of(
                            &pool
                                .create_enrolment(actor, request)
                                .await
                                .map_err(pool_error)?,
                        )
                    }
                    POOL_SUBMIT => {
                        let mut request: paapeos_core::pool::TaskRequest = read(&arguments)?;
                        if request.idempotency_key.is_none() {
                            request.idempotency_key = key.map(str::to_string);
                        }
                        json_of(&pool.submit(actor, request).await.map_err(pool_error)?)
                    }
                    POOL_CANCEL => {
                        let task: TaskArgument = read(&arguments)?;
                        let task = paapeos_core::pool::TaskId(task.task);
                        json_of(&pool.cancel(actor, task).await.map_err(pool_error)?)
                    }
                    POOL_RETRY => {
                        let task: TaskArgument = read(&arguments)?;
                        let task = paapeos_core::pool::TaskId(task.task);
                        json_of(&pool.retry(actor, task).await.map_err(pool_error)?)
                    }
                    _ => {
                        let drain: DrainArguments = read(&arguments)?;
                        let machine = paapeos_core::pool::MachineId(drain.machine);
                        let request = paapeos_core::api::pool::DrainRequest { drain: drain.drain };
                        json_of(
                            &pool
                                .drain(actor, machine, request)
                                .await
                                .map_err(pool_error)?,
                        )
                    }
                };
                Ok(done(result))
            }
            id if id.starts_with("app_") => {
                let Some(apps) = self.apps_changed_by(asker) else {
                    return Err(off("[app_platform] enabled", "installing apps").into());
                };
                let result = match id {
                    APP_INSTALL => {
                        let request = read(&arguments)?;
                        json_of(&apps.install(actor, request).await.map_err(app_error)?)
                    }
                    APP_UPDATE => {
                        let update: UpdateArguments = read(&arguments)?;
                        let request = paapeos_core::api::apps::UpdateRequest {
                            manifest: update.manifest,
                            grants: update.grants,
                        };
                        let app = apps
                            .update(actor, &update.id, request)
                            .await
                            .map_err(app_error)?;
                        json_of(&told_app(app, true))
                    }
                    APP_REMOVE => {
                        let app: IdArgument = read(&arguments)?;
                        apps.remove(actor, &app.id).await.map_err(app_error)?;
                        json!({ "removed": app.id })
                    }
                    _ => {
                        let app: IdArgument = read(&arguments)?;
                        let enable = id == APP_ENABLE;
                        let app = apps
                            .set_enabled(actor, &app.id, enable)
                            .await
                            .map_err(app_error)?;
                        json_of(&told_app(app, true))
                    }
                };
                Ok(done(result))
            }
            id if id.starts_with("comms_") => {
                let Some(comms) = self.comms() else {
                    return Err(off("[comms] enabled", "the communications layer").into());
                };
                let result = match id {
                    COMMS_SEND => {
                        let message = read(&arguments)?;
                        json_of(&comms.send(actor, message).await.map_err(comms_error)?)
                    }
                    COMMS_TEST => {
                        let request: paapeos_core::api::comms::TestRequest = read(&arguments)?;
                        json_of(
                            &comms
                                .test(actor, &request.channel, request.recipient)
                                .await
                                .map_err(comms_error)?,
                        )
                    }
                    _ => {
                        let id: DeliveryArgument = read(&arguments)?;
                        let id = paapeos_core::comms::DeliveryId(id.id);
                        json_of(&comms.retry(actor, id).await.map_err(comms_error)?)
                    }
                };
                Ok(done(result))
            }
            NOTIFICATIONS_READ
            | NOTIFICATIONS_CHOOSE
            | NOTIFICATIONS_CHOOSE_APP
            | NOTIFICATIONS_CLEAR => {
                Box::pin(self.run_notifications(asker, actor, &spec.id, arguments)).await
            }
            id if is_settings(id) => self.run_settings_call(asker, actor, id, &arguments).await,
            PEOPLE_END_SESSION | PEOPLE_REVOKE | PEOPLE_UNLINK_ACCOUNT => {
                self.run_people(actor, &spec.id, &arguments).await
            }
            other => Err(ErrorBody::new(
                ErrorKind::UnknownAction,
                format!("this server offers no action \"{other}\""),
            )
            .into()),
        }
    }

    /// What a person does with their own notifications.
    async fn run_notifications(
        &self,
        asker: &Asker,
        actor: &Principal,
        id: &str,
        arguments: Map<String, Value>,
    ) -> Result<Ran, Refused> {
        match id {
            NOTIFICATIONS_READ => {
                let Some(notifier) = self.notifier() else {
                    return Err(off("[events]", "the notification centre").into());
                };
                let mark: paapeos_core::api::apps::MarkRead = read(&arguments)?;
                // A member too: it is their own list (ADR 63).
                if !asker.is_person() {
                    return Err(ErrorBody::new(
                        ErrorKind::Forbidden,
                        "only a person reads notifications",
                    )
                    .into());
                }
                let owner = paapeos_core::roster::state_key(&actor.name, asker.generation);
                let marked = notifier
                    .mark_read(&owner, mark.id)
                    .await
                    .map_err(|error| ErrorBody::new(ErrorKind::Unavailable, error.to_string()))?;
                Ok(done(json!({ "marked": marked })))
            }
            NOTIFICATIONS_CLEAR => {
                let Some(notifier) = self.notifier() else {
                    return Err(off("[events]", "the notification centre").into());
                };
                if !asker.is_person() {
                    return Err(ErrorBody::new(
                        ErrorKind::Forbidden,
                        "only a person clears notifications",
                    )
                    .into());
                }
                let group = arguments.get("group").and_then(Value::as_str);
                let owner = paapeos_core::roster::state_key(&actor.name, asker.generation);
                let cleared = notifier
                    .clear(&owner, group)
                    .await
                    .map_err(|error| ErrorBody::new(ErrorKind::Unavailable, error.to_string()))?;
                Ok(done(json!({ "cleared": cleared })))
            }
            NOTIFICATIONS_CHOOSE => {
                let chosen = arguments
                    .iter()
                    .map(|(topic, on)| (topic.clone(), on == "yes"))
                    .collect();
                let topics = self
                    .choose_notices(asker, &chosen)
                    .await
                    .map_err(not_chosen)?;
                Ok(done(json!({ "topics": topics })))
            }
            _ => {
                let on = |name: &str| arguments.get(name).map(|on| on == "yes");
                let app = arguments.get("app").and_then(Value::as_str);
                let app = app.unwrap_or_default();
                let topics = self
                    .choose_app_notices(asker, app, on("news"), on("mine"))
                    .await
                    .map_err(not_chosen)?;
                Ok(done(json!({ "topics": topics })))
            }
        }
    }

    async fn run_restart(
        &self,
        actor: &Principal,
        arguments: Map<String, Value>,
    ) -> Result<Ran, Refused> {
        let restart: RestartArguments = read(&arguments)?;
        let (kind, workload) = restart.parts()?;
        let workload = self.with_source(workload);
        // Why it would be refused, decided before the use case decides the
        // same and audits it: only to name the kind of the refusal.
        let refusal = self.restart_refusal(actor, kind, &workload);
        match self.restart(actor, kind, workload).await {
            Ok(event) => {
                let result = Some(json_of(&event));
                match &event.outcome {
                    AuditOutcome::Succeeded => Ok(Ran {
                        state: OperationState::Running,
                        detail: Some(
                            "the cluster accepted the restart: waiting for every replica to be ready"
                                .to_string(),
                        ),
                        result,
                    }),
                    AuditOutcome::Refused(reason) => Err(Refused {
                        body: refusal.unwrap_or_else(|| {
                            ErrorBody::new(ErrorKind::Forbidden, reason.clone())
                        }),
                        result,
                    }),
                    AuditOutcome::Failed(reason) => Ok(Ran {
                        state: OperationState::Failed,
                        detail: Some(reason.clone()),
                        result,
                    }),
                    _ => Ok(Ran {
                        state: OperationState::Uncertain,
                        detail: None,
                        result,
                    }),
                }
            }
            Err(error) => Err(self.not_carried_out(error).into()),
        }
    }

    /// Why an action was neither refused nor carried out, as an envelope.
    fn not_carried_out(&self, error: ActionError) -> ErrorBody {
        match error {
            ActionError::TooMany { retry_after } => ErrorBody::new(
                ErrorKind::TooMany,
                ActionError::TooMany { retry_after }.to_string(),
            )
            .retry_after(retry_after.as_secs()),
            ActionError::NotAudited(message) if self.audit_log.is_none() => {
                ErrorBody::new(ErrorKind::NotConfigured, message).needs("an audit log")
            }
            ActionError::NotAudited(message) => ErrorBody::new(ErrorKind::Unavailable, message),
        }
    }

    /// Acts on a network service (ADR 28). Enrolling a device is refused
    /// here, before its use case: the answer would hold the device's private
    /// key, which an operation must not keep nor an agent read.
    async fn run_network(
        &self,
        actor: &Principal,
        arguments: Map<String, Value>,
    ) -> Result<Ran, Refused> {
        use paapeos_core::network::{ActionRequest, NetworkAction};
        let request: ActionRequest = read(&arguments)?;
        if matches!(request.action, NetworkAction::EnrolDevice { .. }) {
            return Err(ErrorBody::new(
                ErrorKind::Invalid,
                "enrolling a device gives back its private key, which is neither kept in an operation nor given to an agent: enrol it from the Network page, POST /api/v1/network/actions or paapeos net enrol",
            )
            .needs("action")
            .into());
        }
        let confirmed = request.confirm;
        let decision = self.network_decision(actor, &request.action);
        let event = self
            .network_act(actor, request)
            .await
            .map_err(|error| self.not_carried_out(error))?
            .event;
        // The audit event, under `event` as the route answers it.
        let result = Some(json!({ "event": event }));
        let ran = |state, detail| {
            Ok(Ran {
                state,
                detail,
                result: result.clone(),
            })
        };
        match &event.outcome {
            AuditOutcome::Succeeded => ran(OperationState::Succeeded, None),
            AuditOutcome::Failed(reason) => ran(OperationState::Failed, Some(reason.clone())),
            AuditOutcome::Refused(reason) => {
                let body = if decision == Decision::ByRole {
                    ErrorBody::new(ErrorKind::Forbidden, reason.clone()).needs("role operator")
                } else if !confirmed {
                    ErrorBody::new(ErrorKind::Invalid, reason.clone()).needs("confirm")
                } else if decision == Decision::ByRule {
                    ErrorBody::new(ErrorKind::Forbidden, reason.clone()).needs("[access]")
                } else {
                    ErrorBody::new(ErrorKind::Invalid, reason.clone()).needs("action")
                };
                Err(Refused { body, result })
            }
            _ => ran(OperationState::Uncertain, None),
        }
    }

    /// Queues one run of the built-in speed test. It does not wait for the
    /// test: the background worker runs it, one at a time. Operator only;
    /// the request and its outcome are audited.
    async fn run_networking_speedtest(&self, actor: &Principal) -> Result<Ran, Refused> {
        if !actor.role.may_act() {
            return Err(ErrorBody::new(
                ErrorKind::Forbidden,
                "running a speed test needs the role operator",
            )
            .needs("role operator")
            .into());
        }
        if !self.networking.speedtest.enabled {
            return Err(off(
                "[networking.speedtest] enabled = true",
                "the built-in speed test",
            )
            .into());
        }
        if self.providers.speedtest_executor.is_none() {
            return Err(ErrorBody::new(
                ErrorKind::NotConfigured,
                "the built-in speed test has no executor configured",
            )
            .needs("[networking.speedtest]")
            .into());
        }
        if let Some(error) = self.builtin_speedtest().await.status.history_error {
            return Err(ErrorBody::new(ErrorKind::Unavailable, error).into());
        }
        if self.speedtest_handle.is_running() {
            return Err(
                ErrorBody::new(ErrorKind::Conflict, "a speed test is already running").into(),
            );
        }
        let Some(audit) = &self.audit_log else {
            return Err(ErrorBody::new(
                ErrorKind::NotConfigured,
                "no audit log is configured, so no speed test is requested",
            )
            .needs("an audit log")
            .into());
        };
        let event = |outcome: AuditOutcome| AuditEvent {
            at: time::rfc3339(time::now_unix()),
            actor: actor.name.clone(),
            action: "networking.speedtest".to_string(),
            target: "speedtest".to_string(),
            outcome,
            id: String::new(),
            via: None,
            reason: None,
            operation: None,
        };
        audit
            .record(event(AuditOutcome::Requested))
            .await
            .map_err(|error| {
                ErrorBody::new(
                    ErrorKind::Unavailable,
                    format!(
                        "the audit log could not be written, so nothing was requested: {error}"
                    ),
                )
            })?;
        if !self.speedtest_handle.request() {
            let message = "a speed test is already queued or running";
            let _ = audit
                .record(event(AuditOutcome::Refused(message.into())))
                .await;
            return Err(ErrorBody::new(ErrorKind::Conflict, message).into());
        }
        audit
            .record(event(AuditOutcome::Succeeded))
            .await
            .map_err(|error| {
                ErrorBody::new(
                    ErrorKind::Unavailable,
                    format!(
                        "the speed test was queued but its outcome could not be recorded: {error}"
                    ),
                )
            })?;
        Ok(Ran {
            state: OperationState::Succeeded,
            detail: Some("speed test queued".to_string()),
            result: Some(json!({ "queued": true })),
        })
    }

    /// Acts on a device of the smart home (ADR 26): the use case decides
    /// what is allowed and what must be confirmed, and audits every attempt.
    async fn run_home(
        &self,
        asker: &Asker,
        actor: &Principal,
        arguments: Map<String, Value>,
    ) -> Result<Ran, Refused> {
        let request: paapeos_core::home::HomeActionRequest = read(&arguments)?;
        let answer = self
            .home_act(asker, &request)
            .await
            .map_err(|error| self.not_carried_out(error))?;
        let by_rule = self.providers.home.as_ref().is_some_and(|home| {
            self.may_act_on(actor, &home.source, Some(Capability::Home)) == Decision::ByRule
        });
        let result = Some(json_of(&answer));
        let (state, detail) = match &answer.event.outcome {
            AuditOutcome::Succeeded => (OperationState::Succeeded, None),
            AuditOutcome::Failed(reason) => (OperationState::Failed, Some(reason.clone())),
            AuditOutcome::Refused(reason) => {
                let body = if by_rule {
                    ErrorBody::new(ErrorKind::Forbidden, reason.clone()).needs("[access]")
                } else if !actor.role.may_act() {
                    ErrorBody::new(ErrorKind::Forbidden, reason.clone()).needs("role operator")
                } else if answer.needs_confirmation {
                    ErrorBody::new(ErrorKind::Invalid, reason.clone()).needs("confirm")
                } else {
                    ErrorBody::new(ErrorKind::Invalid, reason.clone()).needs("device")
                };
                return Err(Refused { body, result });
            }
            _ => (OperationState::Uncertain, None),
        };
        Ok(Ran {
            state,
            detail,
            result,
        })
    }

    /// Marks the reports of one failure solved (ADR 60): the use case
    /// checks the role and audits.
    /// The repositories are read now; what each answered is on its screen.
    async fn run_packages_read(
        &self,
        actor: &Principal,
        arguments: &Map<String, Value>,
    ) -> Result<Ran, Refused> {
        use crate::packages::AskError;
        let one = arguments.get("repository").and_then(Value::as_str);
        let now = paapeos_core::model::time::now_unix();
        // On the heap: a reading asks every repository, and whoever calls an
        // action would carry the room for it on the stack.
        let read = Box::pin(self.ask_packages(actor, one, now)).await;
        let read = read.map_err(|error| {
            let body = |kind| ErrorBody::new(kind, error.to_string());
            match &error {
                AskError::Forbidden => body(ErrorKind::Forbidden).needs("role operator"),
                AskError::NotFound => body(ErrorKind::NotFound).needs("repository"),
                AskError::TooMany(after) => body(ErrorKind::TooMany).retry_after(after.as_secs()),
                AskError::Unavailable(_) => body(ErrorKind::Unavailable),
            }
        })?;
        Ok(done(serde_json::json!({ "read": read })))
    }

    async fn run_reports_solve(
        &self,
        actor: &Principal,
        arguments: &Map<String, Value>,
    ) -> Result<Ran, Refused> {
        use crate::reports::ReportError;
        let key = arguments
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or_default();
        self.solve_report(actor, key)
            .await
            .map_err(|error| match error {
                ReportError::Forbidden => {
                    ErrorBody::new(ErrorKind::Forbidden, error.to_string()).needs("role operator")
                }
                ReportError::Invalid(why) => ErrorBody::new(ErrorKind::Invalid, why),
                ReportError::NotFound => {
                    ErrorBody::new(ErrorKind::NotFound, error.to_string()).needs("key")
                }
                ReportError::TooMany { retry_after } => {
                    self.not_carried_out(ActionError::TooMany { retry_after })
                }
                ReportError::Unavailable(why) => ErrorBody::new(ErrorKind::Unavailable, why),
            })?;
        Ok(Ran {
            state: OperationState::Succeeded,
            detail: None,
            result: None,
        })
    }

    /// Plays a title on a named player (ADR 62): the use case decides who
    /// may and audits every attempt. While the server looks for the player,
    /// and for the title on it, the operation goes on. Its detail is a
    /// sentence for a person, in `lang`.
    async fn run_watch(
        &self,
        asker: &Asker,
        arguments: Map<String, Value>,
        lang: &str,
    ) -> Result<Ran, Refused> {
        use crate::media_watch::operation_state;
        let (source, request) = read::<WatchArguments>(&arguments)?.parts();
        let resume = request.resume;
        let answer = self
            .media_watch(asker, None, &source, request)
            .await
            .map_err(|error| self.watch_error(error))?;
        let status = answer.status(resume);
        Ok(Ran {
            state: operation_state(&status),
            detail: Some(status.sentence(Lang::parse(lang).unwrap_or(Lang::En))),
            result: Some(json_of(&answer)),
        })
    }

    fn watch_error(&self, error: crate::media_watch::WatchError) -> ErrorBody {
        use crate::media_watch::WatchError;
        match error {
            WatchError::Forbidden => ErrorBody::new(
                ErrorKind::Forbidden,
                "you may not play on another device from this source",
            )
            .needs("role operator"),
            WatchError::Invalid(reason) => ErrorBody::new(ErrorKind::Invalid, reason),
            WatchError::Missing => {
                ErrorBody::new(ErrorKind::NotFound, "no such media source").needs("source")
            }
            WatchError::Unsupported => ErrorBody::new(
                ErrorKind::NotConfigured,
                "this media source has no players to command",
            )
            .needs("source"),
            WatchError::Upstream(error) => ErrorBody::new(ErrorKind::Failed, error.to_string()),
            WatchError::Action(error) => self.not_carried_out(error),
        }
    }

    /// Wakes a gaming computer, or stops waiting for it (ADR 50): the use
    /// case decides who may, audits and follows the wait.
    async fn run_gaming(
        &self,
        asker: &Asker,
        id: &str,
        arguments: Map<String, Value>,
    ) -> Result<Ran, Refused> {
        let which: ComputerArgument = read(&arguments)?;
        let wakes = id == GAMING_WAKE;
        let answer = if wakes {
            self.gaming_wake(asker, &which.computer).await
        } else {
            self.gaming_wake_cancel(asker, &which.computer).await
        }
        .map_err(|error| self.not_carried_out(error))?;
        if wakes && answer.event.outcome == AuditOutcome::Succeeded {
            let sent = "the wake-up packet was sent: waiting for the streaming service to answer";
            return Ok(Ran {
                state: OperationState::Running,
                detail: Some(sent.to_string()),
                result: Some(json_of(&answer.event)),
            });
        }
        gaming_ended(answer, Some(crate::gaming::CANCELLED.to_string()))
    }

    /// Chooses the computer for a game and makes it ready (ADR 50): the use
    /// case decides who may, wakes and audits; the wait ends the operation.
    async fn run_gaming_play(
        &self,
        asker: &Asker,
        arguments: Map<String, Value>,
        lang: &str,
    ) -> Result<Ran, Refused> {
        let request: crate::play::PlayRequest = read(&arguments)?;
        let lang = Lang::parse(lang).unwrap_or(Lang::En);
        let (answer, chosen) = self
            .play_game(asker, &request, lang)
            .await
            .map_err(|error| self.not_carried_out(error))?;
        match chosen {
            Some((chosen, state)) => Ok(Ran {
                state,
                detail: Some(chosen.text.clone()),
                result: Some(json_of(&chosen)),
            }),
            None => gaming_ended(answer, None),
        }
    }

    /// Ends what a gaming computer streams (ADR 50).
    async fn run_gaming_release(
        &self,
        asker: &Asker,
        arguments: Map<String, Value>,
        lang: &str,
    ) -> Result<Ran, Refused> {
        let which: ReleaseArguments = read(&arguments)?;
        let lang = Lang::parse(lang).unwrap_or(Lang::En);
        let (answer, said) = self
            .release_computer(asker, &which.computer, which.confirm, lang)
            .await
            .map_err(|error| self.not_carried_out(error))?;
        let mut ran = gaming_ended(answer, Some(said.clone()))?;
        if ran.state == OperationState::Failed {
            ran.detail = Some(said);
        }
        Ok(ran)
    }

    /// Sends a game to a television (ADR 50): the use case decides who may,
    /// audits, and moves the operation on as the television answers.
    async fn run_games_send(
        &self,
        asker: &Asker,
        arguments: Map<String, Value>,
        lang: &str,
    ) -> Result<Ran, Refused> {
        let request: crate::games_send::SendRequest = read(&arguments)?;
        let lang = Lang::parse(lang).unwrap_or(Lang::En);
        let (answer, waiting) = self
            .games_send(asker, &request, lang)
            .await
            .map_err(|error| self.not_carried_out(error))?;
        if matches!(answer.event.outcome, AuditOutcome::Refused(_)) {
            return gaming_ended(answer, None);
        }
        Ok(Ran {
            state: OperationState::Running,
            detail: Some(waiting),
            // What the page of the game knows its own last sending by.
            result: Some(json_of(&request)),
        })
    }

    /// Changes a video converter (ADR 61): the use case decides who may,
    /// audits, and puts back what fails half-way.
    async fn run_consoles(
        &self,
        asker: &Asker,
        id: &str,
        arguments: Map<String, Value>,
    ) -> Result<Ran, Refused> {
        use crate::consoles::ConsolesChange;
        let answer = match id {
            CONSOLES_SELECT => {
                let asked: SelectArguments = read(&arguments)?;
                let change = ConsolesChange::Select(&asked.console);
                self.consoles_change(asker, &asked.converter, change).await
            }
            CONSOLES_SET => {
                let asked: SetArguments = read(&arguments)?;
                let change = ConsolesChange::Set(&asked.setting, &asked.value);
                self.consoles_change(asker, &asked.converter, change).await
            }
            _ => {
                let asked: ConverterArgument = read(&arguments)?;
                self.consoles_change(asker, &asked.converter, ConsolesChange::Restore)
                    .await
            }
        }
        .map_err(|error| self.not_carried_out(error))?;
        let result = Some(json_of(&answer));
        let (state, detail) = match &answer.event.outcome {
            AuditOutcome::Succeeded => (
                OperationState::Succeeded,
                answer.console.as_ref().map(|console| {
                    format!(
                        "{} is ready: choose {} on the television",
                        console.name, console.input
                    )
                }),
            ),
            AuditOutcome::Failed(reason) => (OperationState::Failed, Some(reason.clone())),
            AuditOutcome::Refused(reason) => {
                let (kind, needs) = answer.refusal.unwrap_or((ErrorKind::Forbidden, ""));
                let body = ErrorBody::new(kind, reason.clone());
                let body = if needs.is_empty() {
                    body
                } else {
                    body.needs(needs)
                };
                return Err(Refused { body, result });
            }
            _ => (OperationState::Uncertain, None),
        };
        Ok(Ran {
            state,
            detail,
            result,
        })
    }

    /// Acts on the caller's own inbox (ADR 26).
    async fn run_messages(
        &self,
        asker: &Asker,
        id: &str,
        arguments: Map<String, Value>,
    ) -> Result<Ran, Refused> {
        let which: ConversationArguments = read(&arguments)?;
        let result = if id == MESSAGES_READ {
            let request = paapeos_core::messages::ReadRequest {
                conversation: which.conversation,
                message: which.message,
            };
            self.mark_read(asker, &which.inbox, &request)
                .await
                .map_err(messages_error)?;
            json!({ "read": true })
        } else {
            let request = paapeos_core::messages::ReplyRequest {
                conversation: which.conversation,
                text: which.text,
            };
            json_of(
                &self
                    .reply(asker, &which.inbox, &request)
                    .await
                    .map_err(messages_error)?,
            )
        };
        Ok(done(result))
    }

    /// Acts on the caller's own study decks (ADR 26).
    async fn run_study(
        &self,
        asker: &Asker,
        id: &str,
        arguments: Map<String, Value>,
    ) -> Result<Ran, Refused> {
        use paapeos_core::study::{CardId, DeckId};
        let who = asker;
        let result = match id {
            STUDY_NEW_DECK => {
                let deck: NameArgument = read(&arguments)?;
                let made = self.create_deck(who, &deck.name).await;
                json_of(&made.map_err(study_error)?)
            }
            STUDY_ADD => {
                let card: NewCardArguments = read(&arguments)?;
                let added = self
                    .add_card(who, DeckId(card.deck), &card.front, &card.back)
                    .await;
                json_of(&added.map_err(study_error)?)
            }
            STUDY_UPDATE_CARD => {
                let card: UpdateCardArguments = read(&arguments)?;
                let updated = self
                    .update_card(who, CardId(card.card), &card.front, &card.back)
                    .await;
                json_of(&updated.map_err(study_error)?)
            }
            STUDY_REVIEW => {
                let answer: ReviewArguments = read(&arguments)?;
                let reviewed = self
                    .review_card(who, CardId(answer.card), answer.grade)
                    .await;
                json_of(&reviewed.map_err(study_error)?)
            }
            STUDY_DELETE_DECK => {
                let which: DeckArgument = read(&arguments)?;
                self.delete_deck(who, DeckId(which.deck))
                    .await
                    .map_err(study_error)?;
                json!({ "removed": which.deck })
            }
            _ => {
                let which: CardArgument = read(&arguments)?;
                self.delete_card(who, CardId(which.card))
                    .await
                    .map_err(study_error)?;
                json!({ "removed": which.card })
            }
        };
        Ok(done(result))
    }

    /// What `spec` would do with `arguments`, changing nothing; what it says
    /// of a reach is in `lang`.
    async fn dry_run(
        &self,
        asker: &Asker,
        actor: &Principal,
        spec: &ActionSpec,
        arguments: Map<String, Value>,
        lang: &str,
    ) -> Result<DryRun, ErrorBody> {
        match spec.id.as_str() {
            id if is_settings(id) => self.settings_dry_run(asker, actor, id, &arguments).await,
            EXPOSURE_APPLY => self.exposure_dry_run(actor, &arguments, lang).await,
            MEDIA_WATCH => {
                let (source, request) = read::<WatchArguments>(&arguments)?.parts();
                let there = self
                    .would_watch(asker, &source, &request)
                    .await
                    .map_err(|error| self.watch_error(error))?;
                let there = if there {
                    "is there now"
                } else {
                    "is not there now, and would be waited for a short while"
                };
                let player = quoted(request.player.as_deref().unwrap_or_default(), 200);
                Ok(DryRun {
                    action: spec.id.clone(),
                    dry_run: true,
                    would_run: true,
                    reason: format!(
                        "it would tell the player \"{player}\" to play the title, interrupting what it shows: the player {there}"
                    ),
                    plan: None,
                })
            }
            RESTART => {
                let restart: RestartArguments = read(&arguments)?;
                let (kind, workload) = restart.parts()?;
                let workload = self.with_source(workload);
                if let Some(refusal) = self.restart_refusal(actor, kind, &workload) {
                    return Err(refusal);
                }
                let replicas = self.replicas(kind, &workload).await;
                let reason = match &replicas {
                    Some((ready, desired)) => format!(
                        "it would replace every replica of {kind} {workload}, one at a time ({ready} of {desired} ready now)"
                    ),
                    None => format!("it would replace every replica of {kind} {workload}, one at a time"),
                };
                Ok(DryRun {
                    action: spec.id.clone(),
                    dry_run: true,
                    would_run: true,
                    reason,
                    plan: replicas
                        .map(|(ready, desired)| json!({ "ready": ready, "desired": desired })),
                })
            }
            POOL_SUBMIT => {
                let Some(pool) = self.pool() else {
                    return Err(off("[pool] enabled", "the machine pool"));
                };
                let request: paapeos_core::pool::TaskRequest = read(&arguments)?;
                let plan = pool
                    .dry_run_submit(actor, request)
                    .await
                    .map_err(pool_error)?;
                Ok(DryRun {
                    action: spec.id.clone(),
                    dry_run: true,
                    would_run: true,
                    reason: plan.reason.clone(),
                    plan: Some(json_of(&plan)),
                })
            }
            _ => Err(ErrorBody::new(
                ErrorKind::DryRunUnsupported,
                format!("{} cannot be tried without running it", spec.id),
            )),
        }
    }

    /// The ready and desired replicas of a workload, as the cluster says.
    async fn replicas(&self, kind: WorkloadKind, workload: &WorkloadRef) -> Option<(u64, u64)> {
        let cluster = self
            .providers
            .cluster
            .iter()
            .find(|cluster| cluster.source == workload.source)?;
        let list = tokio::time::timeout(self.limit, cluster.workloads())
            .await
            .ok()?
            .ok()?;
        find(&list, kind, workload).map(|w| (w.ready, w.desired))
    }

    /// Follows the restart of `operation` in the background until every
    /// replica is ready, the deadline passes, or nothing can tell.
    fn follow_restart(&self, operation: &Operation) {
        let Some(event) = operation
            .result
            .clone()
            .and_then(|value| serde_json::from_value::<AuditEvent>(value).ok())
        else {
            return;
        };
        let Some((kind, workload)) = parse_target(&event.target) else {
            return;
        };
        let cluster = self
            .providers
            .cluster
            .iter()
            .find(|cluster| cluster.source == workload.source)
            .map(|cluster| cluster.provider.clone());
        let follower = Follower {
            operation: operation.id.clone(),
            actor: operation.actor.clone(),
            target: event.target,
            kind,
            workload,
            cluster,
            operations: self.operations.clone(),
            audit: self.audit_log.clone(),
            follow: self.follow,
            limit: self.limit,
        };
        let id = operation.id.0.clone();
        // The end of the restart is audited as the request that asked for
        // it: the same front end and the same reason (ADR 22).
        let context = crate::audit::current();
        tokio::spawn(async move {
            let follow = within(&id, follower.run());
            match context {
                Some(context) => crate::audit::within(context, follow).await,
                None => follow.await,
            }
        });
    }
}

fn find<'a>(
    list: &'a [paapeos_core::model::Workload],
    kind: WorkloadKind,
    workload: &WorkloadRef,
) -> Option<&'a paapeos_core::model::Workload> {
    // An adapter leaves the source empty; the cluster asked is the source's.
    list.iter()
        .find(|w| w.scope == workload.scope && w.name == workload.name && w.kind == kind)
}

/// `service cluster/ai/assistant` back into its parts.
fn parse_target(target: &str) -> Option<(WorkloadKind, WorkloadRef)> {
    let (kind, rest) = target.split_once(' ')?;
    Some((kind.parse().ok()?, rest.parse().ok()?))
}

/// What follows one restart.
struct Follower {
    operation: OperationId,
    actor: String,
    target: String,
    kind: WorkloadKind,
    workload: WorkloadRef,
    cluster: Option<Arc<dyn ClusterProvider>>,
    operations: Arc<Operations>,
    audit: Option<Arc<dyn AuditLog>>,
    follow: Follow,
    limit: Duration,
}

impl Follower {
    async fn run(self) {
        let Some(cluster) = self.cluster.clone() else {
            self.end(
                OperationState::Uncertain,
                "nothing reads the cluster on this server, so whether every replica is ready again cannot be seen".to_string(),
            )
            .await;
            return;
        };
        let started = Instant::now();
        let mut seen = None;
        loop {
            tokio::time::sleep(self.follow.interval).await;
            if let Ok(Ok(list)) = tokio::time::timeout(self.limit, cluster.workloads()).await {
                if let Some(workload) = find(&list, self.kind, &self.workload) {
                    seen = Some((workload.ready, workload.desired));
                    // Ready, and when the source says, updated and seen:
                    // old replicas still ready are not the end (ADR 24).
                    if workload.rolled_out() {
                        let detail = format!(
                            "every replica is ready again ({} of {})",
                            workload.ready, workload.desired
                        );
                        self.end(OperationState::Succeeded, detail).await;
                        return;
                    }
                    self.operations.set(
                        &self.operation,
                        OperationState::Running,
                        Some(format!(
                            "{} of {} replicas ready",
                            workload.ready, workload.desired
                        )),
                        None,
                        time::now_unix(),
                    );
                }
            }
            if started.elapsed() >= self.follow.deadline {
                let seconds = self.follow.deadline.as_secs();
                match seen {
                    Some((ready, desired)) => {
                        self.end(
                            OperationState::Failed,
                            format!("not every replica was ready after {seconds} s: {ready} of {desired}"),
                        )
                        .await;
                    }
                    None => {
                        self.end(
                            OperationState::Uncertain,
                            format!("the workload could not be read in {seconds} s, so whether it is ready again is not known"),
                        )
                        .await;
                    }
                }
                return;
            }
        }
    }

    /// Ends the operation, and audits a seen end with the operation's id.
    async fn end(&self, state: OperationState, detail: String) {
        let mut detail = detail;
        let outcome = match state {
            OperationState::Succeeded => Some(AuditOutcome::Succeeded),
            OperationState::Failed => Some(AuditOutcome::Failed(detail.clone())),
            _ => None,
        };
        if let (Some(outcome), Some(audit)) = (outcome, &self.audit) {
            let event = AuditEvent {
                at: time::rfc3339(time::now_unix()),
                actor: self.actor.clone(),
                action: crate::RESTART_READY_ACTION.to_string(),
                target: self.target.clone(),
                outcome,
                operation: None,
                id: String::new(),
                via: None,
                reason: None,
            };
            if let Err(error) = audit.record(event).await {
                detail = format!("{detail} (this end could not be audited: {error})");
            }
        }
        self.operations
            .set(&self.operation, state, Some(detail), None, time::now_unix());
    }
}
