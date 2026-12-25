//! A form sent in parts (`multipart/form-data`): how a page without a script
//! sends an app a photograph or a file (ADR 87). The file goes to the app as it
//! comes; nothing of it is held whole, and nothing is kept.

use crate::Shared;
use axum::body::Bytes;
use axum::extract::multipart::{Field as Part, Multipart};
use axum::extract::{DefaultBodyLimit, FromRequest as _, Request};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use paapeos_app::apps::{AppError, FileFor};
use paapeos_app::screens::Texts;
use paapeos_core::apps::FILE_MEGABYTES_MAX;
use paapeos_core::ports::{Pieces, ProviderError, ProviderResult};
use paapeos_core::presentation::ui::Command;

/// The most bytes of a form sent in parts: a file, and room for the rest.
const FORM_MAX: usize = (FILE_MEGABYTES_MAX as usize + 1) * 1024 * 1024;
/// The most bytes of what a form sent in parts says besides its file.
const TEXTS_MAX: usize = 256 * 1024;

/// A form as a page sent it.
#[derive(Default)]
pub(crate) struct SentForm {
    pub(crate) fields: Vec<(String, String)>,
    /// The field whose file did not reach the app, and why.
    pub(crate) unsent: Option<(String, String)>,
}

impl SentForm {
    fn first(&self, name: &str) -> Option<&str> {
        let mut named = self.fields.iter().filter(|(known, _)| known == name);
        named.next().map(|(_, value)| value.as_str())
    }
}

/// The part of a form that holds a file, a piece at a time.
struct FilePart<'a> {
    first: Option<Bytes>,
    part: Part<'a>,
}

#[paapeos_core::async_trait]
impl Pieces for FilePart<'_> {
    async fn next(&mut self) -> ProviderResult<Option<Vec<u8>>> {
        if let Some(first) = self.first.take() {
            return Ok(Some(first.to_vec()));
        }
        let piece = self.part.chunk().await;
        piece
            .map(|piece| piece.map(|piece| piece.to_vec()))
            .map_err(|_| ProviderError::Unreachable("the form ended early".into()))
    }
}

/// Reads a form sent in parts, as a page without a script sends one with a
/// file (ADR 87). The page writes its token and its command before anything
/// else, so a file is taken only for a session and an action already known,
/// and goes to the app as it comes: the handle the app gives is the value of
/// its field. A form in another order is refused unread.
pub(crate) async fn read_parts(
    state: &Shared,
    tx: &Texts<'_>,
    mut request: Request,
    session: impl Fn(&str) -> bool,
) -> Result<SentForm, Response> {
    let refused = |why: &str| (StatusCode::BAD_REQUEST, why.to_string()).into_response();
    DefaultBodyLimit::max(FORM_MAX).apply(&mut request);
    let mut parts = Multipart::from_request(request, &())
        .await
        .map_err(IntoResponse::into_response)?;
    let mut form = SentForm::default();
    let (mut texts, mut files) = (0, 0);
    loop {
        let mut part = match parts.next_field().await {
            Ok(Some(part)) => part,
            // What follows a file that was refused may be past the most a form
            // has: the refusal is said, with the fields that came before it.
            Ok(None) => break,
            Err(_) if form.unsent.is_some() => break,
            Err(error) => return Err(error.into_response()),
        };
        let name = part.name().unwrap_or_default().to_string();
        let first = ["csrf", "command"]
            .into_iter()
            .find(|own| form.first(own).is_none());
        if first.is_some_and(|own| own != name) || (first.is_some() && part.file_name().is_some()) {
            return Err(refused("the form does not begin with csrf and command"));
        }
        if part.file_name().is_none() {
            let mut text = Vec::new();
            while let Some(piece) = part.chunk().await.map_err(IntoResponse::into_response)? {
                texts += piece.len();
                if texts > TEXTS_MAX {
                    return Err(StatusCode::PAYLOAD_TOO_LARGE.into_response());
                }
                text.extend_from_slice(&piece);
            }
            let text = String::from_utf8(text).map_err(|_| refused("a field is not text"))?;
            form.fields.push((name, text));
            continue;
        }
        // Without the session's own token nothing of a file is read: the
        // answer is the one of any form that expired.
        if !session(form.first("csrf").unwrap_or_default()) {
            return Ok(form);
        }
        // A file nobody chose is a field that was not given.
        let first = part.chunk().await.map_err(IntoResponse::into_response)?;
        let Some(first) = first.filter(|piece| !piece.is_empty()) else {
            continue;
        };
        files += 1;
        let command = form.first("command").unwrap_or_default();
        let command = serde_json::from_str::<Command>(command).ok();
        let to = match &command {
            Some(Command::Call { action, .. }) => FileFor::field(action, &name),
            _ => None,
        };
        let (Some(to), Some(apps), 1) = (to, state.service.installed_apps(), files) else {
            return Err(refused("the form has no such file"));
        };
        let mut pieces = FilePart {
            first: Some(first),
            part,
        };
        match apps.send_file(to, None, &mut pieces, tx).await {
            Ok(handle) => {
                form.fields.retain(|(known, _)| *known != name);
                form.fields.push((name, handle));
            }
            Err(AppError::Refused(refusal)) => form.unsent = Some((name, refusal.message)),
            Err(AppError::Unavailable(_)) => {
                form.unsent = Some((name, tx.t("form.file_failed")));
            }
        }
    }
    Ok(form)
}
