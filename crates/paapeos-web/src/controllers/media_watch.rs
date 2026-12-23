//! "Watch": the players of the media sources, and telling one to play.

use super::media_catalog::refused;
use super::media_requests::{device, error, too_many};
use super::pool::person;
use crate::auth::Caller;
use crate::Shared;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::media_watch::{WatchError, WatchRequest, WatchState};
use paapeos_app::ActionError;

const NO_STORE: [(header::HeaderName, &str); 1] = [(header::CACHE_CONTROL, "no-store")];

pub(crate) async fn players(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    match state.service.media_players(&caller.asker()).await {
        Ok(players) => (NO_STORE, Json(players)).into_response(),
        Err(error) => refused(error),
    }
}

/// `202` while the server looks for the player and for the title on it, `200`
/// when the watch ended at once: it was refused. For the caller's own device
/// only a live device session will do, as for `play`.
pub(crate) async fn watch(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(source): Path<String>,
    headers: HeaderMap,
    Json(request): Json<WatchRequest>,
) -> Response {
    if let Err(response) = person(&caller, &headers) {
        return response;
    }
    let own = request.own;
    let device = device(&state, &caller).await;
    match state
        .service
        .media_watch(&caller.asker(), device, &source, request)
        .await
    {
        Ok(answer) => {
            let status = if answer.state == WatchState::Waiting {
                StatusCode::ACCEPTED
            } else {
                StatusCode::OK
            };
            (status, NO_STORE, Json(answer)).into_response()
        }
        Err(WatchError::Forbidden) if own && device.is_none() => error(
            StatusCode::FORBIDDEN,
            "approve this device before starting playback",
        ),
        Err(WatchError::Forbidden) => error(StatusCode::FORBIDDEN, "watching there is not granted"),
        Err(WatchError::Invalid(reason)) => error(StatusCode::UNPROCESSABLE_ENTITY, reason),
        Err(WatchError::Missing) => error(StatusCode::NOT_FOUND, "media source unavailable"),
        Err(WatchError::Unsupported) => error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "this media source has no players to command",
        ),
        Err(WatchError::Upstream(failure)) => error(StatusCode::BAD_GATEWAY, &failure.to_string()),
        Err(WatchError::Action(ActionError::TooMany { retry_after })) => too_many(retry_after),
        Err(WatchError::Action(_)) => {
            error(StatusCode::SERVICE_UNAVAILABLE, "watch audit unavailable")
        }
    }
}

pub(crate) async fn status(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Response {
    let device = device(&state, &caller).await;
    match state
        .service
        .media_watch_status(&caller.asker(), device, &id)
    {
        Some(status) => (NO_STORE, Json(status)).into_response(),
        None => error(StatusCode::NOT_FOUND, "no such watch"),
    }
}
