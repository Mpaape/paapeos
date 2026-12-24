//! Actions: what changes something. Each one is a use case that checks the
//! caller's role and audits every attempt; these controllers only check how
//! the caller proved who they are, and turn the audit event into a response.

use crate::auth::{Caller, Via};
use crate::views::{Asked, Said, ASKED};
use crate::{page, render, safe_local_path, same_origin, Shared};
use axum::body::Bytes;
use axum::extract::multipart::{Field as Part, Multipart};
use axum::extract::{DefaultBodyLimit, FromRequest as _, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Form, Json};
use paapeos_app::actions::catalog::{
    EXPOSURE_APPLY, MEDIA_WATCH, PEOPLE_SET, RESTART, STUDY_NEW_DECK,
};
use paapeos_app::actions::{confirmed, CallError, Called, PROOF};
use paapeos_app::apps::{clean_to, exact_text, sent_values, AppError, FileFor, Filled};
use paapeos_app::pool::PoolError;
use paapeos_app::screens::pool::{self as screens, FormState, PoolOverview};
use paapeos_app::screens::security::plan_blocks;
use paapeos_app::screens::Texts;
use paapeos_app::ActionError;
use paapeos_core::api::actions::ErrorKind;
use paapeos_core::api::apps::ActionDone;
use paapeos_core::api::commands::{CommandAnswer, CommandRequest};
use paapeos_core::api::pool::DrainRequest;
use paapeos_core::apps::{FIELD_PREFIX, FILE_MEGABYTES_MAX};
use paapeos_core::exposure::enforce::ApplyAnswer;
use paapeos_core::model::{
    time, AuditEvent, AuditOutcome, Module, Principal, WorkloadKind, WorkloadRef,
};
use paapeos_core::people::Asker;
use paapeos_core::ports::{Pieces, ProviderError, ProviderResult};
use paapeos_core::presentation::forms::{self, Values};
use paapeos_core::presentation::ui::{Block, Cell, Column, Command, Screen, Target, Tone};
use serde::Deserialize;
use serde_json::json;
use std::collections::btree_map::Entry;

/// The header a browser session sends its CSRF token in, for the JSON API.
pub(crate) const CSRF_HEADER: &str = "x-csrf-token";

/// What to restart, as the JSON API and the MCP tool take it:
/// `{source, scope, kind, name}`. A client of one source at a time may
/// leave out `source` and write `namespace` for `scope`; the kind is
/// neutral (`service`) or the older name (`Deployment`).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RestartRequest {
    #[serde(default)]
    pub(crate) source: String,
    #[serde(alias = "namespace")]
    pub(crate) scope: String,
    pub(crate) kind: String,
    pub(crate) name: String,
}

impl RestartRequest {
    pub(crate) fn parts(self) -> Result<(WorkloadKind, WorkloadRef), String> {
        let kind = self
            .kind
            .parse::<WorkloadKind>()
            .map_err(|e| e.to_string())?;
        Ok((kind, WorkloadRef::new(self.source, self.scope, self.name)))
    }
}

#[derive(Deserialize)]
pub(crate) struct RestartForm {
    #[serde(default)]
    source: String,
    #[serde(alias = "namespace")]
    scope: String,
    kind: String,
    name: String,
    #[serde(default)]
    csrf: String,
}

/// The HTTP status that says how an action ended.
pub(crate) fn status_of(outcome: &AuditOutcome) -> StatusCode {
    match outcome {
        AuditOutcome::Succeeded => StatusCode::OK,
        AuditOutcome::Refused(_) => StatusCode::FORBIDDEN,
        AuditOutcome::Failed(_) => StatusCode::BAD_GATEWAY,
        _ => StatusCode::ACCEPTED,
    }
}

/// How a restart sent through the catalog ended, for the routes that
/// answer with its audit event as they always have.
pub(crate) enum Restarted {
    /// The use case's last event: requested from the cluster, refused or
    /// failed.
    Event(AuditEvent),
    /// Over the caller's limit.
    TooMany(std::time::Duration),
    /// Not carried out, or not recorded.
    NotDone(String),
}

