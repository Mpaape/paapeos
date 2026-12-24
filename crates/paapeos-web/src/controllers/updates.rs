//! Updates' routes (ADR 34): what is installed, newer and vulnerable, and
//! the runs that changed it. Reads only: every action goes through the
//! action catalog (`POST /api/v1/actions/updates_*`), audited.
//!
//! A refusal is `{"error", "kind", "message"}`: `404` updates are off or
//! no such item, `503` the state store failed.
//!
//! The programs the server keeps for the house's devices (ADR 59) are read
//! here too, by members as well: what they are, and their files.

use crate::auth::Caller;
use crate::{lang_from, Shared};
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_core::updates::view::{Refusal, RefusalKind};
use paapeos_core::updates::ItemRef;
use serde::Deserialize;
use tokio::io::AsyncReadExt;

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
pub(crate) async fn overview(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    let caller = caller.principal.as_ref();
    match state.service.updates_overview(caller).await {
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
pub(crate) async fn runs(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<RunsQuery>,
) -> Response {
    let item = match query.item.as_deref().map(str::parse::<ItemRef>) {
        Some(Ok(item)) => Some(item),
        Some(Err(error)) => return refusal(Refusal::new(RefusalKind::Invalid, error.to_string())),
        None => None,
    };
    // Off, there is no run: an empty list, as every list of a module that
    // is off.
    let limit = query.limit.unwrap_or(50).clamp(1, 500);
    let caller = caller.principal.as_ref();
    match state
        .service
        .updates_runs(caller, item.as_ref(), limit)
        .await
    {
        Ok(runs) => Json(runs).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `GET /api/v1/updates/programs`: what the server keeps for the house's
/// devices; nothing while updates are off.
pub(crate) async fn programs(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    let caller = caller.principal.as_ref();
    match state.service.program_offers(caller).await {
        Ok(offers) => Json(offers).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `GET /api/v1/updates/programs/{key}`: one of them.
pub(crate) async fn program(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Path(key): Path<String>,
) -> Response {
    let caller = caller.principal.as_ref();
    match state.service.program_offer(caller, &key).await {
        Ok(offer) => Json(offer).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `GET /api/v1/updates/programs/{key}/files/{platform}`: its file for one
/// platform, streamed as a download that is never shown in place.
pub(crate) async fn program_file(
    State(state): State<Shared>,
    Path((key, platform)): Path<(String, String)>,
) -> Response {
    send_program(&state, &key, &platform)
        .await
        .unwrap_or_else(refusal)
}

/// Whether this server keeps the Android application.
pub(crate) async fn has_android(state: &Shared) -> bool {
    let key = paapeos_app::screens::programs::ANDROID_KEY;
    match state.service.programs_with(key) {
        Ok(programs) => programs.file(key, "android-arm64").await.is_ok(),
        Err(_) => false,
    }
}

/// The kept file of `key` for `platform`, as a download, for whoever the
/// caller of this function has let have it.
pub(crate) async fn send_program(
    state: &Shared,
    key: &str,
    platform: &str,
) -> Result<Response, Refusal> {
    const PIECE: usize = 64 * 1024;
    let programs = state.service.programs_with(key)?;
    let (path, kept) = programs.file(key, platform).await?;
    let missing = || {
        Refusal::new(
            RefusalKind::Unavailable,
            format!("the file {} is not whole on the server's disk", kept.name),
        )
    };
    let file = tokio::fs::File::open(&path).await.map_err(|_| missing())?;
    match file.metadata().await {
        Ok(found) if found.is_file() && found.len() == kept.size => {}
        _ => return Err(missing()),
    }
    // Read piece by piece as it is sent: a package may be large.
    let pieces = futures::stream::try_unfold(file, |mut file| async move {
        let mut piece = vec![0; PIECE];
        let read = file.read(&mut piece).await?;
        piece.truncate(read);
        Ok::<_, std::io::Error>((read > 0).then(|| (Bytes::from(piece), file)))
    });
    let mut response = Body::from_stream(pieces).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(kept.size));
    if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{}\"", kept.name)) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    Ok(response)
}
