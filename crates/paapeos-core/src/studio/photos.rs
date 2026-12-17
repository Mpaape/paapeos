//! A person's photo library (ADR 29): counts, the newest photos and videos,
//! albums, a search and small thumbnails, read only.
//!
//! Photos are private to their person. A library is configured for one
//! person (a `[[services]]` entry with `options.person`), and the use case
//! shows it only to a caller with exactly that name: operators included,
//! there is no override. Nothing here carries faces, people, places or
//! coordinates: an adapter never asks for them and these types have no
//! field to hold them.

use crate::ports::ProviderResult;
use crate::Section;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// How many of the newest items a library lists.
pub const RECENT: usize = 24;
/// The most results a search returns.
pub const SEARCH_MAX: usize = 50;
/// The most albums a library lists.
pub const ALBUMS_MAX: usize = 200;
/// The longest search text, in bytes.
pub const QUERY_MAX: usize = 200;
/// The largest thumbnail paapeOS passes on, in bytes.
pub const THUMBNAIL_MAX: usize = 2 * 1024 * 1024;

/// What an item of a library is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MediaKind {
    /// A still image.
    Photo,
    /// A video.
    Video,
    /// Something else the library keeps (audio, a document).
    Other,
    /// A kind this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

/// How many items a library holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhotoCounts {
    /// Still images.
    pub photos: u64,
    /// Videos.
    pub videos: u64,
}

impl PhotoCounts {
    /// Every item.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.photos.saturating_add(self.videos)
    }
}

/// One photo or video, without where it was taken or who is in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Photo {
    /// Its id in the library ([`valid_id`]).
    pub id: String,
    /// What it is.
    pub kind: MediaKind,
    /// The file's name as it was uploaded.
    pub name: String,
    /// When it was taken, as the library says (RFC 3339), when it says.
    pub taken: Option<String>,
    /// Whether its person marked it as a favourite.
    pub favorite: bool,
    /// How long a video lasts, in milliseconds.
    pub duration_ms: Option<u64>,
}

/// One album of the person's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Album {
    /// Its id in the library.
    pub id: String,
    /// Its name.
    pub name: String,
    /// How many items it holds.
    pub items: u64,
    /// The item shown as its cover, when it has one.
    pub cover: Option<String>,
    /// When it last changed (RFC 3339).
    pub updated: Option<String>,
}

/// A small image of an item, as the library made it.
#[derive(Clone, PartialEq, Eq)]
pub struct Thumbnail {
    /// Its media type: `image/jpeg`, `image/webp`...
    pub content_type: String,
    /// The image.
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for Thumbnail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Thumbnail")
            .field("content_type", &self.content_type)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// The media types a thumbnail may have; anything else is refused, so a
/// library cannot make paapeOS serve a page or a script.
pub const THUMBNAIL_TYPES: [&str; 6] = [
    "image/jpeg",
    "image/webp",
    "image/png",
    "image/avif",
    "image/jxl",
    "image/gif",
];

/// Whether `id` may name an item: 1 to 64 ASCII letters, digits and `-`,
/// as library ids are (a UUID, an integer). It ends up in a path, so
/// nothing else is taken.
///
/// # Examples
///
/// ```
/// use paapeos_core::studio::photos::valid_id;
///
/// assert!(valid_id("2d9a4c1e-0b7f-4f5e-9c43-1a2b3c4d5e6f"));
/// assert!(!valid_id("../admin"));
/// assert!(!valid_id(""));
/// ```
#[must_use]
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// A search text, trimmed, or why it is refused: empty, longer than
/// [`QUERY_MAX`] bytes, or with control characters.
///
/// # Errors
///
/// A sentence that says what is wrong.
pub fn query(text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("the search is empty".into());
    }
    if text.len() > QUERY_MAX {
        return Err(format!("the search is longer than {QUERY_MAX} bytes"));
    }
    if text.chars().any(char::is_control) {
        return Err("the search has control characters".into());
    }
    Ok(text.to_string())
}

