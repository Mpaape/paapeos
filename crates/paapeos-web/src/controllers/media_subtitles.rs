//! The subtitles of a film or an episode, and asking for one.
use super::media_requests::{device, error, refused};
use super::pool::person;
use crate::auth::Caller;
use crate::Shared;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::media_requests::RequestError;
use paapeos_core::media_subtitles::{Selection, Work};
use paapeos_core::ports::ProviderError;
use serde_json::json;

const WORK: &str = "name a film by an id, or an episode by its series' id, season and episode";

pub(crate) async fn list(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    work: Result<Query<Work>, QueryRejection>,
) -> Response {
    let Some(who) = caller.principal.as_ref() else {
        return error(StatusCode::UNAUTHORIZED, "sign in first");
    };
    let Ok(Query(work)) = work else {
        return error(StatusCode::BAD_REQUEST, WORK);
    };
    match state
        .service
        .subtitles_of(who, device(&state, &caller).await, &work)
        .await
    {
        Ok(listing) => ([(header::CACHE_CONTROL, "no-store")], Json(listing)).into_response(),
        Err(ProviderError::Invalid(_)) => error(StatusCode::BAD_REQUEST, WORK),
        Err(_) => error(StatusCode::FORBIDDEN, "sign in first"),
    }
}

pub(crate) async fn ask(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(source): Path<String>,
    headers: HeaderMap,
    selection: Result<Json<Selection>, JsonRejection>,
) -> Response {
    let who = match person(&caller, &headers) {
        Ok(who) => who,
        Err(response) => return response,
    };
    let Ok(Json(selection)) = selection else {
        return error(StatusCode::BAD_REQUEST, WORK);
    };
    match state
        .service
        .ask_subtitle(&who, device(&state, &caller).await, &source, &selection)
        .await
    {
        Ok(asked) => (
            StatusCode::ACCEPTED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({ "state": asked })),
        )
            .into_response(),
        Err(RequestError::Forbidden) => error(StatusCode::FORBIDDEN, "subtitles not granted"),
        Err(RequestError::Missing) => error(StatusCode::NOT_FOUND, "unknown subtitle source"),
        Err(other) => refused(other),
    }
}