/// Restarts a workload through the action catalog: the same path as
/// `POST /api/v1/actions/restart_workload` and MCP, which audits each
/// event with the operation's id and follows the restart.
pub(crate) async fn restart_through_catalog(
    state: &Shared,
    asker: &Asker,
    kind: WorkloadKind,
    workload: WorkloadRef,
) -> Restarted {
    let mut arguments = serde_json::Map::new();
    arguments.insert("source".into(), json!(workload.source));
    arguments.insert("scope".into(), json!(workload.scope));
    arguments.insert("kind".into(), json!(kind.to_string()));
    arguments.insert("name".into(), json!(workload.name));
    let request = paapeos_core::api::actions::CallRequest {
        arguments,
        dry_run: false,
    };
    let event_of = |operation: Option<&paapeos_core::api::actions::Operation>| {
        operation
            .and_then(|operation| operation.result.clone())
            .and_then(|result| serde_json::from_value::<AuditEvent>(result).ok())
    };
    match state
        .service
        .call(asker, RESTART, request, None, "en")
        .await
    {
        Ok(Called::Ran(answer)) => match event_of(Some(&answer.operation)) {
            Some(event) => Restarted::Event(event),
            None => Restarted::NotDone("the restart answered no event".into()),
        },
        Ok(Called::DryRun(_)) => Restarted::NotDone("a dry run".into()),
        Err(CallError { body, operation }) => {
            if body.kind == ErrorKind::TooMany {
                return Restarted::TooMany(std::time::Duration::from_secs(
                    body.retry_after.unwrap_or(60),
                ));
            }
            match event_of(operation.as_ref()) {
                Some(event) => Restarted::Event(event),
                None => Restarted::NotDone(body.message),
            }
        }
    }
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

/// `POST /api/v1/actions/restart`: for clients with a token, or a browser
/// session that sends its CSRF token in `X-CSRF-Token`.
pub(crate) async fn api_restart(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if caller.principal.is_none() {
        return error(StatusCode::UNAUTHORIZED, "sign in with an API token");
    }
    if caller.via == Via::Session {
        let sent = headers
            .get(CSRF_HEADER)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !same_origin(&headers) || !caller.csrf_matches(sent) {
            return error(
                StatusCode::FORBIDDEN,
                "a browser session must send its CSRF token in X-CSRF-Token",
            );
        }
    }
    let request: RestartRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(problem) => {
            return error(
                StatusCode::BAD_REQUEST,
                &format!("expected {{\"source\", \"scope\", \"kind\", \"name\"}}: {problem}"),
            )
        }
    };
    let (kind, workload) = match request.parts() {
        Ok(parts) => parts,
        Err(problem) => return error(StatusCode::BAD_REQUEST, &problem),
    };
    match restart_through_catalog(&state, &caller.asker(), kind, workload).await {
        Restarted::Event(event) => (status_of(&event.outcome), Json(event)).into_response(),
        Restarted::TooMany(retry_after) => {
            let mut response = error(
                StatusCode::TOO_MANY_REQUESTS,
                &ActionError::TooMany { retry_after }.to_string(),
            );
            response.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                axum::http::HeaderValue::from(retry_after.as_secs().max(1)),
            );
            response
        }
        Restarted::NotDone(problem) => error(StatusCode::SERVICE_UNAVAILABLE, &problem),
    }
}

/// `POST /actions/restart`: the restart button of the Infra page.
pub(crate) async fn form_restart(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(form): Form<RestartForm>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Infra));
    let asker = caller.asker();
    let tx = state.texts_as(cx.lang, &asker);
    let notice = |status: StatusCode, tone: Tone, text: String, detail: Option<String>| {
        let screen = Screen {
            module: Module::Infra,
            title: tx.t("action.title"),
            blocks: vec![Block::Notice {
                title: String::new(),
                tone,
                text,
                detail,
                code: None,
            }],
        };
        (status, page(render::screen(&cx, &screen))).into_response()
    };
    let session_ok =
        caller.via == Via::Session && same_origin(&headers) && caller.csrf_matches(&form.csrf);
    if caller.principal.is_none() || !session_ok {
        return notice(
            StatusCode::FORBIDDEN,
            Tone::Failed,
            tx.t("action.expired"),
            None,
        );
    }
    let request = RestartRequest {
        source: form.source,
        scope: form.scope,
        kind: form.kind,
        name: form.name,
    };
    let (kind, workload) = match request.parts() {
        Ok(parts) => parts,
        Err(problem) => {
            return notice(
                StatusCode::BAD_REQUEST,
                Tone::Failed,
                tx.t("action.refused"),
                Some(problem),
            )
        }
    };
    restart(&state, &cx, &tx, kind, workload).await
}

/// Restarts a workload for a browser session, and says how it ended.
async fn restart(
    state: &Shared,
    cx: &crate::views::Ctx<'_>,
    tx: &Texts<'_>,
    kind: WorkloadKind,
    workload: WorkloadRef,
) -> Response {
    let answer = |status: StatusCode, tone: Tone, key: &str, detail: Option<String>| {
        let screen = notice(tx, Module::Infra, tone, key, detail);
        (status, page(render::still_screen(cx, &screen))).into_response()
    };
    let (status, tone, key, detail) = restart_notice(state, tx.asker, kind, workload).await;
    answer(status, tone, key, detail)
}

/// How a restart through the catalog ended, as a notice.
async fn restart_notice(
    state: &Shared,
    asker: &Asker,
    kind: WorkloadKind,
    workload: WorkloadRef,
) -> (StatusCode, Tone, &'static str, Option<String>) {
    match restart_through_catalog(state, asker, kind, workload).await {
        Restarted::Event(event) => {
            let (tone, key, reason) = describe(&event);
            let detail = match reason {
                Some(reason) => format!("{} · {reason}", event.target),
                None => event.target.clone(),
            };
            (status_of(&event.outcome), tone, key, Some(detail))
        }
        Restarted::TooMany(_) => (
            StatusCode::TOO_MANY_REQUESTS,
            Tone::Failed,
            "action.too_many",
            None,
        ),
        Restarted::NotDone(problem) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Tone::Failed,
            "action.not_audited",
            Some(problem),
        ),
    }
}

