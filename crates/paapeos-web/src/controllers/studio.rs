//! The Studio's routes (ADR 29). Each passes on who is asking; the use
//! cases decide what they may see or do.

use crate::auth::Caller;
use crate::{lang_from, Shared};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::screens::studio as screens;
use paapeos_app::studio::photos::PhotoError;
use paapeos_app::studio::{StudioError, StudioErrorKind};
use paapeos_core::model::Principal;
use paapeos_core::presentation::ui::Screen;
use paapeos_core::studio::games::{BuildRequest, GamesView};
use paapeos_core::studio::images::{GenerateRequest, ImagesView};
use paapeos_core::studio::photos::PhotosView;
use paapeos_core::studio::videos::VideoRequest;
use paapeos_core::studio::VideosView;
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
        Ok(thumbnail) => image_response(thumbnail.content_type, thumbnail.bytes),
        Err(PhotoError::NotFound) => {
            error(StatusCode::NOT_FOUND, &PhotoError::NotFound.to_string())
        }
        Err(PhotoError::Invalid(why)) => error(StatusCode::UNPROCESSABLE_ENTITY, &why),
        Err(PhotoError::Failed(failure)) => error(StatusCode::BAD_GATEWAY, &failure.to_string()),
    }
}

// ------------------------------------------------------------------ images

fn studio_failure(error: &StudioError) -> Response {
    let status = match error.kind {
        StudioErrorKind::Forbidden => StatusCode::FORBIDDEN,
        StudioErrorKind::NotFound => StatusCode::NOT_FOUND,
        StudioErrorKind::Invalid => StatusCode::UNPROCESSABLE_ENTITY,
        StudioErrorKind::NotConfigured => StatusCode::CONFLICT,
        StudioErrorKind::TooMany => StatusCode::TOO_MANY_REQUESTS,
        StudioErrorKind::Failed => StatusCode::BAD_GATEWAY,
        StudioErrorKind::NotAudited => StatusCode::SERVICE_UNAVAILABLE,
    };
    (
        status,
        Json(serde_json::json!({ "error": error.message, "kind": error.kind })),
    )
        .into_response()
}

/// `GET /api/v1/studio/images`: the workflows, the generators, their jobs.
pub(crate) async fn images(State(state): State<Shared>) -> Json<ImagesView> {
    Json(state.service.images().await)
}

/// `GET /api/v1/studio/images/ui`.
pub(crate) async fn images_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Json<Screen> {
    let lang = lang_from(&headers, state.server.default_lang);
    let texts = state.texts(lang, caller.principal.as_ref());
    Json(screens::images(&texts, &state.service.images().await))
}

/// `POST /api/v1/studio/images`: an operator runs a workflow.
pub(crate) async fn generate(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let actor = match crate::controllers::pool::person(&caller, &headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let request: GenerateRequest = match paapeos_core::strict::json(&body) {
        Ok(request) => request,
        Err(why) => {
            return error(
                StatusCode::BAD_REQUEST,
                &format!("the body is not what this route takes: {why}"),
            )
        }
    };
    match state.service.generate_image(&actor, &request).await {
        Ok(generated) => (StatusCode::ACCEPTED, Json(generated)).into_response(),
        Err(why) => studio_failure(&why),
    }
}

/// `GET /api/v1/studio/images/{service}/{job}`: one job.
pub(crate) async fn image_job(
    State(state): State<Shared>,
    Path((service, job)): Path<(String, String)>,
) -> Response {
    match state.service.image_job(&service, &job).await {
        Ok(job) => Json(job).into_response(),
        Err(why) => studio_failure(&why),
    }
}

/// `GET /api/v1/studio/images/{service}/{job}/{index}`: one image a job
/// made, as its own result names it.
pub(crate) async fn image_result(
    State(state): State<Shared>,
    Path((service, job, index)): Path<(String, String, u32)>,
) -> Response {
    match state.service.image_result(&service, &job, index).await {
        Ok(image) => image_response(image.content_type, image.bytes),
        Err(why) => studio_failure(&why),
    }
}

/// An image the server passes on: its own media type, never sniffed, never
/// embedded by another site.
fn image_response(content_type: String, bytes: Vec<u8>) -> Response {
    let content_type = HeaderValue::from_str(&content_type)
        .unwrap_or(HeaderValue::from_static("application/octet-stream"));
    let mut response = bytes.into_response();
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

// ------------------------------------------------------------------ videos

/// `GET /api/v1/studio/videos`: the presets and the newest jobs.
pub(crate) async fn videos(State(state): State<Shared>) -> Json<VideosView> {
    Json(state.service.videos().await)
}

/// `GET /api/v1/studio/videos/ui`.
pub(crate) async fn videos_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Json<Screen> {
    let lang = lang_from(&headers, state.server.default_lang);
    let texts = state.texts(lang, caller.principal.as_ref());
    Json(screens::videos(&texts, &state.service.videos().await))
}

/// `POST /api/v1/studio/videos`: an operator applies a preset to a source.
pub(crate) async fn submit_video(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let actor = match crate::controllers::pool::person(&caller, &headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let request: VideoRequest = match paapeos_core::strict::json(&body) {
        Ok(request) => request,
        Err(why) => {
            return error(
                StatusCode::BAD_REQUEST,
                &format!("the body is not what this route takes: {why}"),
            )
        }
    };
    match state.service.submit_video(&actor, &request).await {
        Ok(submitted) => (StatusCode::CREATED, Json(submitted)).into_response(),
        Err(why) => studio_failure(&why),
    }
}

// ------------------------------------------------------------------- games

/// `GET /api/v1/studio/games`: the projects and their builds.
pub(crate) async fn games(State(state): State<Shared>) -> Json<GamesView> {
    Json(state.service.games().await)
}

/// `GET /api/v1/studio/games/ui`.
pub(crate) async fn games_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Json<Screen> {
    let lang = lang_from(&headers, state.server.default_lang);
    let texts = state.texts(lang, caller.principal.as_ref());
    Json(screens::games(&texts, &state.service.games().await))
}

/// `POST /api/v1/studio/games/{project}/builds`: an operator builds a
/// project at a commit.
pub(crate) async fn build_game(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(project): Path<String>,
    body: Bytes,
) -> Response {
    let actor = match crate::controllers::pool::person(&caller, &headers) {
        Ok(actor) => actor,
        Err(response) => return response,
    };
    let request: BuildRequest = match paapeos_core::strict::json(&body) {
        Ok(request) => request,
        Err(why) => {
            return error(
                StatusCode::BAD_REQUEST,
                &format!("the body is not what this route takes: {why}"),
            )
        }
    };
    match state.service.build_game(&actor, &project, &request).await {
        Ok(submitted) => (StatusCode::CREATED, Json(submitted)).into_response(),
        Err(why) => studio_failure(&why),
    }
}
