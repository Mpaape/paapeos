//! Files (ADR 36). Every route needs a token or a session in every mode,
//! and answers only the caller's own sources and the ones shared with them;
//! the use case decides.
//!
//! A refusal is `{"error": true, "kind", "message"}`: `404` not one of the
//! caller's sources, folders or files (someone else's reads the same),
//! `400` invalid, `429` too many reads at once, `502` the source failed. What
//! comes with writing (ADR 93) is in `files_write`: `403` read only for the
//! caller, `409` a taken name or a part out of its turn, `507` a full storage.
//!
//! Content is data nobody vouched for. It is streamed a piece at a time
//! (one `Range: bytes=` honoured), typed from its bytes, shown in a browser
//! only for a short list of types and downloaded otherwise, and always sent
//! with `X-Content-Type-Options: nosniff` and a policy that runs no script.

use crate::auth::{Caller, Via};
use crate::{lang_from, same_origin, Shared};
use axum::body::{Body, Bytes};
use axum::extract::{Form, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use paapeos_app::files::{ArchiveFile, OpenFile};
use paapeos_app::screens::files as screens;
use paapeos_core::files::{
    content_disposition, FilesRefusal, FilesRefusalKind, MediaKind, Only, SortBy,
    ARCHIVE_BYTES_MAX, CHUNK_MAX, DOWNLOAD_TYPE, PAGE_DEFAULT,
};
use serde::Deserialize;
use std::io::Write as _;
use tokio::sync::mpsc;

pub(crate) fn status_of(kind: FilesRefusalKind) -> StatusCode {
    match kind {
        FilesRefusalKind::NotFound => StatusCode::NOT_FOUND,
        FilesRefusalKind::TooMany => StatusCode::TOO_MANY_REQUESTS,
        FilesRefusalKind::Failed | FilesRefusalKind::StorageReadOnly => StatusCode::BAD_GATEWAY,
        FilesRefusalKind::ReadOnly => StatusCode::FORBIDDEN,
        FilesRefusalKind::Exists | FilesRefusalKind::OutOfStep => StatusCode::CONFLICT,
        FilesRefusalKind::Full => StatusCode::INSUFFICIENT_STORAGE,
        FilesRefusalKind::NoPicture => StatusCode::UNSUPPORTED_MEDIA_TYPE,
        _ => StatusCode::BAD_REQUEST,
    }
}

pub(crate) fn refusal(refused: FilesRefusal) -> Response {
    (status_of(refused.kind), Json(refused)).into_response()
}

/// `?view=ui` of the routes that answer a screen too.
#[derive(Deserialize, Default)]
pub(crate) struct View {
    #[serde(default)]
    view: Option<String>,
}

impl View {
    fn ui(&self) -> bool {
        self.view.as_deref() == Some("ui")
    }
}

/// `GET /api/v1/files`.
pub(crate) async fn roots(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Response {
    Json(state.service.files(&caller.asker()).await).into_response()
}

/// `GET /api/v1/files/ui`.
pub(crate) async fn roots_ui(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let lang = lang_from(&headers, state.server.default_lang);
    let asker = caller.asker();
    let texts = state.texts_as(lang, &asker);
    Json(state.service.files_screen(&texts).await).into_response()
}

/// The query of a search.
#[derive(Deserialize)]
pub(crate) struct SearchQuery {
    #[serde(default)]
    pub(crate) q: String,
    #[serde(default)]
    pub(crate) source: Option<String>,
    #[serde(default)]
    view: Option<String>,
}

/// `GET /api/v1/files/search?q=`: what the caller's sources hold by that
/// name, `&source=` for one of them; `&view=ui` for a screen.
pub(crate) async fn search(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(query): Query<SearchQuery>,
) -> Response {
    let asker = caller.asker();
    let source = query.source.as_deref().filter(|source| !source.is_empty());
    match state.service.file_search_in(&asker, &query.q, source).await {
        Ok(found) if query.view.as_deref() == Some("ui") => {
            let lang = lang_from(&headers, state.server.default_lang);
            let texts = state.texts_as(lang, &asker);
            Json(screens::search(&texts, &found, source)).into_response()
        }
        Ok(found) => Json(found).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `?path=&offset=&limit=` of a folder.
#[derive(Deserialize)]
pub(crate) struct FolderQuery {
    #[serde(default)]
    path: String,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    sort: SortBy,
    /// `desc`: from the last to the first.
    #[serde(default)]
    dir: Option<String>,
    #[serde(default)]
    only: Option<Only>,
    #[serde(default)]
    view: Option<String>,
}

/// `GET /api/v1/files/{source}?path=`: one page of a folder, in the order
/// and of the kind asked for; `&view=ui` for a screen.
pub(crate) async fn folder(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(source): Path<String>,
    Query(query): Query<FolderQuery>,
) -> Response {
    let asker = caller.asker();
    let asked = paapeos_core::files::View {
        offset: query.offset,
        limit: query.limit.unwrap_or(PAGE_DEFAULT),
        sort: query.sort,
        descending: query.dir.as_deref() == Some("desc"),
        only: query.only,
    };
    match state
        .service
        .file_view(&asker, &source, &query.path, asked)
        .await
    {
        Ok(folder) if query.view.as_deref() == Some("ui") => {
            let lang = lang_from(&headers, state.server.default_lang);
            let texts = state.texts_as(lang, &asker);
            Json(screens::folder(&texts, &folder)).into_response()
        }
        Ok(folder) => Json(folder).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `?path=` of an item.
#[derive(Deserialize)]
pub(crate) struct ItemQuery {
    #[serde(default)]
    path: String,
    #[serde(default)]
    download: Option<String>,
}

/// `GET /api/v1/files/{source}/item?path=`: one entry, and for a file how
/// it is served; `&view=ui` for a screen.
pub(crate) async fn item(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(source): Path<String>,
    Query(query): Query<ItemQuery>,
    Query(view): Query<View>,
) -> Response {
    let asker = caller.asker();
    match state.service.file_item(&asker, &source, &query.path).await {
        Ok(item) if view.ui() => {
            let lang = lang_from(&headers, state.server.default_lang);
            let texts = state.texts_as(lang, &asker);
            Json(screens::file(&texts, &item)).into_response()
        }
        Ok(item) => Json(item).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// What a `Range` header asks of a file of `size` bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wanted {
    /// The whole file: no range, a malformed one, or several (RFC 9110
    /// lets a server ignore them).
    Whole,
    /// The bytes from the first to the second, both included.
    Part(u64, u64),
    /// A range that holds no byte of the file.
    Unsatisfiable,
}

/// Reads one `Range: bytes=` against a file of `size` bytes.
pub(crate) fn wanted(range: Option<&str>, size: u64) -> Wanted {
    let Some(spec) = range.and_then(|range| range.trim().strip_prefix("bytes=")) else {
        return Wanted::Whole;
    };
    if spec.contains(',') || size == 0 {
        return Wanted::Whole;
    }
    let Some((first, last)) = spec.trim().split_once('-') else {
        return Wanted::Whole;
    };
    let number = |text: &str| -> Option<u64> {
        (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse().ok())
            .flatten()
    };
    match (first.trim(), last.trim()) {
        ("", suffix) => match number(suffix) {
            Some(0) => Wanted::Unsatisfiable,
            Some(length) => Wanted::Part(size.saturating_sub(length), size - 1),
            None => Wanted::Whole,
        },
        (start, "") => match number(start) {
            Some(start) if start >= size => Wanted::Unsatisfiable,
            Some(start) => Wanted::Part(start, size - 1),
            None => Wanted::Whole,
        },
        (start, end) => match (number(start), number(end)) {
            (Some(start), Some(end)) if start > end => Wanted::Whole,
            (Some(start), Some(_)) if start >= size => Wanted::Unsatisfiable,
            (Some(start), Some(end)) => Wanted::Part(start, end.min(size - 1)),
            _ => Wanted::Whole,
        },
    }
}

/// The headers every piece of content carries.
fn guarded(headers: &mut HeaderMap, kind: MediaKind, inline: bool) {
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // No script ever runs. A browser's PDF viewer refuses to draw inside a
    // sandbox; a PDF runs no script of paapeOS's origin either way.
    let policy = if inline && kind == MediaKind::Pdf {
        "default-src 'none'; img-src 'self'; style-src 'unsafe-inline'"
    } else {
        "default-src 'none'; img-src 'self'; media-src 'self'; style-src 'unsafe-inline'; sandbox"
    };
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(policy),
    );
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private"));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
}

/// The bytes from `start` to `end` (included) of `open`, a piece of at
/// most [`CHUNK_MAX`] at a time. A piece that fails ends the stream with an
/// error, so the answer is cut and never looks complete.
fn stream(open: OpenFile, start: u64, end: u64) -> Body {
    let pieces = futures::stream::unfold((Some(open), start), move |(open, at)| async move {
        let open = open?;
        if at > end {
            return None;
        }
        let want = usize::try_from(end - at + 1)
            .unwrap_or(CHUNK_MAX)
            .min(CHUNK_MAX);
        match open.chunk(at, want).await {
            Ok(bytes) if bytes.is_empty() => Some((
                Err(std::io::Error::other("the file ended early")),
                (None, at),
            )),
            Ok(bytes) => {
                let next = at + bytes.len() as u64;
                Some((Ok(Bytes::from(bytes)), (Some(open), next)))
            }
            Err(refused) => Some((Err(std::io::Error::other(refused.message)), (None, at))),
        }
    });
    Body::from_stream(pieces)
}

/// `GET /api/v1/files/{source}/content?path=`: the file itself, a piece at
/// a time; `&download=1` to save it whatever it is.
pub(crate) async fn content(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(source): Path<String>,
    Query(query): Query<ItemQuery>,
) -> Response {
    let open = match state
        .service
        .file_open(&caller.asker(), &source, &query.path)
        .await
    {
        Ok(open) => open,
        Err(refused) => return refusal(refused),
    };
    let size = open.size;
    let content = open.item.content.clone();
    let download = query
        .download
        .as_deref()
        .is_some_and(|d| d == "1" || d == "true");
    let inline = !download && content.as_ref().is_some_and(|content| content.inline);
    let kind = content
        .as_ref()
        .map_or(MediaKind::Other, |content| content.kind);
    let content_type = match &content {
        Some(content) if inline => content.content_type.clone(),
        _ => DOWNLOAD_TYPE.to_string(),
    };
    let name = open.item.entry.name.clone();
    let range = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok());
    let (status, start, end) = match wanted(range, size) {
        Wanted::Unsatisfiable => {
            let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
            guarded(response.headers_mut(), kind, false);
            if let Ok(value) = HeaderValue::from_str(&format!("bytes */{size}")) {
                response.headers_mut().insert(header::CONTENT_RANGE, value);
            }
            return response;
        }
        Wanted::Part(start, end) => (StatusCode::PARTIAL_CONTENT, start, end),
        Wanted::Whole => (StatusCode::OK, 0, size.saturating_sub(1)),
    };
    let length = if size == 0 { 0 } else { end - start + 1 };
    let body = if length == 0 {
        Body::empty()
    } else {
        stream(open, start, end)
    };
    let mut response = (status, body).into_response();
    let out = response.headers_mut();
    guarded(out, kind, inline);
    out.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&content_type).unwrap_or(HeaderValue::from_static(DOWNLOAD_TYPE)),
    );
    if let Ok(value) = HeaderValue::from_str(&content_disposition(&name, inline)) {
        out.insert(header::CONTENT_DISPOSITION, value);
    }
    out.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    if status == StatusCode::PARTIAL_CONTENT {
        if let Ok(value) = HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")) {
            out.insert(header::CONTENT_RANGE, value);
        }
    }
    response
}

/// The fields of one form sent to make an archive: its `csrf`, and for each
/// chosen entry a `source` and then its `path`.
fn archive_places(fields: Vec<(String, String)>) -> (String, Vec<(String, String)>) {
    let (mut csrf, mut source, mut places) = (String::new(), None, Vec::new());
    for (name, value) in fields {
        match name.as_str() {
            "csrf" => csrf = value,
            "source" => source = Some(value),
            "path" => places.extend(source.take().map(|source| (source, value))),
            _ => {}
        }
    }
    (csrf, places)
}

/// A body that sends what is written to it into the response's stream.
struct ChannelWriter(mpsc::Sender<Result<Bytes, std::io::Error>>);

impl std::io::Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.0
            .blocking_send(Ok(Bytes::copy_from_slice(buf)))
            .map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::BrokenPipe, "the download ended")
            })?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `POST /api/v1/files/archive`: one zip of the chosen files and folders,
