//! Study's routes (ADR 26). Every route needs a person's token or session
//! in every mode and reaches only that person's decks; the use case
//! decides.
//!
//! A refusal is `{"error": true, "kind", "message"}`: `401` anonymous,
//! `404` not one of the caller's decks or cards, `400` invalid, `409`
//! full, `503` the store failed.

use crate::auth::Caller;
use crate::controllers::pool::person;
use crate::{lang_from, Shared};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::screens::study as screens;
use paapeos_core::study::{
    CardId, DeckId, NewCard, NewDeck, ReviewRequest, StudyRefusal, StudyRefusalKind, UpdateCard,
};
use serde::de::DeserializeOwned;
use serde::Serialize;

fn refusal(refused: StudyRefusal) -> Response {
    let status = match refused.kind {
        StudyRefusalKind::Anonymous => StatusCode::UNAUTHORIZED,
        StudyRefusalKind::NotFound => StatusCode::NOT_FOUND,
        StudyRefusalKind::Full => StatusCode::CONFLICT,
        StudyRefusalKind::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::BAD_REQUEST,
    };
    (status, Json(refused)).into_response()
}

fn answer<T: Serialize>(result: Result<T, StudyRefusal>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(refused) => refusal(refused),
    }
}

fn body<T: DeserializeOwned>(bytes: &Bytes) -> Result<T, Response> {
    serde_json::from_slice(bytes).map_err(|error| {
        refusal(StudyRefusal::new(
            StudyRefusalKind::Invalid,
            format!("the body is not what this route takes: {error}"),
        ))
    })
}

/// `GET /api/v1/study`.
pub(crate) async fn study(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    answer(state.service.study(&caller.asker()).await)
}

/// `GET /api/v1/study/ui`.
pub(crate) async fn study_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    let view = state.service.study(&asker).await;
    Json(screens::study(&texts, &view)).into_response()
}

/// `POST /api/v1/study/decks`.
pub(crate) async fn create_deck(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    if let Err(response) = person(&caller, &headers) {
        return response;
    }
    let request: NewDeck = match body(&bytes) {
        Ok(request) => request,
        Err(response) => return response,
    };
    match state
        .service
        .create_deck(&caller.asker(), &request.name)
        .await
    {
        Ok(deck) => (StatusCode::CREATED, Json(deck)).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `DELETE /api/v1/study/decks/{id}`.
pub(crate) async fn delete_deck(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<u64>,
) -> Response {
    if let Err(response) = person(&caller, &headers) {
        return response;
    }
    match state.service.delete_deck(&caller.asker(), DeckId(id)).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `GET /api/v1/study/decks/{id}/cards`.
pub(crate) async fn cards(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
) -> Response {
    answer(state.service.deck_cards(&caller.asker(), DeckId(id)).await)
}

/// `POST /api/v1/study/decks/{id}/cards`.
pub(crate) async fn add_card(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<u64>,
    bytes: Bytes,
) -> Response {
    if let Err(response) = person(&caller, &headers) {
        return response;
    }
    let request: NewCard = match body(&bytes) {
        Ok(request) => request,
        Err(response) => return response,
    };
    match state
        .service
        .add_card(&caller.asker(), DeckId(id), &request.front, &request.back)
        .await
    {
        Ok(card) => (StatusCode::CREATED, Json(card)).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `GET /api/v1/study/decks/{id}/due`.
pub(crate) async fn due(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<u64>,
) -> Response {
    answer(state.service.due_cards(&caller.asker(), DeckId(id)).await)
}

/// `GET /api/v1/study/decks/{id}/due/ui`.
pub(crate) async fn due_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<u64>,
) -> Response {
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    let view = state.service.study(&asker).await;
    let name = view
        .ok()
        .and_then(|view| {
            view.decks
                .into_iter()
                .find(|summary| summary.deck.id == DeckId(id))
                .map(|summary| summary.deck.name)
        })
        .unwrap_or_default();
    match state.service.due_cards(&caller.asker(), DeckId(id)).await {
        Ok(cards) => Json(screens::due(&texts, &name, &cards)).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `PUT /api/v1/study/cards/{id}`.
pub(crate) async fn update_card(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<u64>,
    bytes: Bytes,
) -> Response {
    if let Err(response) = person(&caller, &headers) {
        return response;
    }
    let request: UpdateCard = match body(&bytes) {
        Ok(request) => request,
        Err(response) => return response,
    };
    answer(
        state
            .service
            .update_card(&caller.asker(), CardId(id), &request.front, &request.back)
            .await,
    )
}

/// `POST /api/v1/study/cards/{id}/review`.
pub(crate) async fn review(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<u64>,
    bytes: Bytes,
) -> Response {
    if let Err(response) = person(&caller, &headers) {
        return response;
    }
    let request: ReviewRequest = match body(&bytes) {
        Ok(request) => request,
        Err(response) => return response,
    };
    answer(
        state
            .service
            .review_card(&caller.asker(), CardId(id), request.grade)
            .await,
    )
}

/// `DELETE /api/v1/study/cards/{id}`.
pub(crate) async fn delete_card(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<u64>,
) -> Response {
    if let Err(response) = person(&caller, &headers) {
        return response;
    }
    match state.service.delete_card(&caller.asker(), CardId(id)).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => refusal(refused),
    }
}