/// What running a screen's command gave, before it is a page or JSON.
pub(crate) enum Ran {
    /// Done: show this place, with what the action said of it, if anything.
    Done {
        target: Target,
        message: Option<String>,
        /// How it went, when it was a call of the catalog.
        said: Option<Said>,
    },
    /// A call that ran and names no place: the API shows the notice, a
    /// form goes back to the page it was sent from, unless it failed.
    Stayed {
        status: StatusCode,
        screen: Screen,
        said: Said,
    },
    /// Show this screen, with this status.
    Screen(StatusCode, Screen),
}

impl Ran {
    fn at(target: Target) -> Self {
        Ran::Done {
            target,
            message: None,
            said: None,
        }
    }
}

/// Runs a screen's [`Command`] for `principal`, with a form's `values`:
/// the one place the web's form route and `POST /api/v1/commands` share.
/// The use cases check the role and audit; this reads the form, calls the
/// use case and says what to show.
pub(crate) async fn run_command(
    state: &Shared,
    tx: &Texts<'_>,
    principal: &Principal,
    command: Command,
    values: Values,
    server: Option<String>,
) -> Ran {
    if let Some((kind, workload)) = command.restart_target() {
        let (status, tone, key, detail) = restart_notice(state, tx.asker, kind, workload).await;
        return Ran::Screen(status, notice(tx, Module::Infra, tone, key, detail));
    }
    match command {
        Command::Network { act } => return network(state, tx, principal, act).await,
        Command::NetworkForm { source, form } => {
            return match form.action(&source, &values) {
                Ok(act) => network(state, tx, principal, act).await,
                Err(missing) => Ran::Screen(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    notice(
                        tx,
                        Module::Network,
                        Tone::Failed,
                        "action.refused",
                        Some(missing.join(", ")),
                    ),
                ),
            };
        }
        _ => {}
    }
    if matches!(command, Command::Call { .. }) {
        return call_from_screen(state, tx, command, values).await;
    }
    // A place to open is not run: a front end opens it itself.
    if matches!(command, Command::Unknown | Command::Open { .. }) {
        return Ran::Screen(
            StatusCode::BAD_REQUEST,
            notice(tx, Module::Pool, Tone::Failed, "action.refused", None),
        );
    }
    let Some(pool) = state.pool() else {
        return Ran::Screen(
            StatusCode::NOT_FOUND,
            screens::overview(tx, &PoolOverview::off(time::now_unix())),
        );
    };
    let task_page = |task| Ran::at(Target::Task { task });
    match command {
        Command::CreateEnrolment => {
            let default_ttl = pool.settings().enrolment_ttl_seconds;
            let again = |state: FormState| screens::enrolment_form(tx, default_ttl, &state);
            let request = match forms::enrolment::read(&values) {
                Ok(request) => request,
                Err(errors) => {
                    let state = FormState {
                        values,
                        errors,
                        refusal: None,
                    };
                    return Ran::Screen(StatusCode::UNPROCESSABLE_ENTITY, again(state));
                }
            };
            match pool.create_enrolment(principal, request).await {
                Ok(created) => {
                    let scripts = match pool.installers() {
                        Some(installers) => Some(installers.scripts().await),
                        None => None,
                    };
                    let install = scripts.as_ref().map(|answer| match answer {
                        Ok(scripts) => Ok(&**scripts),
                        Err(error) => Err(error.to_string()),
                    });
                    Ran::Screen(
                        StatusCode::OK,
                        screens::enrolment(tx, &created, server.as_deref(), install),
                    )
                }
                Err(error) => {
                    let state = FormState {
                        values,
                        errors: Vec::new(),
                        refusal: Some(refusal_text(&error)),
                    };
                    Ran::Screen(status_of_error(&error), again(state))
                }
            }
        }
        Command::SubmitTask => {
            let profiles: Vec<String> = pool.settings().profiles.keys().cloned().collect();
            let again = |state: FormState| screens::task_form(tx, &profiles, &state);
            let request = match forms::task::read(&values) {
                Ok(request) => request,
                Err(errors) => {
                    let state = FormState {
                        values,
                        errors,
                        refusal: None,
                    };
                    return Ran::Screen(StatusCode::UNPROCESSABLE_ENTITY, again(state));
                }
            };
            match pool.submit(principal, request).await {
                Ok(submitted) => task_page(submitted.task.id),
                Err(error) => {
                    let state = FormState {
                        values,
                        errors: Vec::new(),
                        refusal: Some(refusal_text(&error)),
                    };
                    Ran::Screen(status_of_error(&error), again(state))
                }
            }
        }
        Command::CancelTask { task } => match pool.cancel(principal, task).await {
            Ok(_) => task_page(task),
            Err(error) => Ran::Screen(status_of_error(&error), pool_refused(tx, &error)),
        },
        Command::RetryTask { task } => match pool.retry(principal, task).await {
            Ok(_) => task_page(task),
            Err(error) => Ran::Screen(status_of_error(&error), pool_refused(tx, &error)),
        },
        Command::DrainMachine { machine, drain } => {
            match pool.drain(principal, machine, DrainRequest { drain }).await {
                Ok(_) => Ran::at(Target::Module {
                    module: Module::Pool,
                }),
                Err(error) => Ran::Screen(status_of_error(&error), pool_refused(tx, &error)),
            }
        }
        _ => Ran::Screen(
            StatusCode::BAD_REQUEST,
            notice(tx, Module::Pool, Tone::Failed, "action.refused", None),
        ),
    }
}

