//! The action catalog (ADR 23): `GET /api/v1/actions`, `POST
//! /api/v1/actions/{id}` and `GET /api/v1/operations/{id}`. Every refusal
//! is the one envelope of `docs/reference/errors.md`.

use crate::auth::{Caller, Via};
use crate::controllers::actions::CSRF_HEADER;
use crate::{same_origin, Shared};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::actions::{CallError, Called};
use paapeos_core::api::actions::{ActionList, CallRequest, ErrorBody, ErrorKind, OperationState};
use paapeos_core::model::Principal;

/// The header a caller names a call with, to send it again safely.
pub(crate) const IDEMPOTENCY_HEADER: &str = "idempotency-key";

/// `body` as a response: its kind's status, and `Retry-After` when it
/// says when to ask again.
pub(crate) fn envelope(body: ErrorBody) -> Response {
    let status =
        StatusCode::from_u16(body.kind.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let retry_after = body.retry_after;
    let mut response = (status, Json(body)).into_response();
    if let Some(seconds) = retry_after {
        response
            .headers_mut()
            .insert(axum::http::header::RETRY_AFTER, HeaderValue::from(seconds));
    }
    response
}

/// The person calling: a token, or a browser session that sends its CSRF
/// token in `X-CSRF-Token` from this site. As strict as every other
/// action route.
pub(crate) fn person(caller: &Caller, headers: &HeaderMap) -> Result<Principal, Response> {
    let Some(principal) = caller.principal.clone().filter(|_| caller.is_person()) else {
        return Err(envelope(ErrorBody::new(
            ErrorKind::Unauthorized,
            "sign in with an API token",
        )));
    };
    if caller.via == Via::Session {
        let sent = headers
            .get(CSRF_HEADER)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !same_origin(headers) || !caller.csrf_matches(sent) {
            return Err(envelope(
                ErrorBody::new(
                    ErrorKind::Forbidden,
                    "a browser session must send its CSRF token in X-CSRF-Token",
                )
                .needs("X-CSRF-Token"),
            ));
        }
    }
    Ok(principal)
}

/// `GET /api/v1/actions`: every action the server offers now, with what
/// each takes and the role it needs.
pub(crate) async fn list(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    Json(ActionList {
        actions: state.service.catalog_for(&caller.asker()).await,
    })
    .into_response()
}

/// The status of an operation's answer: `200` when it ended well, `202`
/// while it goes on, `502` when it failed, `200` for a replay.
fn status_of(state: OperationState) -> StatusCode {
    match state {
        OperationState::Requested | OperationState::Running => StatusCode::ACCEPTED,
        OperationState::Failed => StatusCode::BAD_GATEWAY,
        _ => StatusCode::OK,
    }
}

/// `POST /api/v1/actions/{id}`: runs an action (`{arguments, dry_run}`),
/// once per `Idempotency-Key`.
pub(crate) async fn call(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(response) = person(&caller, &headers) {
        return response;
    }
    let request: CallRequest = if body.iter().all(u8::is_ascii_whitespace) {
        CallRequest::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(request) => request,
            Err(problem) => {
                return envelope(
                    ErrorBody::new(
                        ErrorKind::Invalid,
                        format!("expected {{\"arguments\"?, \"dry_run\"?}}: {problem}"),
                    )
                    .needs("body"),
                )
            }
        }
    };
    if id == "people_invite_device" {
        if let Some(actor) = &caller.principal {
            let person = request
                .arguments
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            state.auth.refuse_catalog_admission(actor, person).await;
        }
    }
    let key = match headers.get(IDEMPOTENCY_HEADER).map(HeaderValue::to_str) {
        None => None,
        Some(Ok(key)) => Some(key.to_string()),
        Some(Err(_)) => {
            return envelope(
                ErrorBody::new(
                    ErrorKind::Invalid,
                    "the Idempotency-Key must be visible ASCII",
                )
                .needs("Idempotency-Key"),
            )
        }
    };
    let lang = state.ctx(&headers, &caller, None).lang;
    match state
        .service
        .call(&caller.asker(), &id, request, key.as_deref(), lang.code())
        .await
    {
        Ok(Called::Ran(answer)) => {
            let status = if answer.replayed {
                StatusCode::OK
            } else {
                status_of(answer.operation.state)
            };
            (status, Json(answer)).into_response()
        }
        Ok(Called::DryRun(dry)) => Json(dry).into_response(),
        Err(CallError { body, .. }) => envelope(body),
    }
}

/// `GET /api/v1/operations/{id}`: where an operation stands, for the
/// caller who started it.
pub(crate) async fn operation(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Response {
    let Some(principal) = caller.principal.as_ref().filter(|_| caller.is_person()) else {
        return envelope(ErrorBody::new(
            ErrorKind::Unauthorized,
            "sign in with the API token that started the operation",
        ));
    };
    match state.service.operation(principal, &id) {
        Some(operation) => Json(operation).into_response(),
        None => envelope(ErrorBody::new(
            ErrorKind::NotFound,
            "no operation of yours has this id: it may have ended more than a day ago, or before the server restarted",
        )),
    }
}
