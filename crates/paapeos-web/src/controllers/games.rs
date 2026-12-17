//! The game libraries' routes (ADR 26): read only.

use crate::auth::Caller;
use crate::{lang_from, Shared};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::{Extension, Json};
use paapeos_app::screens::games::games as games_screen;
use paapeos_core::games::GamesView;
use paapeos_core::presentation::ui::Screen;

/// `GET /api/v1/games`.
pub(crate) async fn games(State(state): State<Shared>) -> Json<GamesView> {
    Json(state.service.game_libraries().await)
}

/// `GET /api/v1/games/ui`.
pub(crate) async fn games_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Json<Screen> {
    let lang = lang_from(&headers, state.server.default_lang);
    let texts = state.texts(lang, caller.principal.as_ref());
    Json(games_screen(&texts, &state.service.game_libraries().await))
}