/// Carries out a network action from a screen: the button's confirmation,
/// or the form's sending, is the person's confirmation.
async fn network(
    state: &Shared,
    tx: &Texts<'_>,
    principal: &Principal,
    act: paapeos_core::network::NetworkAction,
) -> Ran {
    use paapeos_core::network::{ActionAnswer as ActionAnswerParts, ActionRequest, NetworkAction};
    let back = match &act {
        NetworkAction::PauseFiltering { .. } | NetworkAction::ResumeFiltering { .. } => {
            Target::Module {
                module: Module::Network,
            }
        }
        NetworkAction::EnrolDevice { source, .. } | NetworkAction::RevokePeer { source, .. } => {
            Target::NetworkAccess {
                source: source.clone(),
            }
        }
        other => Target::NetworkFilter {
            source: other.source().to_string(),
        },
    };
    let request = ActionRequest {
        action: act,
        confirm: true,
    };
    match state.service.network_act(principal, request).await {
        // A new device's configuration: drawn once, from this answer only.
        Ok(ActionAnswerParts {
            enrolment: Some(enrolment),
            ..
        }) => Ran::Screen(
            StatusCode::OK,
            paapeos_app::screens::network::access::enrolled(tx, &enrolment),
        ),
        Ok(answer) if answer.event.outcome == AuditOutcome::Succeeded => Ran::at(back),
        Ok(answer) => {
            let (tone, key, reason) = describe(&answer.event);
            Ran::Screen(
                status_of(&answer.event.outcome),
                notice(tx, Module::Network, tone, key, reason.map(str::to_string)),
            )
        }
        Err(ActionError::TooMany { .. }) => Ran::Screen(
            StatusCode::TOO_MANY_REQUESTS,
            notice(tx, Module::Network, Tone::Failed, "action.too_many", None),
        ),
        Err(problem) => Ran::Screen(
            StatusCode::SERVICE_UNAVAILABLE,
            notice(
                tx,
                Module::Network,
                Tone::Failed,
                "action.not_audited",
                Some(problem.to_string()),
            ),
        ),
    }
}

