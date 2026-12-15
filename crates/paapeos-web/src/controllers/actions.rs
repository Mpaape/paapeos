//! Actions: what changes something. Each one is a use case that checks the
//! caller's role and audits every attempt; these controllers only check how
//! the caller proved who they are, and turn the audit event into a response.

use crate::auth::{Caller, Via};
use crate::{page, render, same_origin, Shared};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Form, Json};
use paapeos_app::pool::PoolError;
use paapeos_app::screens::pool::{self as screens, FormState, PoolOverview};
use paapeos_app::screens::Texts;
use paapeos_app::ActionError;
use paapeos_core::api::pool::DrainRequest;
use paapeos_core::model::{
    time, AuditEvent, AuditOutcome, Module, Principal, WorkloadKind, WorkloadRef,
};
use paapeos_core::presentation::forms::{self, Values};
use paapeos_core::presentation::ui::{Block, Command, Screen, Tone};
use serde::Deserialize;
use serde_json::json;

/// The header a browser session sends its CSRF token in, for the JSON API.
pub(crate) const CSRF_HEADER: &str = "x-csrf-token";

/// What to restart, as the JSON API and the MCP tool take it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RestartRequest {
    pub(crate) namespace: String,
    pub(crate) kind: String,
    pub(crate) name: String,
}

impl RestartRequest {
    pub(crate) fn parts(self) -> Result<(WorkloadKind, WorkloadRef), String> {
        let kind = self
            .kind
            .parse::<WorkloadKind>()
            .map_err(|e| e.to_string())?;
        Ok((
            kind,
            WorkloadRef {
                namespace: self.namespace,
                name: self.name,
            },
        ))
    }
}

