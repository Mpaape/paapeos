//! The richer catalogue a television draws: the home screen, the titles of a
//! library, one title, and its pictures, served by paapeOS so that no client
//! learns where the media server is or holds its token.

use super::media_catalog::{failure, refused};
use super::studio::image_response;
use crate::auth::Caller;
use crate::Shared;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::Engine;
use paapeos_core::media_catalog::{Picture, PictureKind};
use paapeos_core::ports::ProviderResult;
use serde::Deserialize;
use serde_json::json;

/// How long a client may keep a picture: a day, and only for itself.
const PICTURE_KEPT: &str = "private, max-age=86400";

pub(crate) async fn home(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    match state.service.media_home(&caller.asker()).await {
        Ok(home) => Json(home).into_response(),
        Err(error) => refused(error),
    }
}

#[derive(Deserialize)]
pub(crate) struct Paging {
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
}

pub(crate) async fn titles(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path((source, library)): Path<(String, String)>,
    Query(paging): Query<Paging>,
) -> Response {
    match state
        .service
        .media_titles(
            &caller.asker(),
            &source,
            &library,
            paging.offset,
            paging.limit.unwrap_or(30),
        )
        .await
    {
        Ok(page) => Json(page).into_response(),
        Err(error) => refused(error),
    }
}

pub(crate) async fn title(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path((source, item)): Path<(String, String)>,
) -> Response {
    match state
        .service
        .media_title(&caller.asker(), &source, &item)
        .await
    {
        Ok(detail) => Json(detail).into_response(),
        Err(error) => refused(error),
    }
}

#[derive(Deserialize)]
pub(crate) struct OfPicture {
    kind: String,
    width: u32,
}

fn picture_kind(word: &str) -> Option<PictureKind> {
    match word {
        "poster" => Some(PictureKind::Poster),
        "backdrop" => Some(PictureKind::Backdrop),
        "still" => Some(PictureKind::Still),
        _ => None,
    }
}

fn unknown_kind() -> Response {
    failure(
        StatusCode::UNPROCESSABLE_ENTITY,
        "kind is poster, backdrop or still",
    )
}

pub(crate) async fn picture(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path((source, item)): Path<(String, String)>,
    Query(asked): Query<OfPicture>,
) -> Response {
    let Some(kind) = picture_kind(&asked.kind) else {
        return unknown_kind();
    };
    let asker = caller.asker();
    let read = state
        .service
        .media_picture(&asker, &source, &item, kind, asked.width);
    served(read.await)
}

/// A picture of a title the house does not have, as the request manager
/// serves it.
pub(crate) async fn wanted(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path((source, item)): Path<(String, String)>,
    Query(asked): Query<OfPicture>,
) -> Response {
    let Some(kind) = picture_kind(&asked.kind) else {
        return unknown_kind();
    };
    let asker = caller.asker();
    let read = state
        .service
        .wanted_picture(&asker, &source, &item, kind, asked.width);
    served(read.await)
}

fn served(read: ProviderResult<Picture>) -> Response {
    match read {
        Ok(picture) => {
            let mut response = image_response(picture.content_type, picture.bytes);
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static(PICTURE_KEPT),
            );
            response
        }
        Err(error) => refused(error),
    }
}

#[derive(Deserialize)]
pub(crate) struct Group {
    kind: String,
    width: u32,
    items: String,
}

pub(crate) async fn pictures(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(source): Path<String>,
    Query(group): Query<Group>,
) -> Response {
    let Some(kind) = picture_kind(&group.kind) else {
        return unknown_kind();
    };
    let items: Vec<String> = group
        .items
        .split(',')
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect();
    match state
        .service
        .media_pictures(&caller.asker(), &source, &items, kind, group.width)
        .await
    {
        Ok(answer) => {
            let pictures: Vec<_> = answer
                .pictures
                .into_iter()
                .map(|(item, picture)| {
                    let data = base64::engine::general_purpose::STANDARD.encode(picture.bytes);
                    json!({"item": item, "type": picture.content_type, "data": data})
                })
                .collect();
            Json(json!({"pictures": pictures, "missing": answer.missing})).into_response()
        }
        Err(error) => refused(error),
    }
}

#[cfg(test)]
#[path = "media_titles_tests.rs"]
mod tests;