/// Runs [`Command::Call`]: the screen's fixed arguments, with a form's
/// fields read by the type the catalog gives each parameter, through the
/// one execution path of the catalog. A form of an app comes back with what
/// is wrong beside each field, as the core's own do, and with what the app
/// says it could not do.
async fn call_from_screen(state: &Shared, tx: &Texts<'_>, command: Command, values: Values) -> Ran {
    use paapeos_core::api::actions::{CallRequest, OperationState};
    use paapeos_core::apps::{is_app_action, ParamKind};
    let module = Module::Overview;
    let Command::Call {
        action,
        arguments,
        then,
        ..
    } = &command
    else {
        return Ran::Screen(
            StatusCode::BAD_REQUEST,
            notice(tx, module, Tone::Failed, "action.refused", None),
        );
    };
    let action = action.as_str();
    let then = then.as_deref().cloned();
    let spec = state.service.action(action).await;
    let mut arguments = arguments.clone();
    let mut values = values;
    // A form may ask to try the action first, changing nothing. A reach that
    // is not confirmed is only shown whoever asks, so it is a try too.
    let dry_run = values.remove("dry_run").is_some_and(|text| text == "true")
        || (action == EXPOSURE_APPLY && !confirmed(&arguments));
    // The names of an app's fields are the core's; what they are of an
    // action of the app is read back here and nowhere else.
    let own = is_app_action(action);
    if own {
        values = match sent_values(values) {
            Ok(values) => values,
            Err(name) => {
                let detail = format!("no form of an app has a field \"{}\"", clean_to(&name, 64));
                return Ran::Screen(
                    StatusCode::BAD_REQUEST,
                    notice(
                        tx,
                        module,
                        Tone::Failed,
                        "action.call_refused",
                        Some(detail),
                    ),
                );
            }
        };
    }
    let written = if own { values.clone() } else { Values::new() };
    let apps = state
        .service
        .installed_apps()
        .filter(|_| !written.is_empty());
    let before = apps.and_then(|apps| apps.form_kept(&command, tx));
    // A form may give each key of an object parameter as a field of its
    // own (`options.filter`): a JSON value, or else text.
    let dotted: Vec<String> = values
        .keys()
        .filter(|name| !own && name.contains('.'))
        .cloned()
        .collect();
    for name in dotted {
        let text = values.remove(&name).unwrap_or_default();
        let Some((object, key)) = name.split_once('.') else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        let value = serde_json::from_str(&text).unwrap_or_else(|_| json!(text));
        if let Some(fields) = arguments
            .entry(object.to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
        {
            fields.insert(key.to_string(), value);
        }
    }
    for (name, text) in values {
        if arguments.contains_key(&name) {
            continue;
        }
        let kind = spec
            .as_ref()
            .and_then(|spec| spec.params.iter().find(|p| p.name == name))
            .map(|param| param.kind);
        let value = match kind {
            // The accounts of a person are all in the field: left empty, it
            // takes the last one out.
            _ if text.is_empty() && !(action == PEOPLE_SET && name == "accounts") => continue,
            Some(ParamKind::Integer) => text
                .trim()
                .parse::<i64>()
                .map_or(json!(text), |number| json!(number)),
            Some(ParamKind::Decimal | ParamKind::Amount) => json!(exact_text(&text)),
            Some(ParamKind::Date) => json!(text.trim()),
            Some(ParamKind::Boolean) => json!(matches!(text.as_str(), "true" | "on" | "1")),
            // The values chosen of several (`FieldKind::Many`).
            Some(ParamKind::Object) if takes_list(spec.as_ref(), &name) => {
                serde_json::from_str(&format!("[{text}]"))
                    .unwrap_or_else(|_| json!(text.split(',').collect::<Vec<_>>()))
            }
            Some(ParamKind::Object) => serde_json::from_str(&text).unwrap_or(json!(text)),
            _ => json!(text),
        };
        arguments.insert(name, value);
    }
    let request = CallRequest {
        arguments: arguments.clone(),
        dry_run,
    };
    match state
        .service
        .call(tx.asker, action, request, None, tx.lang.code())
        .await
    {
        Ok(Called::Ran(answer)) => {
            let operation = answer.operation;
            // What the app says it could not do is read in the form itself.
            if let Some(apps) = apps.filter(|_| operation.state == OperationState::Failed) {
                let done = operation.result.clone();
                let done = done
                    .and_then(|done| serde_json::from_value::<ActionDone>(done).ok())
                    .filter(|done| done.answered);
                if done.is_some() {
                    let sent = Filled {
                        command: &command,
                        values: &written,
                        arguments: &arguments,
                        before: before.as_ref(),
                        answer: done.as_ref(),
                        unsent: None,
                    };
                    if let Some(again) = apps.form_again(sent, tx).await {
                        return Ran::Screen(StatusCode::UNPROCESSABLE_ENTITY, again);
                    }
                }
            }
            let (status, tone, key, said) = match operation.state {
                OperationState::Succeeded => (
                    StatusCode::OK,
                    Tone::Good,
                    "action.call_succeeded",
                    Said::Done,
                ),
                OperationState::Requested | OperationState::Running => (
                    StatusCode::ACCEPTED,
                    Tone::Good,
                    "action.call_running",
                    Said::Running,
                ),
                _ => (
                    StatusCode::BAD_GATEWAY,
                    Tone::Failed,
                    "action.call_failed",
                    Said::Failed,
                ),
            };
            let stays = then.is_none();
            // Done or under way: where the screen said to go next, or to
            // what the action made. A watch comes back also when it failed
            // at once: the title's page says what came of it.
            if said != Said::Failed || (action == MEDIA_WATCH && operation.result.is_some()) {
                if let Some(target) = then.or_else(|| made(action, operation.result.as_ref())) {
                    return Ran::Done {
                        target,
                        message: operation.detail,
                        said: Some(said),
                    };
                }
            }
            let detail = match &operation.detail {
                Some(detail) => format!("{} · {detail}", operation.id),
                None => operation.id.to_string(),
            };
            let screen = notice(tx, module, tone, key, Some(detail));
            if stays {
                Ran::Stayed {
                    status,
                    screen,
                    said,
                }
            } else {
                Ran::Screen(status, screen)
            }
        }
        Ok(Called::DryRun(tried)) => {
            let reach = tried
                .plan
                .filter(|_| action == EXPOSURE_APPLY)
                .and_then(|plan| serde_json::from_value::<ApplyAnswer>(plan).ok());
            let refused = reach.as_ref().is_some_and(|r| r.plan.refusal.is_some());
            let (tone, key) = if refused {
                (Tone::Failed, "action.call_refused")
            } else {
                (Tone::Good, "action.call_tried")
            };
            let mut screen = notice(tx, module, tone, key, Some(tried.reason));
            if let Some(answer) = &reach {
                screen.blocks.extend(plan_blocks(tx, answer));
            }
            Ran::Screen(StatusCode::OK, screen)
        }
        Err(CallError { body, .. }) => {
            if let Some(apps) = apps.filter(|_| body.kind == ErrorKind::Invalid) {
                let sent = Filled {
                    command: &command,
                    values: &written,
                    arguments: &arguments,
                    before: before.as_ref(),
                    answer: None,
                    unsent: None,
                };
                if let Some(again) = apps.form_again(sent, tx).await {
                    return Ran::Screen(StatusCode::UNPROCESSABLE_ENTITY, again);
                }
            }
            let status = StatusCode::from_u16(body.kind.status())
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            if body.needs.as_deref() == Some(PROOF) {
                let mut screen = notice(tx, module, Tone::Failed, "people.needs_proof", None);
                let person = arguments.get("name").and_then(serde_json::Value::as_str);
                let back = match person.filter(|_| action == PEOPLE_SET) {
                    Some(name) => format!("/settings/people/{}", crate::percent_encode(name)),
                    None => "/settings/people".to_string(),
                };
                screen.blocks.push(Block::Table {
                    title: String::new(),
                    note: None,
                    columns: vec![Column::text(String::new())],
                    rows: vec![vec![Cell::Link {
                        text: tx.t("auth.prove"),
                        url: format!("/login?why=prove&next={}", crate::percent_encode(&back)),
                    }]],
                });
                return Ran::Screen(status, screen);
            }
            let key = if body.kind == ErrorKind::TooMany {
                "action.too_many"
            } else {
                "action.call_refused"
            };
            Ran::Screen(
                status,
                notice(tx, module, Tone::Failed, key, Some(body.message)),
            )
        }
    }
}

/// Whether the parameter `name` of the action is a list.
fn takes_list(spec: Option<&paapeos_core::api::actions::ActionSpec>, name: &str) -> bool {
    spec.and_then(|spec| spec.params.iter().find(|param| param.name == name))
        .and_then(|param| param.schema.as_ref())
        .is_some_and(|schema| schema["type"] == "array")
}

/// The place of what a call made, when its answer names it and no screen
/// could: the new deck.
fn made(action: &str, result: Option<&serde_json::Value>) -> Option<Target> {
    if action != STUDY_NEW_DECK {
        return None;
    }
    let deck = result?.get("id")?.as_u64()?;
    Some(Target::StudyDeck { deck })
}

/// The most bytes of a form sent in parts: a file, and room for the rest.
const FORM_MAX: usize = (FILE_MEGABYTES_MAX as usize + 1) * 1024 * 1024;
/// The most bytes of what a form sent in parts says besides its file.
const TEXTS_MAX: usize = 256 * 1024;

/// A form as a page sent it.
#[derive(Default)]
struct SentForm {
    fields: Vec<(String, String)>,
    /// The field whose file did not reach the app, and why.
    unsent: Option<(String, String)>,
}

impl SentForm {
    fn first(&self, name: &str) -> Option<&str> {
        let mut named = self.fields.iter().filter(|(known, _)| known == name);
        named.next().map(|(_, value)| value.as_str())
    }
}

/// The part of a form that holds a file, a piece at a time.
struct FilePart<'a> {
    first: Option<Bytes>,
    part: Part<'a>,
}