/// A photo library, reached with one person's own credential, so it only
/// ever sees what that person may see; the adapter keeps only what that
/// person owns.
#[crate::async_trait]
pub trait PhotoLibrary: Send + Sync {
    /// How many photos and videos the person has.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`](crate::ports::ProviderError) that names the
    /// product and what went wrong, never a value of the library.
    async fn counts(&self) -> ProviderResult<PhotoCounts>;

    /// The newest items, newest first, at most `limit`.
    ///
    /// # Errors
    ///
    /// As [`PhotoLibrary::counts`].
    async fn recent(&self, limit: usize) -> ProviderResult<Vec<Photo>>;

    /// The person's own albums, most recently changed first.
    ///
    /// # Errors
    ///
    /// As [`PhotoLibrary::counts`].
    async fn albums(&self) -> ProviderResult<Vec<Album>>;

    /// Items that match `query` (already checked by [`query`]), at most
    /// `limit`.
    ///
    /// # Errors
    ///
    /// As [`PhotoLibrary::counts`].
    async fn search(&self, query: &str, limit: usize) -> ProviderResult<Vec<Photo>>;

    /// A small image of the item `id` (already checked by [`valid_id`]),
    /// only when the person owns it.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`](crate::ports::ProviderError::NotFound)
    /// when there is no such item or it is not the person's, else as
    /// [`PhotoLibrary::counts`].
    async fn thumbnail(&self, id: &str) -> ProviderResult<Thumbnail>;
}

/// A library and the one person it belongs to.
#[derive(Clone)]
pub struct PhotoAccount {
    /// The service's id in `[[services]]`: it names the library in routes.
    pub service: String,
    /// The name people read.
    pub name: String,
    /// The principal's name (a token's or a sign-in's) it belongs to.
    pub person: String,
    /// The library.
    pub library: Arc<dyn PhotoLibrary>,
}

impl std::fmt::Debug for PhotoAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhotoAccount")
            .field("service", &self.service)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// One library of the caller, in `GET /api/v1/studio/photos`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhotoLibraryEntry {
    /// The service's id, which names it in the thumbnail route.
    pub service: String,
    /// The name people read.
    pub name: String,
    /// How many items it holds.
    pub counts: Section<PhotoCounts>,
    /// The newest items.
    pub recent: Section<Vec<Photo>>,
    /// The person's albums.
    pub albums: Section<Vec<Album>>,
}

/// `GET /api/v1/studio/photos`: the caller's own libraries.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PhotosView {
    /// Whether any photo library is configured on this server, someone's
    /// or the caller's. It says nothing of whose.
    pub configured: bool,
    /// The caller's libraries; empty for anyone else.
    pub libraries: Vec<PhotoLibraryEntry>,
}

/// What one of the caller's libraries found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhotoMatches {
    /// The service's id.
    pub service: String,
    /// The name people read.
    pub name: String,
    /// What matched, or why it could not be read.
    pub found: Section<Vec<Photo>>,
}

/// `GET /api/v1/studio/photos/search?q=`: what the caller's libraries
/// found.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PhotoSearch {
    /// The text searched for.
    pub query: String,
    /// One entry per library of the caller.
    pub libraries: Vec<PhotoMatches>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_queries_are_checked() {
        assert!(valid_id("12"));
        assert!(!valid_id("a/b"));
        assert!(!valid_id(&"a".repeat(65)));
        assert_eq!(query("  beach  ").unwrap(), "beach");
        assert!(query("   ").is_err());
        assert!(query("a\u{7}b").is_err());
        assert!(query(&"a".repeat(QUERY_MAX + 1)).is_err());
    }

    #[test]
    fn a_thumbnail_prints_its_size_not_its_bytes() {
        let thumbnail = Thumbnail {
            content_type: "image/webp".into(),
            bytes: vec![1, 2, 3],
        };
        assert_eq!(
            format!("{thumbnail:?}"),
            "Thumbnail { content_type: \"image/webp\", bytes: 3 }"
        );
        assert_eq!(
            PhotoCounts {
                photos: 2,
                videos: 3
            }
            .total(),
            5
        );
    }
}
