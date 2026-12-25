//! Bytes both ways (ADR 87): a photograph or a file a person sends the app,
//! and a picture the app shows. paapeOS keeps neither.

use paapeos_core::presentation::ui::Picture;
use serde::{Deserialize, Serialize};

/// A photograph or a file a person sent for a parameter of an action, before
/// the action itself. The core told what it is by its bytes and held it to the
/// parameter's `max_megabytes`; its name is never sent.
///
/// Keep it by a name of the app's own, for the person in
/// [`Caller::person`](crate::Caller::person), and answer that name: the action
/// is then asked for with it. Drop what no action claimed within an hour.
#[derive(Clone, PartialEq, Eq)]
pub struct FileSent {
    /// The action it is for.
    pub action: String,
    /// The parameter it is for.
    pub param: String,
    /// What the core found it to be: `image/jpeg`, `image/png`,
    /// `image/webp`, `application/pdf` or `text/plain`.
    pub content_type: String,
    /// The whole of it.
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for FileSent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileSent")
            .field("action", &self.action)
            .field("param", &self.param)
            .field("content_type", &self.content_type)
            .finish_non_exhaustive()
    }
}

/// The answer to `POST /paapeos/v1/files/{action}/{param}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileAnswer {
    /// The app's own name for what it now holds: 1 to 128 letters, digits,
    /// `_`, `.` and `-`.
    pub file: String,
}

/// The picture `id` of the app, for a card, with `alt` saying what it shows.
/// The core asks the app for it when somebody looks, with the key of that
/// person. [`Picture::private`] says that others in the room should not see
/// it: it is drawn covered.
///
/// # Examples
///
/// ```
/// use paapeos_app_sdk::picture;
/// use paapeos_app_sdk::ui::Card;
///
/// let card = Card {
///     title: "Dune".into(),
///     picture: Some(picture("cover-7", "The cover")),
///     ..Card::default()
/// };
/// assert_eq!(card.picture.unwrap().id.as_deref(), Some("cover-7"));
/// assert!(picture("scan-2", "A result").private().private);
/// ```
#[must_use]
pub fn picture(id: impl Into<String>, alt: impl Into<String>) -> Picture {
    Picture::of_app(id, alt)
}