#[paapeos_core::async_trait]
impl Pieces for FilePart<'_> {
    async fn next(&mut self) -> ProviderResult<Option<Vec<u8>>> {
        if let Some(first) = self.first.take() {
            return Ok(Some(first.to_vec()));
        }
        let piece = self.part.chunk().await;
        piece
            .map(|piece| piece.map(|piece| piece.to_vec()))
            .map_err(|_| ProviderError::Unreachable("the form ended early".into()))
    }
}

/// Reads a form sent in parts, as a page without a script sends one with a
/// file (ADR 87). The page writes its token and its command before anything
/// else, so a file is taken only for a session and an action already known,
/// and goes to the app as it comes: the handle the app gives is the value of
/// its field. A form in another order is refused unread.
async fn read_parts(
    state: &Shared,
    tx: &Texts<'_>,
    mut request: Request,
    session: impl Fn(&str) -> bool,
) -> Result<SentForm, Response> {
    let refused = |why: &str| (StatusCode::BAD_REQUEST, why.to_string()).into_response();
    DefaultBodyLimit::max(FORM_MAX).apply(&mut request);
    let mut parts = Multipart::from_request(request, &())
        .await
        .map_err(IntoResponse::into_response)?;
    let mut form = SentForm::default();
    let (mut texts, mut files) = (0, 0);
    while let Some(mut part) = parts
        .next_field()
        .await
        .map_err(IntoResponse::into_response)?
    {
        let name = part.name().unwrap_or_default().to_string();
        let first = ["csrf", "command"]
            .into_iter()
            .find(|own| form.first(own).is_none());
        if first.is_some_and(|own| own != name) || (first.is_some() && part.file_name().is_some()) {
            return Err(refused("the form does not begin with csrf and command"));
        }
        if part.file_name().is_none() {
            let mut text = Vec::new();
            while let Some(piece) = part.chunk().await.map_err(IntoResponse::into_response)? {
                texts += piece.len();
                if texts > TEXTS_MAX {
                    return Err(StatusCode::PAYLOAD_TOO_LARGE.into_response());
                }
                text.extend_from_slice(&piece);
            }
            let text = String::from_utf8(text).map_err(|_| refused("a field is not text"))?;
            form.fields.push((name, text));
            continue;
        }
        // Without the session's own token nothing of a file is read: the
        // answer is the one of any form that expired.
        if !session(form.first("csrf").unwrap_or_default()) {
            return Ok(form);
        }
        // A file nobody chose is a field that was not given.
        let first = part.chunk().await.map_err(IntoResponse::into_response)?;
        let Some(first) = first.filter(|piece| !piece.is_empty()) else {
            continue;
        };
        files += 1;
        let command = form.first("command").unwrap_or_default();
        let command = serde_json::from_str::<Command>(command).ok();
        let to = match &command {
            Some(Command::Call { action, .. }) => FileFor::field(action, &name),
            _ => None,
        };
        let (Some(to), Some(apps), 1) = (to, state.service.installed_apps(), files) else {
            return Err(refused("the form has no such file"));
        };
        let mut pieces = FilePart {
            first: Some(first),
            part,
        };
        match apps.send_file(to, None, &mut pieces, tx).await {
            Ok(handle) => {
                form.fields.retain(|(known, _)| *known != name);
                form.fields.push((name, handle));
            }
            Err(AppError::Refused(refusal)) => form.unsent = Some((name, refusal.message)),
            Err(AppError::Unavailable(_)) => {
                form.unsent = Some((name, tx.t("form.file_failed")));
            }
        }
    }
    Ok(form)
}

