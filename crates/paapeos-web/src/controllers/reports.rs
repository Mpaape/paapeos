//! The reports of failures (ADR 60): taken from whoever signed in, read and
//! marked solved by operators. Nothing here sends anything anywhere.

use super::media_requests::{error, too_many};
use super::pool::person;
use crate::auth::Caller;
use crate::Shared;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::reports::ReportError;
use paapeos_core::failure::Report;
use serde_json::json;

const NO_STORE: [(header::HeaderName, &str); 1] = [(header::CACHE_CONTROL, "no-store")];

fn refused(why: &ReportError) -> Response {
    let status = match why {
        ReportError::Forbidden => StatusCode::FORBIDDEN,
        ReportError::Invalid(_) => StatusCode::UNPROCESSABLE_ENTITY,
        ReportError::NotFound => StatusCode::NOT_FOUND,
        ReportError::TooMany { retry_after } => return too_many(*retry_after),
        ReportError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
    };
    error(status, &why.to_string())
}

/// `POST /api/v1/reports`: `201` with the report's id and key. The notice to
/// the operators is in the server's language, not the sender's.
pub(crate) async fn report(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Json(report): Json<Report>,
) -> Response {
    if let Err(response) = person(&caller, &headers) {
        return response;
    }
    let asker = caller.asker();
    let tx = state.texts_as(state.server.default_lang, &asker);
    match state.service.report(&tx, report).await {
        Ok(received) => (StatusCode::CREATED, Json(received)).into_response(),
        Err(why) => refused(&why),
    }
}

/// `GET /api/v1/reports`.
pub(crate) async fn reports(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    let asker = caller.asker();
    let tx = state.texts_as(state.server.default_lang, &asker);
    match state.service.reports(&tx).await {
        Ok(groups) => (NO_STORE, Json(json!({ "groups": groups }))).into_response(),
        Err(why) => refused(&why),
    }
}

/// `POST /api/v1/reports/{key}/solved`.
pub(crate) async fn solve(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Response {
    let who = match person(&caller, &headers) {
        Ok(who) => who,
        Err(response) => return response,
    };
    match state.service.solve_report(&who, &key).await {
        Ok(()) => Json(json!({ "key": key, "solved": true })).into_response(),
        Err(why) => refused(&why),
    }
}
