//! Read a media catalogue and give a native decoder a scoped stream.

use super::files::{wanted, Wanted};
use crate::auth::{Caller, Via};
use crate::media_playback::{Given, Playing, Ticket, COOKIE, LIFETIME};
use crate::{cookie_value, Shared};
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_core::media_catalog::MEDIA_CHUNK_MAX;
use paapeos_core::model::time;
use paapeos_core::ports::ProviderError;
use serde::Deserialize;
use serde_json::json;

pub(crate) fn failure(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"error": message}))).into_response()
}

pub(super) fn refused(error: ProviderError) -> Response {
    let status = match error {
        ProviderError::Unauthorized(_) => StatusCode::FORBIDDEN,
        ProviderError::NotFound(_) => StatusCode::NOT_FOUND,
        ProviderError::Unsupported(_) => StatusCode::UNPROCESSABLE_ENTITY,
        _ => StatusCode::BAD_GATEWAY,
    };
    failure(status, &error.to_string())
}

pub(crate) async fn catalog(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    match state.service.media_catalog(&caller.asker()).await {
        Ok(catalog) => Json(catalog).into_response(),
        Err(error) => refused(error),
    }
}

#[derive(Deserialize)]
pub(crate) struct Paging {
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
}

pub(crate) async fn items(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path((source, library)): Path<(String, String)>,
    Query(paging): Query<Paging>,
) -> Response {
    match state
        .service
        .media_catalog_items(
            &caller.asker(),
            &source,
            &library,
            paging.offset,
            paging.limit.unwrap_or(30),
        )
        .await
    {
        Ok(items) => Json(items).into_response(),
        Err(error) => refused(error),
    }
}

#[derive(Deserialize)]
pub(crate) struct Selection {
    library: String,
    item: String,
    #[serde(default)]
    browser: bool,
}

pub(crate) async fn play(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(source): Path<String>,
    Json(selection): Json<Selection>,
) -> Response {
    // A decoder must have a device session which can be revalidated without
    // retaining its bearer secret. A regular API token or anonymous caller
    // cannot exchange its rights for a playback authorization.
    let Some(session) = caller.session.clone().filter(|_| caller.via == Via::Token) else {
        return failure(
            StatusCode::FORBIDDEN,
            "approve this device before starting playback",
        );
    };
    let content = match state
        .service
        .media_catalog_open(
            &caller.asker(),
            &source,
            &selection.library,
            &selection.item,
        )
        .await
    {
        Ok(content) => content,
        Err(error) => return refused(error),
    };
    let now = time::now_unix();
    if !state.auth.session_live(&session, now).await {
        return failure(StatusCode::UNAUTHORIZED, "device session ended");
    }
    let playing =
        Given::of(&state.service, &state.config, &state.auth, &caller, &source).map(|given| {
            Playing {
                caller,
                source,
                given,
            }
        });
    let (id, cookie) = match state
        .auth
        .media_playback
        // The bytes are read without a caller, from the whole service.
        .issue(session, content, &state.service.root(), playing, now)
    {
        Ok(ticket) => ticket,
        Err(error) => return failure(StatusCode::SERVICE_UNAVAILABLE, error),
    };
    let path = format!("/api/v1/media/stream/{id}");
    let mut response = if selection.browser {
        let Ok(value) = HeaderValue::from_str(&format!(
            "{cookie}; Path={path}; Secure; HttpOnly; SameSite=Strict; Max-Age={LIFETIME}"
        )) else {
            return failure(
                StatusCode::INTERNAL_SERVER_ERROR,
                "invalid stream authorization",
            );
        };
        let mut response = Json(json!({"path":path,"expires_in":LIFETIME})).into_response();
        response.headers_mut().insert(header::SET_COOKIE, value);
        response
    } else {
        Json(json!({"path":path,"cookie":cookie,"expires_in":LIFETIME})).into_response()
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Whether the stream of `ticket` goes on: nothing ended it (a change of
/// settings that concerns it does) and its session is live.
async fn live(state: &Shared, ticket: &Ticket) -> bool {
    let now = time::now_unix();
    ticket.active.load(std::sync::atomic::Ordering::Relaxed)
        && ticket.expires > now
        && state.auth.session_live(&ticket.session, now).await
}

fn guarded(headers: &mut HeaderMap) {
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
}

pub(crate) async fn stream(
    State(state): State<Shared>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(secret) = cookie_value(&headers, COOKIE) else {
        return failure(StatusCode::UNAUTHORIZED, "playback authorization required");
    };
    let Some(ticket) = state.auth.media_playback.get(&id, secret, time::now_unix()) else {
        return failure(
            StatusCode::UNAUTHORIZED,
            "playback authorization expired or invalid",
        );
    };
    if !live(&state, &ticket).await {
        return failure(StatusCode::UNAUTHORIZED, "playback authorization ended");
    }
    let Ok(permit) = ticket.reads.clone().try_acquire_owned() else {
        return failure(
            StatusCode::TOO_MANY_REQUESTS,
            "too many reads of this stream",
        );
    };
    let size = ticket.content.size;
    if size == 0 {
        return failure(StatusCode::NOT_FOUND, "empty media object");
    }
    let range = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok());
    let (status, start, end) = match wanted(range, size) {
        Wanted::Part(start, end) => (StatusCode::PARTIAL_CONTENT, start, end),
        Wanted::Whole => (StatusCode::OK, 0, size - 1),
        Wanted::Unsatisfiable => {
            let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
            guarded(response.headers_mut());
            if let Ok(value) = HeaderValue::from_str(&format!("bytes */{size}")) {
                response.headers_mut().insert(header::CONTENT_RANGE, value);
            }
            return response;
        }
    };
    let content_type = HeaderValue::from_str(&ticket.content.content_type)
        .unwrap_or(HeaderValue::from_static("application/octet-stream"));
    // Every piece is bounded and the session is checked throughout a
    // long response, including a decoder sending a single open range.
    let pieces = futures::stream::try_unfold(
        (state, ticket, permit, start),
        move |(state, ticket, permit, at)| async move {
            if at > end {
                return Ok::<_, std::io::Error>(None);
            }
            if !live(&state, &ticket).await {
                return Err(std::io::Error::other("playback authorization ended"));
            }
            let length = usize::try_from(end - at + 1)
                .unwrap_or(MEDIA_CHUNK_MAX)
                .min(MEDIA_CHUNK_MAX);
            let bytes = ticket
                .content
                .reader
                .read(at, length)
                .await
                .map_err(|error| std::io::Error::other(error.to_string()))?;
            if bytes.len() != length {
                return Err(std::io::Error::other(
                    "media ended before its declared length",
                ));
            }
            let next = at + bytes.len() as u64;
            Ok(Some((Bytes::from(bytes), (state, ticket, permit, next))))
        },
    );
    let mut response = (status, Body::from_stream(pieces)).into_response();
    let out = response.headers_mut();
    guarded(out);
    out.insert(header::CONTENT_TYPE, content_type);
    out.insert(header::CONTENT_LENGTH, HeaderValue::from(end - start + 1));
    if status == StatusCode::PARTIAL_CONTENT {
        if let Ok(value) = HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")) {
            out.insert(header::CONTENT_RANGE, value);
        }
    }
    response
}