#[derive(Deserialize)]
pub(crate) struct RestartForm {
    namespace: String,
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
    let Some(principal) = caller.principal.clone() else {
        return error(StatusCode::UNAUTHORIZED, "sign in with an API token");
    };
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
                &format!("expected {{\"namespace\", \"kind\", \"name\"}}: {problem}"),
            )
        }
    };
    let (kind, workload) = match request.parts() {
        Ok(parts) => parts,
        Err(problem) => return error(StatusCode::BAD_REQUEST, &problem),
    };
    match state.service.restart(&principal, kind, workload).await {
        Ok(event) => (status_of(&event.outcome), Json(event)).into_response(),
        Err(ActionError::TooMany { retry_after }) => {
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
        Err(problem) => error(StatusCode::SERVICE_UNAVAILABLE, &problem.to_string()),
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
    let tx = state.texts(cx.lang, caller.principal.as_ref());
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
    let Some(principal) = caller.principal.clone().filter(|_| session_ok) else {
        return notice(
            StatusCode::FORBIDDEN,
            Tone::Failed,
            tx.t("action.expired"),
            None,
        );
    };
    let request = RestartRequest {
        namespace: form.namespace,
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
    restart(&state, &cx, &tx, &principal, kind, workload).await
}

/// Restarts a workload for a browser session, and says how it ended.
async fn restart(
    state: &Shared,
    cx: &crate::views::Ctx<'_>,
    tx: &Texts<'_>,
    principal: &Principal,
    kind: WorkloadKind,
    workload: WorkloadRef,
) -> Response {
    let answer = |status: StatusCode, tone: Tone, key: &str, detail: Option<String>| {
        let screen = notice(tx, Module::Infra, tone, key, detail);
        (status, page(render::still_screen(cx, &screen))).into_response()
    };
    match state.service.restart(principal, kind, workload).await {
        Ok(event) => {
            let (tone, key, reason) = describe(&event);
            let detail = match reason {
                Some(reason) => format!("{} · {reason}", event.target),
                None => event.target.clone(),
            };
            answer(status_of(&event.outcome), tone, key, Some(detail))
        }
        Err(ActionError::TooMany { .. }) => answer(
            StatusCode::TOO_MANY_REQUESTS,
            Tone::Failed,
            "action.too_many",
            None,
        ),
        Err(problem) => answer(
            StatusCode::SERVICE_UNAVAILABLE,
            Tone::Failed,
            "action.not_audited",
            Some(problem.to_string()),
        ),
    }
}

/// `POST /actions/command`: any command or form of a screen, sent by a
/// browser session. The form carries the session's CSRF token (`csrf`), the
/// [`Command`] as JSON (`command`) and, for a form, its fields by name. The
/// use case checks the role and audits; this only checks the session, reads
/// the fields and answers with a page: the form again with what is wrong,
/// what a new enrolment token is, or a redirect to what changed.
pub(crate) async fn form_command(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(sent): Form<Vec<(String, String)>>,
) -> Response {
    let mut values = Values::new();
    let (mut csrf, mut command) = (String::new(), String::new());
    for (name, value) in sent {
        match name.as_str() {
            "csrf" => csrf = value,
            "command" => command = value,
            _ => {
                values.insert(name, value);
            }
        }
    }
    let cx = state.ctx(&headers, &caller, Some(Module::Pool));
    let tx = state.texts(cx.lang, caller.principal.as_ref());
    let answer = |status: StatusCode, screen: Screen| {
        (status, page(render::still_screen(&cx, &screen))).into_response()
    };
    let session_ok =
        caller.via == Via::Session && same_origin(&headers) && caller.csrf_matches(&csrf);
    let Some(principal) = caller.principal.clone().filter(|_| session_ok) else {
        return answer(
            StatusCode::FORBIDDEN,
            notice(&tx, Module::Pool, Tone::Failed, "action.expired", None),
        );
    };
    let Ok(command) = serde_json::from_str::<Command>(&command) else {
        return answer(
            StatusCode::BAD_REQUEST,
            notice(&tx, Module::Pool, Tone::Failed, "action.refused", None),
        );
    };
    if let Command::RestartWorkload {
        kind,
        namespace,
        name,
    } = command
    {
        let cx = state.ctx(&headers, &caller, Some(Module::Infra));
        let workload = WorkloadRef { namespace, name };
        return restart(&state, &cx, &tx, &principal, kind, workload).await;
    }
    let Some(pool) = state.pool() else {
        return answer(
            StatusCode::NOT_FOUND,
            screens::overview(&tx, &PoolOverview::off(time::now_unix())),
        );
    };
    match command {
        Command::CreateEnrolment => {
            let default_ttl = pool.settings().enrolment_ttl_seconds;
            let again = |state: FormState| screens::enrolment_form(&tx, default_ttl, &state);
            let request = match forms::enrolment::read(&values) {
                Ok(request) => request,
                Err(errors) => {
                    let state = FormState {
                        values,
                        errors,
                        refusal: None,
                    };
                    return answer(StatusCode::UNPROCESSABLE_ENTITY, again(state));
                }
            };
            match pool.create_enrolment(&principal, request).await {
                Ok(created) => {
                    let screen = screens::enrolment(&tx, &created, server_url(&headers).as_deref());
                    answer(StatusCode::OK, screen)
                }
                Err(error) => {
                    let state = FormState {
                        values,
                        errors: Vec::new(),
                        refusal: Some(refusal_text(&error)),
                    };
                    answer(status_of_error(&error), again(state))
                }
            }
        }
        Command::SubmitTask => {
            let profiles: Vec<String> = pool.settings().profiles.keys().cloned().collect();
            let again = |state: FormState| screens::task_form(&tx, &profiles, &state);
            let request = match forms::task::read(&values) {
                Ok(request) => request,
                Err(errors) => {
                    let state = FormState {
                        values,
                        errors,
                        refusal: None,
                    };
                    return answer(StatusCode::UNPROCESSABLE_ENTITY, again(state));
                }
            };
            match pool.submit(&principal, request).await {
                Ok(submitted) => see(&format!("/pool/tasks/{}", submitted.task.id)),
                Err(error) => {
                    let state = FormState {
                        values,
                        errors: Vec::new(),
                        refusal: Some(refusal_text(&error)),
                    };
                    answer(status_of_error(&error), again(state))
                }
            }
        }
        Command::CancelTask { task } => {
            let back = format!("/pool/tasks/{task}");
            match pool.cancel(&principal, task).await {
                Ok(_) => see(&back),
                Err(error) => answer(status_of_error(&error), pool_refused(&tx, &error)),
            }
        }
        Command::RetryTask { task } => {
            let back = format!("/pool/tasks/{task}");
            match pool.retry(&principal, task).await {
                Ok(_) => see(&back),
                Err(error) => answer(status_of_error(&error), pool_refused(&tx, &error)),
            }
        }
        Command::DrainMachine { machine, drain } => {
            match pool
                .drain(&principal, machine, DrainRequest { drain })
                .await
            {
                Ok(_) => see(crate::routes::page_path(Module::Pool)),
                Err(error) => answer(status_of_error(&error), pool_refused(&tx, &error)),
            }
        }
        _ => answer(
            StatusCode::BAD_REQUEST,
            notice(&tx, Module::Pool, Tone::Failed, "action.refused", None),
        ),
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

/// The address machines reach this server at, as the browser reached it:
/// the scheme a proxy says it served (`X-Forwarded-Proto`, `http` or
/// `https`, else `http`) and the `Host` header. `None` when the host is not
/// only a name or an address with a port, since the address goes into a
/// command a person pastes in a shell.
pub(crate) fn server_url(headers: &HeaderMap) -> Option<String> {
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
