//! The game libraries' routes (ADR 26): read only. The use case decides
//! who among the household sees them (ADR 31).

use crate::auth::Caller;
use crate::{lang_from, Shared};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::screens::games::games as games_screen;

/// Who is not shown the games: as for a section they do not see (ADR 22),
/// nothing says what they hold.
fn not_shown() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({
            "error": "there are no games here for you: ask whoever runs paapeOS to open the games section to you"
        })),
    )
        .into_response()
}

/// `GET /api/v1/games`.
pub(crate) async fn games(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    match state.service.game_libraries_for(&caller.asker()).await {
        Some(view) => Json(view).into_response(),
        None => not_shown(),
    }
}

/// `GET /api/v1/games/ui`.
pub(crate) async fn games_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    match state.service.game_libraries_for(&asker).await {
        Some(view) => Json(games_screen(&texts, &view)).into_response(),
        None => not_shown(),
    }
}
