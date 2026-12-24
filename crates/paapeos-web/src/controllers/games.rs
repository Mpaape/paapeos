//! The game libraries' routes (ADR 26, ADR 50), and the consoles behind a
//! video converter (ADR 61): read only. The use case
//! decides who among the household sees them (ADR 31).

use crate::auth::{Caller, Via};
use crate::controllers::studio::image_response;
use crate::{lang_from, Shared};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::Engine as _;
use paapeos_app::screens::games::{games as games_screen, games_library};
use paapeos_core::games::{GameQuery, SentReply};
use paapeos_core::ports::ProviderError;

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
    let all = futures::future::join4(
        state.service.game_libraries_for(&asker),
        state.service.games_and_computers_for(&asker, lang),
        state.service.converters_for(&asker),
        state.service.sends_games(&asker, caller.session.as_deref()),
    )
    .await;
    match all {
        (Some(view), Some((play, computers)), Some(consoles), sends) => Json(games_screen(
            &texts, &view, &play, &computers, &consoles, sends,
        ))
        .into_response(),
        _ => not_shown(),
    }
}

/// `GET /api/v1/games/consoles`. Choosing one is the catalog's
/// `consoles_select`, so there is no route of its own.
pub(crate) async fn consoles(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    match state.service.converters_for(&caller.asker()).await {
        Some(view) => Json(view).into_response(),
        None => not_shown(),
    }
}

/// A query the use case refuses: a text it does not take.
fn refused(why: &str) -> Response {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(serde_json::json!({ "error": why })),
    )
        .into_response()
}

/// `GET /api/v1/games/library`.
pub(crate) async fn library(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<GameQuery>,
) -> Response {
    match state.service.browse_games_for(&caller.asker(), query).await {
        Some(Ok(view)) => Json(view).into_response(),
        Some(Err(why)) => refused(why),
        None => not_shown(),
    }
}

/// `GET /api/v1/games/library/ui`.
pub(crate) async fn library_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(query): Query<GameQuery>,
) -> Response {
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    let (found, sends) = futures::future::join(
        state.service.browse_games_for(&asker, query.clone()),
        state.service.sends_games(&asker, caller.session.as_deref()),
    )
    .await;
    match found {
        Some(Ok(view)) => Json(games_library(&texts, &view, &query, sends)).into_response(),
        Some(Err(why)) => refused(why),
        None => not_shown(),
    }
}

/// `GET /api/v1/games/televisions`: where the caller may send a game.
/// Sending one is the catalog's `games_send`, so there is no route of its own.
pub(crate) async fn televisions(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    let from = caller.session.as_deref();
    Json(state.service.televisions_for(&caller.asker(), from).await).into_response()
}

/// The session of the program that asks with its own credential, which is
/// how a television is told from another; else why there is nothing for it.
fn television(caller: &Caller) -> Result<&str, Box<Response>> {
    caller
        .session
        .as_deref()
        .filter(|_| caller.via == Via::Token)
        .ok_or_else(|| {
            let why = "only a television that signed in on its own is sent games";
            let body = Json(serde_json::json!({ "error": why }));
            Box::new((StatusCode::FORBIDDEN, body).into_response())
        })
}

/// `GET /api/v1/games/sent`: what waits for an answer on the television that
/// asks. Asking is also how the server learns that it is one.
pub(crate) async fn sent(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    let session = match television(&caller) {
        Ok(session) => session,
        Err(refused) => return *refused,
    };
    match state.service.sent_to(&caller.asker(), session).await {
        Ok(Some(view)) => Json(view).into_response(),
        Ok(None) => not_shown(),
        Err(why) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "error": why })),
        )
            .into_response(),
    }
}

/// `POST /api/v1/games/sent/{id}`: what somebody at that television chose,
/// and then whether it opened.
pub(crate) async fn sent_answer(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
    Json(reply): Json<SentReply>,
) -> Response {
    let session = match television(&caller) {
        Ok(session) => session,
        Err(refused) => return *refused,
    };
    let taken = state
        .service
        .sent_answered(&caller.asker(), session, &id, reply.answer)
        .await;
    if taken {
        return StatusCode::NO_CONTENT.into_response();
    }
    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({ "error": "that game no longer waits for an answer here" })),
    )
        .into_response()
}

/// The most covers one request answers.
const COVERS: usize = 24;

/// Which covers are asked for, as numbers separated by commas.
#[derive(serde::Deserialize)]
pub(crate) struct Asked {
    ids: String,
}

/// `GET /api/v1/games/{service}/covers`: several covers as text, for a client
/// that cannot point an image at the server (a television). A game with no
/// cover is named in `missing`; one whose cover could not be read is in
/// neither list, to be asked again.
pub(crate) async fn covers(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(service): Path<String>,
    Query(asked): Query<Asked>,
) -> Response {
    let ids: Result<Vec<u64>, _> = asked
        .ids
        .split(',')
        .filter(|id| !id.is_empty())
        .map(str::parse::<u64>)
        .collect();
    let ids = match ids {
        Ok(ids) if ids.len() <= COVERS => ids,
        _ => return refused("ids takes at most 24 numbers separated by commas"),
    };
    let asker = caller.asker();
    let mut pictures = Vec::new();
    let mut missing = Vec::new();
    // A few at a time: the library is one small server.
    for group in ids.chunks(6) {
        let reads = group
            .iter()
            .map(|id| state.service.game_cover_for(&asker, &service, *id));
        for (id, read) in group.iter().zip(futures::future::join_all(reads).await) {
            match read {
                Some(Ok(cover)) => {
                    let data = base64::engine::general_purpose::STANDARD.encode(cover.bytes);
                    pictures.push(serde_json::json!({
                        "item": id.to_string(), "type": cover.content_type, "data": data
                    }));
                }
                Some(Err(ProviderError::NotFound(_))) => missing.push(id.to_string()),
                Some(Err(_)) => {}
                None => return not_shown(),
            }
        }
    }
    Json(serde_json::json!({ "pictures": pictures, "missing": missing })).into_response()
}

/// `GET /api/v1/games/{service}/{id}/cover`: a picture the library holds,
/// private to the browser that asked and never usable by another site.
pub(crate) async fn cover(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path((service, id)): Path<(String, u64)>,
) -> Response {
    let (status, why) = match state
        .service
        .game_cover_for(&caller.asker(), &service, id)
        .await
    {
        Some(Ok(cover)) => return image_response(cover.content_type, cover.bytes),
        Some(Err(ProviderError::NotFound(why))) => (StatusCode::NOT_FOUND, why),
        Some(Err(failure)) => (StatusCode::BAD_GATEWAY, failure.to_string()),
        None => return not_shown(),
    };
    (status, Json(serde_json::json!({ "error": why }))).into_response()
}
