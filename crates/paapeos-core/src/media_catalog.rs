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
    /// Whether paapeOS can play this source's titles itself. When it cannot,
    /// they play only in the source's own application, and no client offers
    /// to play them. True when the answer does not say.
    #[serde(default = "yes")]
    pub plays_here: bool,
}

fn yes() -> bool {
    true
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

// ------------------------------------------------- the richer catalogue
//
// A second, richer reading beside the flat one above (ADR 48): what a
// television needs to draw shelves, series, seasons and pictures.

/// Largest picture passed on to a client, in bytes.
pub const PICTURE_MAX: usize = 2 * 1024 * 1024;
/// The widths a picture may be asked in, in pixels.
pub const PICTURE_WIDTHS: [u32; 5] = [160, 320, 480, 1280, 1920];

/// The media type to serve a picture as, when `content_type` is one a picture
/// may have: JPEG, PNG or WebP. Anything else is refused, so a media server
/// cannot make paapeOS serve a page or a script.
///
/// # Examples
///
/// ```
/// use paapeos_core::media_catalog::picture_type;
///
/// assert_eq!(picture_type("image/JPEG; q=1"), Some("image/jpeg"));
/// assert_eq!(picture_type("image/svg+xml"), None);
/// assert_eq!(picture_type("text/html"), None);
/// ```
#[must_use]
pub fn picture_type(content_type: &str) -> Option<&'static str> {
    let essence = content_type.split(';').next().unwrap_or_default().trim();
    ["image/jpeg", "image/png", "image/webp"]
        .into_iter()
        .find(|known| essence.eq_ignore_ascii_case(known))
}

/// What a [`Title`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TitleKind {
    /// A film.
    Film,
    /// A series.
    Series,
    /// A season of a series.
    Season,
    /// An episode.
    Episode,
}

/// The pictures a title may have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PictureKind {
    /// Upright, for a tile.
    Poster,
    /// Wide, to lie behind a screen.
    Backdrop,
    /// A frame of an episode.
    Still,
}

impl PictureKind {
    /// Its word in JSON and in an address.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            PictureKind::Poster => "poster",
            PictureKind::Backdrop => "backdrop",
            PictureKind::Still => "still",
        }
    }
}

/// Whether `id` can be the id of a library or of a title: letters, digits,
/// `-` and `_`, at most 64. Anything else is refused before it reaches an
/// address.
///
/// # Examples
///
/// ```
/// use paapeos_core::media_catalog::valid_id;
///
/// assert!(valid_id("812"));
/// assert!(!valid_id("../812"));
/// assert!(!valid_id(""));
/// ```
#[must_use]
pub fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

/// Where paapeOS serves a picture of the title `item` of `source`, at one of
/// [`PICTURE_WIDTHS`]; `None` for ids that cannot be ones.
///
/// # Examples
///
/// ```
/// use paapeos_core::media_catalog::{picture_path, PictureKind};
///
/// assert_eq!(
///     picture_path("films", "812", PictureKind::Poster, 320).as_deref(),
///     Some("/api/v1/media/catalog/films/picture/812?kind=poster&width=320")
/// );
/// assert_eq!(picture_path("films", "8/12", PictureKind::Poster, 320), None);
/// ```
#[must_use]
pub fn picture_path(source: &str, item: &str, kind: PictureKind, width: u32) -> Option<String> {
    (valid_id(source) && valid_id(item)).then(|| {
        format!(
            "/api/v1/media/catalog/{source}/picture/{item}?kind={}&width={width}",
            kind.slug()
        )
    })
}

/// The shelves a media source composes by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShelfKind {
    /// What was started, and the episode after the last one watched.
    Continue,
    /// What was added last.
    Recent,
}

/// The ids public databases give a film, or the series a season or an episode
/// belongs to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleIds {
    /// The Movie Database.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tmdb: Option<u64>,
    /// `TheTVDB`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tvdb: Option<u64>,
    /// `IMDb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imdb: Option<String>,
}

/// A film, a series, a season or an episode, as far as its source tells.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Title {
    /// Item identifier, opaque, within its source.
    pub id: String,
    /// What it is.
    pub kind: TitleKind,
    /// Its name.
    pub title: String,
    /// The library it is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
    /// The year it came out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<u64>,
    /// A plain-text synopsis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Duration in minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u64>,
    /// The name of the series of a season or an episode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series: Option<String>,
    /// The item id of that series.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series_id: Option<String>,
    /// The number of the season.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub season: Option<u32>,
    /// The number of the episode in its season.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub episode: Option<u32>,
    /// Seasons of a series, episodes of a season.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<u32>,
    /// Episodes not watched, of a series or a season.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unwatched: Option<u32>,
    /// Whether a film or an episode was watched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watched: Option<bool>,
    /// The point reached, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_secs: Option<u64>,
    /// When it was added, in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u64>,
    /// Ids in public databases.
    #[serde(default)]
    pub ids: TitleIds,
    /// The pictures that exist.
    #[serde(default)]
    pub pictures: Vec<PictureKind>,
}

/// One page of the films or series of a library.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitlePage {
    /// The titles, in order.
    pub items: Vec<Title>,
    /// Offset of the following page, if present.
    pub next_offset: Option<usize>,
}

/// One title and what it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TitleDetail {
    /// The title itself.
    pub title: Title,
    /// The episode to watch next, of a series or a season.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<Title>,
    /// The seasons of a series, the episodes of a season.
    #[serde(default)]
    pub children: Vec<Title>,
}

/// A picture of a title, as the media server sized it.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    /// Its media type: see [`picture_type`].
    pub content_type: String,
    /// The image.
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Picture")
            .field("content_type", &self.content_type)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// Several pictures of one kind and width.
#[derive(Debug, Clone, Default)]
pub struct Pictures {
    /// Those the source has, each with its item id.
    pub pictures: Vec<(String, Picture)>,
    /// The items it has none of. An item the source could not be asked about
    /// is in neither list, so a client asks again.
    pub missing: Vec<String>,
}

/// What a shelf of the home screen is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HomeShelfKind {
    /// Continue watching.
    Continue,
    /// Recently added.
    Recent,
    /// The titles of one library.
    Library,
}

/// One shelf of the home screen. Never empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeShelf {
    /// `continue`, `recent`, or `{source}/{library}`.
    pub id: String,
    /// What it holds.
    pub kind: HomeShelfKind,
    /// The source it came from.
    pub source: String,
    /// The library's own name.
    pub title: Option<String>,
    /// The library's id.
    pub library: Option<String>,
    /// The library's kind (`movie` or `show`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_kind: Option<String>,
    /// The titles, in order.
    pub items: Vec<Title>,
    /// Whether the library holds more than the shelf shows.
    pub more: bool,
}

/// The title the home screen presents large.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeHero {
    /// The source it is in.
    pub source: String,
    /// The title.
    pub title: Title,
}

/// A media source that was asked for its shelves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeSource {
    /// Configured service id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// What it failed to answer, if anything.
    pub error: Option<String>,
}

/// The home screen of what the media sources hold.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaHome {
    /// The title to present large.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hero: Option<HomeHero>,
    /// The shelves, in order, source after source.
    pub shelves: Vec<HomeShelf>,
    /// The sources that were asked.
    pub sources: Vec<HomeSource>,
}