/// The form again, when its file did not reach the app: what was written, and
/// why beside the file's field.
async fn unsent(
    state: &Shared,
    tx: &Texts<'_>,
    command: &Command,
    values: Values,
    (field, why): (&str, &str),
) -> Screen {
    let refused = || {
        let detail = Some(why.to_string());
        notice(
            tx,
            Module::Overview,
            Tone::Failed,
            "action.call_refused",
            detail,
        )
    };
    let (Some(apps), Ok(values)) = (state.service.installed_apps(), sent_values(values)) else {
        return refused();
    };
    let before = apps.form_kept(command, tx);
    let sent = Filled {
        command,
        values: &values,
        arguments: &serde_json::Map::new(),
        before: before.as_ref(),
        answer: None,
        unsent: Some((field.strip_prefix(FIELD_PREFIX).unwrap_or(field), why)),
    };
    apps.form_again(sent, tx).await.unwrap_or_else(refused)
}

/// `POST /actions/command`: any command or form of a screen, sent by a
/// browser session. The form carries the session's CSRF token (`csrf`), the
/// [`Command`] as JSON (`command`) and, for a form, its fields by name. The
/// use case checks the role and audits; this only checks the session, reads
/// the fields and answers with a page: the form again with what is wrong,
/// what a new enrolment token is, or a redirect to what changed, or back to
/// the page the form was on (`_back`, a path of this site). A second `csrf`
/// or `command` is refused: a field may not stand in for the page's own. A form
/// with a file comes as `multipart/form-data` ([`read_parts`]).
pub(crate) async fn form_command(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    request: Request,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Pool));
    let asker = caller.asker();
    let tx = state.texts_as(cx.lang, &asker);
    let session = |csrf: &str| {
        caller.via == Via::Session && same_origin(&headers) && caller.csrf_matches(csrf)
    };
    let in_parts = headers
        .get(header::CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok())
        .is_some_and(|kind| kind.to_ascii_lowercase().starts_with("multipart/form-data"));
    let read = if in_parts {
        read_parts(&state, &tx, request, session).await
    } else {
        Form::<Vec<(String, String)>>::from_request(request, &())
            .await
            .map(|Form(fields)| SentForm {
                fields,
                unsent: None,
            })
            .map_err(IntoResponse::into_response)
    };
    let sent = match read {
        Ok(sent) => sent,
        Err(response) => return response,
    };
    let mut values = Values::new();
    let (mut csrf, mut command, mut back) = (None, None, String::new());
    // The page writes its own two names before any field: a second one came
    // from a field, and says nothing of what the person sends.
    let mut twice = false;
    for (name, value) in sent.fields {
        let own = match name.as_str() {
            "csrf" => &mut csrf,
            "command" => &mut command,
            // Only a path of this site: nothing sends a person elsewhere.
            "_back" => {
                if safe_local_path(&value) == value {
                    back = value;
                }
                continue;
            }
            // Each value ticked of a field of several comes by itself.
            _ => {
                match values.entry(name) {
                    Entry::Occupied(mut before) if !value.is_empty() => {
                        let before = before.get_mut();
                        if !before.is_empty() {
                            before.push(',');
                        }
                        before.push_str(&value);
                    }
                    Entry::Occupied(_) => {}
                    Entry::Vacant(new) => {
                        new.insert(value);
                    }
                }
                continue;
            }
        };
        twice |= own.is_some();
        own.get_or_insert(value);
    }
    let session_ok = session(&csrf.unwrap_or_default());
    // A screen drawn here keeps the page it was sent from, not this route.
    let from = Asked {
        path: back.clone(),
        said: None,
    };
    let answer = |status: StatusCode, screen: Screen| {
        let cx = state.ctx(&headers, &caller, Some(screen.module));
        let html = ASKED.sync_scope(from.clone(), || render::still_screen(&cx, &screen));
        (status, page(html)).into_response()
    };
    let Some(principal) = caller.principal.clone().filter(|_| session_ok) else {
        return answer(
            StatusCode::FORBIDDEN,
            notice(&tx, Module::Pool, Tone::Failed, "action.expired", None),
        );
    };
    let command = command
        .filter(|_| !twice)
        .and_then(|command| serde_json::from_str::<Command>(&command).ok());
    let Some(command) = command else {
        return answer(
            StatusCode::BAD_REQUEST,
            notice(&tx, Module::Pool, Tone::Failed, "action.refused", None),
        );
    };
    if let Some((field, why)) = &sent.unsent {
        let again = unsent(&state, &tx, &command, values, (field, why)).await;
        return answer(StatusCode::UNPROCESSABLE_ENTITY, again);
    }
    let public = state.server.public_base().ok().flatten();
    match run_command(
        &state,
        &tx,
        &principal,
        command,
        values,
        server_url(&headers, public.as_deref()),
    )
    .await
    {
        Ran::Done { target, said, .. } => {
            let path = crate::routes::target_path(&target)
                .unwrap_or_else(|| crate::routes::page_path(Module::Overview).to_string());
            see(&said.map_or_else(|| path.clone(), |said| said.on(&path)))
        }
        // One that failed keeps its own screen: only that one says why.
        Ran::Stayed { said, .. } if said != Said::Failed && !back.is_empty() => {
            see(&said.on(&back))
        }
        Ran::Stayed { status, screen, .. } | Ran::Screen(status, screen) => answer(status, screen),
    }
}

