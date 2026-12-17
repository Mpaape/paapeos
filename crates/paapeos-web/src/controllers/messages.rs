//! A person's messages (ADR 26). Every route needs a person's token or
//! session in every mode, and answers only that person's own inboxes; the
//! use case decides.
//!
//! A refusal is `{"error": true, "kind", "message"}`: `401` anonymous,
//! `404` not one of the caller's inboxes or conversations, `400` invalid,
//! `409` an encrypted conversation, `429` too many, `502` the messaging
//! server failed.

use crate::auth::Caller;
use crate::controllers::pool::person;
use crate::{lang_from, Shared};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::screens::messages as screens;
use paapeos_core::messages::{MessagesRefusal, MessagesRefusalKind, ReadRequest, ReplyRequest};
use serde::de::DeserializeOwned;
use serde::Deserialize;

pub(crate) fn status_of(kind: MessagesRefusalKind) -> StatusCode {
    match kind {
        MessagesRefusalKind::Anonymous => StatusCode::UNAUTHORIZED,
        MessagesRefusalKind::NotFound => StatusCode::NOT_FOUND,
        MessagesRefusalKind::Encrypted => StatusCode::CONFLICT,
        MessagesRefusalKind::TooMany => StatusCode::TOO_MANY_REQUESTS,
        MessagesRefusalKind::Failed => StatusCode::BAD_GATEWAY,
        _ => StatusCode::BAD_REQUEST,
    }
}

fn refusal(refused: MessagesRefusal) -> Response {
    (status_of(refused.kind), Json(refused)).into_response()
}

fn body<T: DeserializeOwned>(bytes: &Bytes) -> Result<T, Response> {
    serde_json::from_slice(bytes).map_err(|error| {
        refusal(MessagesRefusal::new(
            MessagesRefusalKind::Invalid,
            format!("the body is not what this route takes: {error}"),
        ))
    })
}

/// `?conversation=` of a thread's routes.
#[derive(Deserialize)]
pub(crate) struct Which {
    conversation: String,
}

/// `GET /api/v1/messages`.
pub(crate) async fn list(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    Json(state.service.messages(&caller.asker()).await).into_response()
}

/// `GET /api/v1/messages/ui`.
pub(crate) async fn list_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    let view = state.service.messages(&asker).await;
    Json(screens::messages(&texts, &view)).into_response()
}

/// `GET /api/v1/messages/{inbox}/thread?conversation=`.
pub(crate) async fn thread(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(inbox): Path<String>,
    Query(which): Query<Which>,
) -> Response {
    match state
        .service
        .thread(&caller.asker(), &inbox, &which.conversation)
        .await
    {
        Ok(thread) => Json(thread).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `GET /api/v1/messages/{inbox}/thread/ui?conversation=`.
pub(crate) async fn thread_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(inbox): Path<String>,
    Query(which): Query<Which>,
) -> Response {
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    match state
        .service
        .thread(&asker, &inbox, &which.conversation)
        .await
    {
        Ok(thread) => Json(screens::thread(&texts, &thread)).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `POST /api/v1/messages/{inbox}/read`.
pub(crate) async fn read(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(inbox): Path<String>,
    bytes: Bytes,
) -> Response {
    if let Err(response) = person(&caller, &headers) {
        return response;
    }
    let request: ReadRequest = match body(&bytes) {
        Ok(request) => request,
        Err(response) => return response,
    };
    match state
        .service
        .mark_read(&caller.asker(), &inbox, &request)
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `POST /api/v1/messages/{inbox}/reply`.
pub(crate) async fn reply(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(inbox): Path<String>,
    bytes: Bytes,
) -> Response {
    if let Err(response) = person(&caller, &headers) {
        return response;
    }
    let request: ReplyRequest = match body(&bytes) {
        Ok(request) => request,
        Err(response) => return response,
    };
    match state.service.reply(&caller.asker(), &inbox, &request).await {
        Ok(replied) => Json(replied).into_response(),
        Err(refused) => refusal(refused),
    }
}
