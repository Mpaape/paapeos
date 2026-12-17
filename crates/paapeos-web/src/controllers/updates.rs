//! Updates' routes (ADR 34): what is installed, newer and vulnerable, and
//! the runs that changed it. Reads only: every action goes through the
//! action catalog (`POST /api/v1/actions/updates_*`), audited.
//!
//! A refusal is `{"error", "kind", "message"}`: `404` updates are off or
//! no such item, `503` the state store failed.

use crate::auth::Caller;
use crate::{lang_from, Shared};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_core::updates::view::{Refusal, RefusalKind};
use paapeos_core::updates::ItemRef;
use serde::Deserialize;

fn refusal(refused: Refusal) -> Response {
    let status = match refused.kind {
        RefusalKind::Disabled | RefusalKind::NotFound => StatusCode::NOT_FOUND,
        RefusalKind::Forbidden => StatusCode::FORBIDDEN,
        RefusalKind::Invalid => StatusCode::BAD_REQUEST,
        RefusalKind::TooMany => StatusCode::TOO_MANY_REQUESTS,
        RefusalKind::Conflict | RefusalKind::ReadOnly => StatusCode::CONFLICT,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    (status, Json(refused)).into_response()
}

/// `GET /api/v1/updates`: where updates stand, with the last scan.
pub(crate) async fn overview(State(state): State<Shared>) -> Response {
    match state.service.updates_overview().await {
        Ok(overview) => Json(overview).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `GET /api/v1/updates/ui`: the same as a screen.
pub(crate) async fn ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let lang = lang_from(&headers, state.server.default_lang);
    let texts = state.texts(lang, caller.principal.as_ref());
    Json(state.service.updates_screen(&texts).await).into_response()
}

/// The query of the runs.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunsQuery {
    item: Option<String>,
    limit: Option<usize>,
}

/// `GET /api/v1/updates/runs`: the runs, newest first, of one item or all.
pub(crate) async fn runs(State(state): State<Shared>, Query(query): Query<RunsQuery>) -> Response {
    // Off, there is no run: an empty list, as every list of a module that
    // is off.
    let Some(updates) = state.service.updates() else {
        return Json(Vec::<paapeos_core::updates::run::Run>::new()).into_response();
    };
    let item = match query.item.as_deref().map(str::parse::<ItemRef>) {
        Some(Ok(item)) => Some(item),
        Some(Err(error)) => return refusal(Refusal::new(RefusalKind::Invalid, error.to_string())),
        None => None,
    };
    match updates
        .runs(item.as_ref(), query.limit.unwrap_or(50).clamp(1, 500))
        .await
    {
        Ok(runs) => Json(runs).into_response(),
        Err(refused) => refusal(refused),
    }
}
