//! What comes with writing files (ADR 93): the parts of an upload, as raw
//! bytes, and the reads the actions of the catalog go with (the trash, the
//! uploads that wait, the recent files) and the small pictures. The other
//! changes are actions (`POST /api/v1/actions/files_...`).

use crate::auth::Caller;
use crate::controllers::apps::Sending;
use crate::controllers::catalog::person;
use crate::controllers::files::refusal;
use crate::Shared;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};

fn told<T: Serialize>(answer: Result<T, paapeos_core::files::FilesRefusal>) -> Response {
    match answer {
        Ok(answer) => Json(answer).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `?offset=&limit=` of a list.
#[derive(Deserialize)]
pub(crate) struct PageQuery {
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    limit: Option<usize>,
}

/// `GET /api/v1/files/recent?limit=`.
pub(crate) async fn recent(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<PageQuery>,
) -> Response {
    let asker = caller.asker();
    told(state.service.file_recent(&asker, query.limit).await)
}

/// `GET /api/v1/files/{source}/trash?offset=&limit=`.
pub(crate) async fn trash(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(source): Path<String>,
    Query(query): Query<PageQuery>,
) -> Response {
    let asker = caller.asker();
    told(
        state
            .service
            .file_trash_list(&asker, &source, query.offset, query.limit)
            .await,
    )
}

/// `GET /api/v1/files/{source}/uploads`.
pub(crate) async fn uploads(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(source): Path<String>,
) -> Response {
    told(state.service.file_uploads(&caller.asker(), &source).await)
}

/// `GET /api/v1/files/{source}/uploads/{upload}`.
pub(crate) async fn upload(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path((source, upload)): Path<(String, String)>,
) -> Response {
    let asker = caller.asker();
    told(state.service.file_upload(&asker, &source, &upload).await)
}

/// `?offset=` of a part.
#[derive(Deserialize)]
pub(crate) struct PartQuery {
    offset: u64,
}

/// `PUT /api/v1/files/{source}/uploads/{upload}?offset=`: the raw body is
/// the part, written as it comes.
pub(crate) async fn upload_part(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path((source, upload)): Path<(String, String)>,
    Query(query): Query<PartQuery>,
    body: Body,
) -> Response {
    if let Err(response) = person(&caller, &headers) {
        return response;
    }
    let mut part = Sending(body.into_data_stream());
    let sent = state
        .service
        .file_upload_part(&caller.asker(), &source, &upload, query.offset, &mut part)
        .await;
    if sent.is_err() {
        // A device cut while it sends seldom reads the answer.
        part.read_off().await;
    }
    told(sent)
}

/// `?path=&size=` of a small picture.
#[derive(Deserialize)]
pub(crate) struct ThumbQuery {
    #[serde(default)]
    path: String,
    #[serde(default)]
    size: Option<u32>,
}

/// `GET /api/v1/files/{source}/thumb?path=&size=`: a picture made here, so
/// nothing of the file's own bytes is in it.
pub(crate) async fn thumb(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(source): Path<String>,
    Query(query): Query<ThumbQuery>,
) -> Response {
    let made = state
        .service
        .file_thumb(&caller.asker(), &source, &query.path, query.size)
        .await;
    let thumb = match made {
        Ok(thumb) => thumb,
        Err(refused) => return refusal(refused),
    };
    let tag = format!("\"{}\"", thumb.version);
    let known = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == tag);
    let mut response = if known {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        thumb.bytes.to_vec().into_response()
    };
    let out = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_TYPE, thumb.content_type),
        // Kept by the one browser, which asks whether it changed.
        (header::CACHE_CONTROL, "private, no-cache"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; sandbox",
        ),
        (
            HeaderName::from_static("cross-origin-resource-policy"),
            "same-origin",
        ),
    ] {
        out.insert(name, HeaderValue::from_static(value));
    }
    if let Ok(tag) = HeaderValue::from_str(&tag) {
        out.insert(header::ETAG, tag);
    }
    response
}
