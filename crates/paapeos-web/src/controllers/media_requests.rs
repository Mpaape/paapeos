//! Authenticated discovery, submission and following of media requests, and
//! the one search over them and the house's catalogues.
use super::pool::person;
use crate::auth::{Caller, Via};
use crate::Shared;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::{media_requests::RequestError, ActionError};
use paapeos_core::media_requests::Selection;
use paapeos_core::model::time;
use paapeos_core::ports::{ProviderError, ProviderResult};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub(super) fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"error":message}))).into_response()
}

pub(super) fn too_many(retry_after: std::time::Duration) -> Response {
    let mut response = error(StatusCode::TOO_MANY_REQUESTS, "request limit exceeded");
    response.headers_mut().insert(
        header::RETRY_AFTER,
        axum::http::HeaderValue::from(retry_after.as_secs().max(1)),
    );
    response
}

#[derive(Deserialize)]
pub(crate) struct Search {
    q: String,
}

/// Only a bearer credential of an approved device yields a session id.
/// No id is ever taken from a request parameter or a browser cookie.
pub(super) async fn device<'a>(state: &Shared, caller: &'a Caller) -> Option<&'a str> {
    let id = caller
        .session
        .as_deref()
        .filter(|_| caller.via == Via::Token)?;
    state
        .auth
        .session_live(id, time::now_unix())
        .await
        .then_some(id)
}

pub(crate) async fn search(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(search): Query<Search>,
) -> Response {
    let Some(who) = caller.principal.as_ref() else {
        return error(StatusCode::UNAUTHORIZED, "sign in first");
    };
    searched(
        state
            .service
            .search_media_requests(who, device(&state, &caller).await, &search.q)
            .await,
    )
}

pub(crate) async fn everywhere(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(search): Query<Search>,
) -> Response {
    let Some(who) = caller.principal.as_ref() else {
        return error(StatusCode::UNAUTHORIZED, "sign in first");
    };
    searched(
        state
            .service
            .media_search(who, device(&state, &caller).await, &search.q)
            .await,
    )
}

/// What a search found, or why there is no answer.
fn searched<T: Serialize>(found: ProviderResult<T>) -> Response {
    match found {
        Ok(found) => ([(header::CACHE_CONTROL, "no-store")], Json(found)).into_response(),
        Err(ProviderError::Invalid(_)) => error(
            StatusCode::BAD_REQUEST,
            "enter a title of up to 120 characters",
        ),
        Err(_) => error(StatusCode::FORBIDDEN, "sign in first"),
    }
}

pub(crate) async fn followed(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    let Some(who) = caller.principal.as_ref() else {
        return error(StatusCode::UNAUTHORIZED, "sign in first");
    };
    match state
        .service
        .media_requests_followed(who, device(&state, &caller).await)
        .await
    {
        Ok(followed) => ([(header::CACHE_CONTROL, "no-store")], Json(followed)).into_response(),
        Err(_) => error(StatusCode::FORBIDDEN, "sign in first"),
    }
}

pub(crate) async fn submit(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(source): Path<String>,
    headers: HeaderMap,
    Json(selection): Json<Selection>,
) -> Response {
    let who = match person(&caller, &headers) {
        Ok(who) => who,
        Err(response) => return response,
    };
    match state
        .service
        .request_media(&who, device(&state, &caller).await, &source, &selection)
        .await
    {
        Ok(done) => {
            let mut answer = json!(done);
            answer["id"] = selection.id.into();
            ([(header::CACHE_CONTROL, "no-store")], Json(answer)).into_response()
        }
        Err(why) => refused(why),
    }
}

pub(crate) async fn title(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path((source, item)): Path<(String, String)>,
) -> Response {
    let Some(who) = caller.principal.as_ref() else {
        return error(StatusCode::UNAUTHORIZED, "sign in first");
    };
    match state
        .service
        .media_askable(who, device(&state, &caller).await, &source, &item)
        .await
    {
        Ok(found) => ([(header::CACHE_CONTROL, "no-store")], Json(found)).into_response(),
        Err(ProviderError::Unauthorized(why)) if why == "sign in first" => {
            error(StatusCode::FORBIDDEN, "sign in first")
        }
        Err(ProviderError::NotFound(_)) => error(StatusCode::NOT_FOUND, "no such title"),
        Err(ProviderError::Unsupported(_)) => error(
            StatusCode::NOT_IMPLEMENTED,
            "this request manager does not tell one title",
        ),
        Err(_) => error(
            StatusCode::BAD_GATEWAY,
            "the request manager did not answer",
        ),
    }
}

/// Takes one request back. Sending it is the confirmation. Somebody else's
/// request answers as one that does not exist.
pub(crate) async fn cancel(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path((source, request)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let who = match person(&caller, &headers) {
        Ok(who) => who,
        Err(response) => return response,
    };
    match state
        .service
        .cancel_media_request(&who, &source, &request, true)
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(RequestError::Missing | RequestError::Forbidden) => {
            error(StatusCode::NOT_FOUND, "no such request")
        }
        Err(why) => refused(why),
    }
}

/// The answer to a request that was not submitted.
pub(super) fn refused(why: RequestError) -> Response {
    match why {
        RequestError::Forbidden => error(StatusCode::FORBIDDEN, "requests not granted"),
        RequestError::Invalid => error(StatusCode::BAD_REQUEST, "invalid or unconfirmed selection"),
        RequestError::Missing => error(StatusCode::NOT_FOUND, "unknown request source"),
        RequestError::Language => error(
            StatusCode::BAD_REQUEST,
            "no subtitle is offered in this language",
        ),
        RequestError::Finished => error(
            StatusCode::CONFLICT,
            "something of it arrived, or it was refused",
        ),
        RequestError::Upstream => {
            error(StatusCode::BAD_GATEWAY, "request not confirmed by provider")
        }
        RequestError::Action(ActionError::TooMany { retry_after }) => too_many(retry_after),
        RequestError::Action(_) => {
            error(StatusCode::SERVICE_UNAVAILABLE, "request audit unavailable")
        }
    }
}
