//! The projects' routes (ADR 37): read only. The use case decides who
//! among the household sees them (ADR 31).

use crate::auth::Caller;
use crate::{lang_from, Shared};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::screens::projects::projects as projects_screen;

/// Who is not shown the projects, or asks for one that is not there: as
/// for a section they do not see (ADR 22), nothing says what there is.
fn not_shown() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({
            "error": "there is no such project here for you: GET /api/v1/projects lists the ones there are, and whoever runs paapeOS opens the projects section to members"
        })),
    )
        .into_response()
}

/// `GET /api/v1/projects`.
pub(crate) async fn projects(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    match state.service.projects_for(&caller.asker()).await {
        Some(view) => Json(view).into_response(),
        None => not_shown(),
    }
}

/// `GET /api/v1/projects/ui`.
pub(crate) async fn projects_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    match state.service.projects_for(&asker).await {
        Some(view) => Json(projects_screen(&texts, &view)).into_response(),
        None => not_shown(),
    }
}

/// `GET /api/v1/projects/{service}/{owner}/{name}`.
pub(crate) async fn project(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path((service, owner, name)): Path<(String, String, String)>,
) -> Response {
    let id = format!("{service}/{owner}/{name}");
    match state.service.project_for(&caller.asker(), &id).await {
        Some(entry) => Json(entry).into_response(),
        None => not_shown(),
    }
}
