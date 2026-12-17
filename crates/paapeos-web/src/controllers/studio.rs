//! The Studio's routes (ADR 29). Each passes on who is asking; the use
//! cases decide what they may see or do.

use crate::auth::Caller;
use crate::{lang_from, Shared};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::screens::studio as screens;
use paapeos_app::studio::photos::PhotoError;
use paapeos_core::model::Principal;
use paapeos_core::presentation::ui::Screen;
use paapeos_core::studio::photos::PhotosView;
use serde::Deserialize;

/// The caller as a person, when they are one: what the Studio's private
/// parts are read for.
fn reader(caller: &Caller) -> Option<&Principal> {
    caller.principal.as_ref().filter(|_| caller.is_person())
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

/// `GET /api/v1/studio/ui`: the Studio, one main thing first.
pub(crate) async fn studio_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Json<Screen> {
    let lang = lang_from(&headers, state.server.default_lang);
    let texts = state.texts(lang, caller.principal.as_ref());
    Json(state.service.studio_screen(&texts, reader(&caller)).await)
}

/// `GET /api/v1/studio/photos`: the caller's own libraries.
pub(crate) async fn photos(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Json<PhotosView> {
    Json(state.service.photos(reader(&caller)).await)
}

/// `GET /api/v1/studio/photos/ui`.
pub(crate) async fn photos_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Json<Screen> {
    let lang = lang_from(&headers, state.server.default_lang);
    let texts = state.texts(lang, caller.principal.as_ref());
    let view = state.service.photos(reader(&caller)).await;
    Json(screens::photos(&texts, &view))
}

/// The query of a photo search.
#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    /// What to look for; nothing is searched without it.
    #[serde(default)]
    q: String,
    /// `ui` for a screen of blocks instead of the data.
    #[serde(default)]
    view: Option<String>,
}

/// `GET /api/v1/studio/photos/search?q=`: what the caller's own libraries
/// find; `&view=ui` for a screen.
pub(crate) async fn photo_search(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(query): Query<SearchQuery>,
) -> Response {
    if query.q.is_empty() {
        // Nothing asked, nothing found.
        return Json(paapeos_core::studio::photos::PhotoSearch::default()).into_response();
    }
    match state.service.photo_search(reader(&caller), &query.q).await {
        Ok(found) if query.view.as_deref() == Some("ui") => {
            let lang = lang_from(&headers, state.server.default_lang);
            let texts = state.texts(lang, caller.principal.as_ref());
            Json(screens::photo_search(&texts, &found)).into_response()
        }
        Ok(found) => Json(found).into_response(),
        Err(why) => error(StatusCode::UNPROCESSABLE_ENTITY, &why.to_string()),
    }
}

/// `GET /api/v1/studio/photos/{service}/{id}/thumbnail`: a small image of
/// one of the caller's own items. Kept private to the browser that asked,
/// and never usable by another site.
pub(crate) async fn photo_thumbnail(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path((service, id)): Path<(String, String)>,
) -> Response {
    match state
        .service
        .photo_thumbnail(reader(&caller), &service, &id)
        .await
    {
        Ok(thumbnail) => {
            let content_type = HeaderValue::from_str(&thumbnail.content_type)
                .unwrap_or(HeaderValue::from_static("application/octet-stream"));
            let mut response = thumbnail.bytes.into_response();
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, content_type);
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=300"),
            );
            headers.insert(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            headers.insert(
                "cross-origin-resource-policy",
                HeaderValue::from_static("same-origin"),
            );
            response
        }
        Err(PhotoError::NotFound) => {
            error(StatusCode::NOT_FOUND, &PhotoError::NotFound.to_string())
        }
        Err(PhotoError::Invalid(why)) => error(StatusCode::UNPROCESSABLE_ENTITY, &why),
        Err(PhotoError::Failed(failure)) => error(StatusCode::BAD_GATEWAY, &failure.to_string()),
    }
}
