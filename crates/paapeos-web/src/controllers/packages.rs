//! The routes of packages and images (ADR 91): read only. The service of the
//! caller holds only the repositories they may read (ADR 49).

use crate::auth::Caller;
use crate::{lang_from, Shared};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};

fn not_there() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({
            "error": "there is no such repository or package here: GET /api/v1/packages lists the ones there are"
        })),
    )
        .into_response()
}

/// `GET /api/v1/packages`.
pub(crate) async fn packages(State(state): State<Shared>) -> Response {
    Json(state.service.packages().await).into_response()
}

/// `GET /api/v1/packages/ui`.
pub(crate) async fn packages_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    let view = state.service.packages().await;
    Json(paapeos_app::screens::packages::packages(&texts, &view)).into_response()
}

/// `GET /api/v1/packages/repositories/{repository}`.
pub(crate) async fn repository(
    State(state): State<Shared>,
    Path(repository): Path<String>,
) -> Response {
    match state.service.package_repository(&repository).await {
        Some(held) => Json(held).into_response(),
        None => not_there(),
    }
}

/// The thing the lines name, `kind:name`.
#[derive(serde::Deserialize)]
pub(crate) struct WaysQuery {
    pub(crate) package: Option<String>,
}

/// `GET /api/v1/packages/repositories/{repository}/ways?package=`.
pub(crate) async fn ways(
    State(state): State<Shared>,
    Path(repository): Path<String>,
    Query(query): Query<WaysQuery>,
) -> Response {
    let package = query.package.as_deref();
    match state.service.package_ways(&repository, package).await {
        Some(ways) => Json(ways).into_response(),
        None => not_there(),
    }
}
