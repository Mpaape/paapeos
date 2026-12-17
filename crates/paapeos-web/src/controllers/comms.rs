//! The communications layer's routes (ADR 18). Each asks a use case of
//! [`Comms`] and turns its answer, or its refusal, into a response: the use
//! case checks the role, decides and audits.
//!
//! A refusal is `{"error", "kind", "message"}` with a status that matches
//! its kind. When `[comms]` is off, the two lists answer
//! `{"enabled": false}` and the other routes refuse with the kind
//! `disabled`.

use crate::auth::Caller;
use crate::controllers::pool::person;
use crate::Shared;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::comms::{Comms, CommsError};
use paapeos_core::api::comms::{
    ChannelList, CommsRefusal, CommsRefusalKind, OutboxList, OutboxParams, TestRequest,
};
use paapeos_core::comms::{DeliveryId, Message};
use serde::de::DeserializeOwned;
use serde::Serialize;

/// `?state=` of the outbox's screen.
#[derive(serde::Deserialize)]
pub(crate) struct ScreenParams {
    #[serde(default)]
    state: Option<String>,
}

/// `GET /api/v1/comms/outbox/ui?state=`: the outbox as a screen (ADR 32).
pub(crate) async fn outbox_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(params): Query<ScreenParams>,
) -> Response {
    let lang = crate::lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let tx = state.texts_as(lang, &asker);
    match state
        .service
        .outbox_screen(&tx, params.state.as_deref())
        .await
    {
        Ok(screen) => Json(screen).into_response(),
        Err(error) => failure(error),
    }
}

/// How many deliveries a page holds when the caller does not say.
const OUTBOX_PAGE: usize = 100;

type Answer = Result<Response, Response>;

/// The HTTP status of a refusal of `kind`.
pub(crate) fn status_of(kind: CommsRefusalKind) -> StatusCode {
    match kind {
        CommsRefusalKind::Disabled | CommsRefusalKind::NotFound => StatusCode::NOT_FOUND,
        CommsRefusalKind::Forbidden => StatusCode::FORBIDDEN,
        CommsRefusalKind::State => StatusCode::CONFLICT,
        CommsRefusalKind::Unroutable => StatusCode::UNPROCESSABLE_ENTITY,
        CommsRefusalKind::TooMany => StatusCode::TOO_MANY_REQUESTS,
        _ => StatusCode::BAD_REQUEST,
    }
}

fn refusal(kind: CommsRefusalKind, message: &str) -> Response {
    (status_of(kind), Json(CommsRefusal::new(kind, message))).into_response()
}

fn failure(error: CommsError) -> Response {
    match error {
        CommsError::Refused(refused) => refusal(refused.kind, &refused.message),
        CommsError::Unavailable(message) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "error": message })),
        )
            .into_response(),
    }
}

fn answer<T: Serialize>(result: Result<T, CommsError>) -> Answer {
    result
        .map(|value| Json(value).into_response())
        .map_err(failure)
}

/// The communications layer, or the refusal that says it is off.
fn comms(state: &Shared) -> Result<&Comms, Response> {
    state.service.comms().map(|comms| &**comms).ok_or_else(|| {
        refusal(
            CommsRefusalKind::Disabled,
            "the communications layer is off: it needs [comms] enabled = true",
        )
    })
}

fn body<T: DeserializeOwned>(bytes: &Bytes) -> Result<T, Response> {
    serde_json::from_slice(bytes).map_err(|error| {
        refusal(
            CommsRefusalKind::Invalid,
            &format!("the body is not what this route takes: {error}"),
        )
    })
}

/// `GET /api/v1/comms/channels`.
pub(crate) async fn channels(State(state): State<Shared>) -> Answer {
    match state.service.comms() {
        Some(comms) => answer(comms.channels().await),
        None => Ok(Json(ChannelList {
            enabled: false,
            channels: Vec::new(),
        })
        .into_response()),
    }
}

/// `GET /api/v1/comms/outbox`.
pub(crate) async fn outbox(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    query: Result<Query<OutboxParams>, axum::extract::rejection::QueryRejection>,
) -> Answer {
    let Some(comms) = state.service.comms() else {
        return Ok(Json(OutboxList {
            enabled: false,
            entries: Vec::new(),
            next: None,
        })
        .into_response());
    };
    let Query(params) =
        query.map_err(|error| refusal(CommsRefusalKind::Invalid, &error.body_text()))?;
    answer(
        comms
            .outbox(
                caller.principal.as_ref().filter(|_| caller.is_person()),
                params.state.as_deref(),
                params.before.map(DeliveryId),
                params.limit.unwrap_or(OUTBOX_PAGE),
            )
            .await,
    )
}

/// `POST /api/v1/comms/send`.
pub(crate) async fn send(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Answer {
    let comms = comms(&state)?;
    let principal = person(&caller, &headers)?;
    let message: Message = body(&bytes)?;
    answer(comms.send(&principal, message).await)
}

/// `POST /api/v1/comms/test`.
pub(crate) async fn test(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Answer {
    let comms = comms(&state)?;
    let principal = person(&caller, &headers)?;
    let request: TestRequest = body(&bytes)?;
    answer(
        comms
            .test(&principal, &request.channel, request.recipient)
            .await,
    )
}

/// `POST /api/v1/comms/outbox/{id}/retry`.
pub(crate) async fn retry(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Answer {
    let comms = comms(&state)?;
    let principal = person(&caller, &headers)?;
    let id = id.parse::<u64>().map_err(|_| {
        refusal(
            CommsRefusalKind::Invalid,
            &format!(
                "a delivery's id is a number, not \"{}\"",
                id.escape_default()
            ),
        )
    })?;
    answer(comms.retry(&principal, DeliveryId(id)).await)
}
