//! The gaming computers' routes (ADR 50): their games, what each is doing, and the page
//! that hands over to the streaming client. Waking one is the catalog's
//! `gaming_wake`, so there is no route of its own.

use crate::auth::Caller;
use crate::{lang_from, page, render, views, Shared};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::screens::games::{computers as computers_screen, play as play_screen};
use serde::Deserialize;

/// Who is not shown the games is not shown the computers.
fn not_shown() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({
            "error": "there are no games here for you: ask whoever runs paapeOS to open the games section to you"
        })),
    )
        .into_response()
}

/// `GET /api/v1/games/computers`.
pub(crate) async fn computers(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    match state.service.gaming_computers_for(&caller.asker()).await {
        Some(view) => Json(view).into_response(),
        None => not_shown(),
    }
}

/// `GET /api/v1/games/play`: the games of the computers, each with the one
/// it would be played on now. Playing one is the catalog's `gaming_play`.
pub(crate) async fn games_to_play(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let lang = lang_from(&headers, state.server.default_lang);
    match state.service.games_to_play_for(&caller.asker(), lang).await {
        Some(view) => Json(view).into_response(),
        None => not_shown(),
    }
}

/// `GET /api/v1/games/computers/ui`.
pub(crate) async fn computers_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    match state.service.gaming_computers_for(&asker).await {
        Some(view) => {
            let from = caller.session.as_deref();
            let sends = state.service.sends_games(&asker, from).await;
            Json(computers_screen(&texts, &view, sends)).into_response()
        }
        None => not_shown(),
    }
}

/// Which declared app to play.
#[derive(Debug, Deserialize)]
pub(crate) struct PlayQuery {
    app: Option<usize>,
}

/// `GET /games/computers/{id}/play?app=N`: what to open on this device. A
/// client that can start the program recognises the path and reads the
/// computer from the API.
pub(crate) async fn play(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<PlayQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let asker = caller.asker();
    let texts = state.texts_as(cx.lang, &asker);
    match state.service.gaming_play(&asker, &id, query.app) {
        Some(play) => page(render::screen(&cx, &play_screen(&texts, &play))).into_response(),
        None => (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response(),
    }
}
