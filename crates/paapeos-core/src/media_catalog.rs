//! A read-only catalogue and direct-play media returned by a media source.

use crate::ports::ProviderResult;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Maximum direct-play byte range fetched from the upstream source at once.
pub const MEDIA_CHUNK_MAX: usize = 2 * 1024 * 1024;

/// A library which can be browsed, with its provider-specific opaque id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogLibrary {
    /// Library identifier within its source.
    pub id: String,
    /// Visible name.
    pub title: String,
    /// Kind of item held by the library.
    pub kind: String,
}

/// A playable catalogue item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogItem {
    /// Item identifier within the source.
    pub id: String,
    /// Visible title.
    pub title: String,
    /// Release year, when the provider knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<u64>,
    /// A plain-text synopsis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Duration in minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u64>,
}

/// One page of catalogue items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogPage {
    /// Playable items on this page.
    pub items: Vec<CatalogItem>,
    /// Offset of the following page, if present.
    pub next_offset: Option<usize>,
}

/// One configured source and its browsable libraries.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogSource {
    /// Configured service id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Libraries the source returned.
    pub libraries: Vec<CatalogLibrary>,
    /// Why the source did not answer, if it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Catalogue sources available to the reader.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Catalog {
    /// Sources supporting playback.
    pub sources: Vec<CatalogSource>,
}

/// A direct-play object, read a bounded piece at a time without revealing
/// the upstream location or credentials to the client.
#[derive(Clone)]
pub struct MediaContent {
    /// Size in bytes.
    pub size: u64,
    /// Media type of the file.
    pub content_type: String,
    /// Opens pieces of this particular object.
    pub reader: Arc<dyn MediaReader>,
}

/// Reads a resolved media object by byte range.
#[crate::async_trait]
pub trait MediaReader: Send + Sync {
    /// At most `length` bytes at `offset`, never more than [`MEDIA_CHUNK_MAX`].
    ///
    /// # Errors
    ///
    /// A provider error if the object has changed or cannot be read.
    async fn read(&self, offset: u64, length: usize) -> ProviderResult<Vec<u8>>;
}