/// made while it is sent. A browser session sends the paths in a form with
/// its `csrf`; a bearer token needs no form token.
pub(crate) async fn archive(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(fields): Form<Vec<(String, String)>>,
) -> Response {
    let (csrf, places) = archive_places(fields);
    let sent_by_browser =
        caller.via == Via::Session && same_origin(&headers) && caller.csrf_matches(&csrf);
    if caller.via != Via::Token && !sent_by_browser {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "error": true,
                "kind": "forbidden",
                "message": "a browser session must send its form's csrf token",
            })),
        )
            .into_response();
    }
    let asker = caller.asker();
    let plan = match state.service.file_archive(&asker, &places).await {
        Ok(plan) => plan,
        Err(refused) => return refusal(refused),
    };
    let (sender, receiver) = mpsc::channel::<Result<Bytes, std::io::Error>>(8);
    let writer_sender = sender.clone();
    let handle = tokio::runtime::Handle::current();
    let service = state.service.clone();
    let files: Vec<ArchiveFile> = plan.files;
    let _task = tokio::task::spawn_blocking(move || {
        let writer = ChannelWriter(writer_sender);
        let mut zip = zip::ZipWriter::new_stream(writer);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .large_file(true);
        let result = (|| -> Result<(), String> {
            let mut total = 0u64;
            for file in &files {
                let open = handle
                    .block_on(service.file_open(&asker, &file.service, file.path.as_str()))
                    .map_err(|refused| refused.message)?;
                if total.saturating_add(open.size) > ARCHIVE_BYTES_MAX {
                    return Err(format!(
                        "an archive holds at most {ARCHIVE_BYTES_MAX} bytes"
                    ));
                }
                zip.start_file(file.name.as_str(), options)
                    .map_err(|error| error.to_string())?;
                let mut offset = 0u64;
                while offset < open.size {
                    let want = usize::try_from(open.size - offset)
                        .unwrap_or(CHUNK_MAX)
                        .min(CHUNK_MAX);
                    let chunk = handle
                        .block_on(open.chunk(offset, want))
                        .map_err(|refused| refused.message)?;
                    if chunk.is_empty() {
                        return Err("a file of the archive ended early".to_string());
                    }
                    total = total.saturating_add(chunk.len() as u64);
                    if total > ARCHIVE_BYTES_MAX {
                        return Err(format!(
                            "an archive holds at most {ARCHIVE_BYTES_MAX} bytes"
                        ));
                    }
                    zip.write_all(&chunk).map_err(|error| error.to_string())?;
                    offset += chunk.len() as u64;
                }
            }
            zip.finish().map_err(|error| error.to_string())?;
            Ok(())
        })();
        if let Err(error) = result {
            let _ = sender.blocking_send(Err(std::io::Error::other(error)));
        }
    });
    let pieces = futures::stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|piece| (piece, receiver))
    });
    let mut response = Body::from_stream(pieces).into_response();
    let out = response.headers_mut();
    out.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/zip"),
    );
    if let Ok(value) = HeaderValue::from_str(&content_disposition("files.zip", false)) {
        out.insert(header::CONTENT_DISPOSITION, value);
    }
    out.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    out.insert(header::CACHE_CONTROL, HeaderValue::from_static("private"));
    out.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    out.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::{wanted, Wanted};

    #[test]
    fn ranges_are_read_as_rfc_9110_says() {
        assert_eq!(wanted(None, 10), Wanted::Whole);
        assert_eq!(wanted(Some("bytes=0-4"), 10), Wanted::Part(0, 4));
        assert_eq!(wanted(Some("bytes=5-"), 10), Wanted::Part(5, 9));
        assert_eq!(wanted(Some("bytes=-3"), 10), Wanted::Part(7, 9));
        assert_eq!(wanted(Some("bytes=-30"), 10), Wanted::Part(0, 9));
        assert_eq!(wanted(Some("bytes=8-100"), 10), Wanted::Part(8, 9));
        assert_eq!(wanted(Some("bytes=10-"), 10), Wanted::Unsatisfiable);
        assert_eq!(wanted(Some("bytes=10-12"), 10), Wanted::Unsatisfiable);
        assert_eq!(wanted(Some("bytes=-0"), 10), Wanted::Unsatisfiable);
        for ignored in [
            "bytes=5-2",
            "bytes=0-1,3-4",
            "bytes=a-b",
            "bytes=-",
            "items=0-1",
            "bytes=+1-2",
            "bytes=99999999999999999999999-",
        ] {
            assert_eq!(wanted(Some(ignored), 10), Wanted::Whole, "{ignored}");
        }
        assert_eq!(wanted(Some("bytes=0-0"), 0), Wanted::Whole);
    }
}
