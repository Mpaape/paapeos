//! A game library: the platforms it holds and the games on each (ADR 26),
//! searched a bounded page at a time and played in the library itself
//! (ADR 50). Read only; an adapter (`paapeos-providers`) fills it from a
//! library manager, and a declared section whose id is `games` shows it.

use crate::ports::{ProviderError, ProviderResult};
use crate::studio::photos::Thumbnail;
use crate::Section;
use serde::{Deserialize, Serialize};

/// How many recently added games a library lists.
pub const RECENT: usize = 10;
/// The page of games a query without a limit gets.
pub const PAGE: usize = 30;
/// The largest page of games.
pub const PAGE_MAX: usize = 60;
/// The longest search text, and platform name, taken, in characters.
pub const SEARCH_MAX: usize = 100;

/// One platform: a console, a handheld, a computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Platform {
    /// Its id in the library.
    pub id: u64,
    /// The name people read.
    pub name: String,
    /// Its short name, such as `snes`.
    pub slug: String,
    /// How many games it holds.
    pub games: u64,
    /// How much room its games take, in bytes.
    pub bytes: u64,
}

/// One game.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    /// Its id in the library.
    pub id: u64,
    /// The name people read: the matched title, else the file's name.
    pub name: String,
    /// The platform's name.
    pub platform: String,
    /// How much room it takes, in bytes.
    pub bytes: u64,
    /// When it was added, as RFC 3339, when the library says.
    pub added: Option<String>,
    /// Its platform's short name, when the library says.
    #[serde(default)]
    pub platform_slug: Option<String>,
    /// Whether it is a favourite of the account the library is read with;
    /// `None` when the library was not asked.
    #[serde(default)]
    pub favourite: Option<bool>,
    /// Whether the library can play it in a browser; `None` when the
    /// library was not asked.
    #[serde(default)]
    pub playable: Option<bool>,
    /// Its page in the library, where it is played.
    #[serde(default)]
    pub url: Option<String>,
    /// Whether the library holds a cover of it, served at [`cover_path`].
    #[serde(default)]
    pub has_cover: bool,
}

/// Where paapeOS serves the cover of the game `id` of the library `service`.
///
/// # Examples
///
/// ```
/// use paapeos_core::games::cover_path;
///
/// assert_eq!(cover_path("games", 7), "/api/v1/games/games/7/cover");
/// ```
#[must_use]
pub fn cover_path(service: &str, id: u64) -> String {
    format!("/api/v1/games/{service}/{id}/cover")
}

/// What to look for in a library. Everything asked must hold.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GameQuery {
    /// Text the library searches its names for.
    pub search: Option<String>,
    /// One platform, by its short name, such as `snes`.
    pub platform: Option<String>,
    /// Only the favourites of the account the library is read with.
    pub favourites: bool,
    /// Only what the library can play in a browser.
    pub playable: bool,
    /// How many games to skip.
    pub offset: usize,
    /// How many games to answer, at most [`PAGE_MAX`].
    pub limit: Option<usize>,
}

impl GameQuery {
    /// How many games this query answers: [`PAGE`] without a limit, never
    /// none and never more than [`PAGE_MAX`].
    #[must_use]
    pub fn page(&self) -> usize {
        self.limit.unwrap_or(PAGE).clamp(1, PAGE_MAX)
    }

    /// The query as a library is asked it: texts trimmed, blank ones left
    /// out and the page within bounds.
    ///
    /// # Errors
    ///
    /// Why a text is refused: it has control characters or is longer than
    /// [`SEARCH_MAX`].
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::games::{GameQuery, PAGE_MAX};
    ///
    /// let query = GameQuery {
    ///     search: Some("  zelda ".into()),
    ///     limit: Some(1000),
    ///     ..GameQuery::default()
    /// };
    /// let query = query.bounded().unwrap();
    /// assert_eq!(query.search.as_deref(), Some("zelda"));
    /// assert_eq!(query.limit, Some(PAGE_MAX));
    /// ```
    pub fn bounded(mut self) -> Result<GameQuery, &'static str> {
        fn text(value: Option<String>) -> Result<Option<String>, &'static str> {
            let Some(value) = value else { return Ok(None) };
            if value.chars().any(char::is_control) {
                return Err("the search and the platform take no control characters");
            }
            let value = value.trim();
            if value.chars().count() > SEARCH_MAX {
                return Err("the search and the platform take at most 100 characters");
            }
            Ok((!value.is_empty()).then(|| value.to_string()))
        }
        self.search = text(self.search)?;
        self.platform = text(self.platform)?;
        self.limit = Some(self.page());
        Ok(self)
    }
}

/// One page of the games a query found in a library.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GamePage {
    /// The games of this page, by name.
    pub games: Vec<Game>,
    /// Every game the query matches.
    pub total: u64,
    /// How many were skipped before this page.
    pub offset: usize,
    /// The offset of the following page, when there is one.
    pub next_offset: Option<usize>,
}

/// A library, as read at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    /// The platforms with at least one game, most games first.
    pub platforms: Vec<Platform>,
    /// Every game of the library.
    pub games: u64,
    /// The newest games, newest first.
    pub recent: Vec<Game>,
}

impl Library {
    /// How much room every game takes, in bytes.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.platforms.iter().map(|p| p.bytes).sum()
    }
}

/// A game library manager.
#[crate::async_trait]
pub trait GameLibrary: Send + Sync {
    /// The name people read.
    fn name(&self) -> String;

    /// Its platforms, how many games it holds, and the newest ones.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when it cannot be
    /// asked or answers something unreadable.
    async fn library(&self) -> ProviderResult<Library>;

    /// The page of games `query` finds, by name. The query is already
    /// [`bounded`](GameQuery::bounded).
    ///
    /// # Errors
    ///
    /// As [`GameLibrary::library`]; [`ProviderError::Unsupported`] when the
    /// library cannot be searched.
    async fn browse(&self, _query: &GameQuery) -> ProviderResult<GamePage> {
        Err(ProviderError::Unsupported("game search unavailable".into()))
    }

    /// The small cover the library itself holds of the game `id`: one of
    /// [`THUMBNAIL_TYPES`](crate::studio::photos::THUMBNAIL_TYPES), at most
    /// [`THUMBNAIL_MAX`](crate::studio::photos::THUMBNAIL_MAX) bytes, and
    /// never fetched from anywhere but the library.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`] when there is no such game or it has no
    /// cover, which is what a library that keeps none answers; else as
    /// [`GameLibrary::library`].
    async fn cover(&self, _id: u64) -> ProviderResult<Thumbnail> {
        Err(ProviderError::NotFound("the library has no covers".into()))
    }
}

/// One library, in `GET /api/v1/games`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryEntry {
    /// The id of the service it is; empty from a server older than covers.
    #[serde(default)]
    pub id: String,
    /// The name people read.
    pub name: String,
    /// Its platforms and games, or why they could not be read.
    pub library: Section<Library>,
}

/// `GET /api/v1/games`: every configured library. Empty when none is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GamesView {
    /// The libraries, in configuration order.
    pub libraries: Vec<LibraryEntry>,
}

/// What one library found, in `GET /api/v1/games/library`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryPage {
    /// The id of the service it is.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// The games found, or why the library could not be searched.
    pub page: Section<GamePage>,
}

/// `GET /api/v1/games/library`: what every configured library found. Empty
/// when none is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GameBrowse {
    /// The libraries, in configuration order.
    pub libraries: Vec<LibraryPage>,
}