/// `POST /api/v1/commands`: any command or form of a screen, for every
/// front end that draws screens (a phone, a desktop, a terminal). A
/// bearer token, or a browser session that sends its CSRF token in
/// `X-CSRF-Token`. The answer is always a [`CommandAnswer`], translated by
/// `Accept-Language`, with a status that says how it went.
pub(crate) async fn api_command(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let principal = match crate::controllers::pool::person(&caller, &headers) {
        Ok(principal) => principal,
        Err(response) => return response,
    };
    let request: CommandRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(problem) => {
            return error(
                StatusCode::BAD_REQUEST,
                &format!("expected {{\"command\", \"fields\"?}}: {problem}"),
            )
        }
    };
    let cx = state.ctx(&headers, &caller, None);
    let asker = caller.asker();
    let tx = state.texts_as(cx.lang, &asker);
    let public = state.server.public_base().ok().flatten();
    let ran = run_command(
        &state,
        &tx,
        &principal,
        request.command,
        request.fields,
        server_url(&headers, public.as_deref()),
    )
    .await;
    match ran {
        Ran::Done {
            target,
            message,
            said,
        } => {
            let status = if said == Some(Said::Running) {
                StatusCode::ACCEPTED
            } else {
                StatusCode::OK
            };
            (status, Json(CommandAnswer::Done { target, message })).into_response()
        }
        Ran::Stayed { status, screen, .. } | Ran::Screen(status, screen) => {
            (status, Json(CommandAnswer::Screen { screen })).into_response()
        }
    }
}

/// After a change, the page that shows it (a `303 See Other`, so reloading
/// it does not send the form again).
fn see(path: &str) -> Response {
    Redirect::to(path).into_response()
}

/// A screen of one notice of `module`, with `key`'s text.
fn notice(tx: &Texts, module: Module, tone: Tone, key: &str, detail: Option<String>) -> Screen {
    Screen {
        module,
        title: tx.t("action.title"),
        blocks: vec![Block::Notice {
            title: String::new(),
            tone,
            text: tx.t(key),
            detail,
            code: None,
        }],
    }
}

/// What the pool said when it refused or failed, for a page.
fn pool_refused(tx: &Texts, error: &PoolError) -> Screen {
    let key = match error {
        PoolError::Refused(_) => "pool.action_refused",
        PoolError::Unavailable(_) => "pool.action_failed",
    };
    let mut screen = notice(
        tx,
        Module::Pool,
        Tone::Failed,
        key,
        Some(refusal_text(error)),
    );
    screen.blocks.push(Block::Cards {
        title: String::new(),
        style: paapeos_core::presentation::ui::CardStyle::Panel,
        cards: vec![paapeos_core::presentation::ui::Card {
            title: tx.t("pool.back"),
            module: Some(Module::Pool),
            ..paapeos_core::presentation::ui::Card::default()
        }],
    });
    screen
}

fn refusal_text(error: &PoolError) -> String {
    match error {
        PoolError::Refused(refusal) => refusal.message.clone(),
        PoolError::Unavailable(message) => message.clone(),
    }
}

fn status_of_error(error: &PoolError) -> StatusCode {
    match error.kind() {
        Some(kind) => crate::controllers::pool::status_of(kind),
        None => StatusCode::SERVICE_UNAVAILABLE,
    }
}

/// The address machines reach this server at: `public` (`[server]
/// public_url`) when configured, else as the browser reached it. Then the
/// scheme is what a proxy says it served (`X-Forwarded-Proto`, `http` or
/// `https`, else `http`) and the `Host` header. `None` when there is no
/// configured address and the host is not only a name or an address with a
/// port, since the address goes into a command a person pastes in a shell.
pub(crate) fn server_url(headers: &HeaderMap, public: Option<&str>) -> Option<String> {
    if let Some(public) = public {
        return Some(public.trim_end_matches('/').to_string());
    }
    let host = headers.get(header::HOST)?.to_str().ok()?.trim();
    let plain = !host.is_empty()
        && host.len() <= 255
        && !host.starts_with(['-', '.', ':'])
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
    if !plain {
        return None;
    }
    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|scheme| scheme == "http" || scheme == "https")
        .unwrap_or_else(|| "http".to_string());
    Some(format!("{scheme}://{host}"))
}

fn describe(event: &AuditEvent) -> (Tone, &'static str, Option<&str>) {
    match &event.outcome {
        AuditOutcome::Succeeded => (Tone::Good, "action.succeeded", None),
        AuditOutcome::Refused(reason) => (Tone::Failed, "action.refused", Some(reason)),
        AuditOutcome::Failed(reason) => (Tone::Failed, "action.failed", Some(reason)),
        AuditOutcome::Requested => (Tone::Good, "action.succeeded", None),
        // An outcome this build does not know: claim nothing.
        _ => (Tone::Failed, "action.failed", None),
    }
}
