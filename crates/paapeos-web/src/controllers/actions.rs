//! Actions: what changes something. Each one is a use case that checks the
//! caller's role and audits every attempt; these controllers only check how
//! the caller proved who they are, and turn the audit event into a response.

use crate::auth::{Caller, Via};
use crate::{page, render, same_origin, Shared};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Form, Json};
use paapeos_app::ActionError;
use paapeos_core::model::{AuditEvent, AuditOutcome, Module, WorkloadKind, WorkloadRef};
use paapeos_core::presentation::ui::{Block, Screen, Tone};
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
    match state.service.restart(&principal, kind, workload).await {
        Ok(event) => {
            let (tone, key, reason) = describe(&event);
            let detail = match reason {
                Some(reason) => format!("{} · {reason}", event.target),
                None => event.target.clone(),
            };
            notice(status_of(&event.outcome), tone, tx.t(key), Some(detail))
        }
        Err(ActionError::TooMany { .. }) => notice(
            StatusCode::TOO_MANY_REQUESTS,
            Tone::Failed,
            tx.t("action.too_many"),
            None,
        ),
        Err(problem) => notice(
            StatusCode::SERVICE_UNAVAILABLE,
            Tone::Failed,
            tx.t("action.not_audited"),
            Some(problem.to_string()),
        ),
    }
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
