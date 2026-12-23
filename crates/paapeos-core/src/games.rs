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
/// How many of the games played last a library lists.
pub const PLAYED: usize = 10;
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
    /// When the account the library is read with last played it, as RFC
    /// 3339; `None` when it never did, or the library was not asked.
    #[serde(default)]
    pub last_played: Option<String>,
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

    /// The games the account it is read with played last, the last one
    /// first, at most `limit`: what that account played, not each person.
    ///
    /// # Errors
    ///
    /// As [`GameLibrary::library`]; [`ProviderError::Unsupported`] when the
    /// library keeps no record of when a game was played.
    async fn recently_played(&self, _limit: usize) -> ProviderResult<Vec<Game>> {
        Err(ProviderError::Unsupported(
            "the library does not say what was played".into(),
        ))
    }

    /// The game `id`.
    ///
    /// # Errors
    ///
    /// As [`GameLibrary::library`]; [`ProviderError::NotFound`] when there is
    /// no such game, [`ProviderError::Unsupported`] when the library cannot
    /// be asked for one.
    async fn game(&self, _id: u64) -> ProviderResult<Game> {
        Err(ProviderError::Unsupported(
            "the library cannot be asked for one game".into(),
        ))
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
    /// The games the account it is read with played last, the last one
    /// first; not configured when the library does not say.
    #[serde(default)]
    pub played: Section<Vec<Game>>,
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

/// How many seconds a game sent to a television waits for an answer.
pub const SENT_SECONDS: u64 = 60;

/// One television of the house a caller may send a game to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Television {
    /// What `games_send` takes as `television`: the id of its session.
    pub id: String,
    /// The name it signed in with, such as the room it is in.
    pub name: String,
    /// When it last asked this server for anything, as RFC 3339.
    pub last_used_at: String,
}

/// `GET /api/v1/games/televisions`: the televisions the caller may send a
/// game to, the one used last first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TelevisionsView {
    /// The televisions.
    pub televisions: Vec<Television>,
}

/// What was sent to a television to be played.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum SentWhat {
    /// A gaming computer.
    Computer {
        /// Its id, which the wake-up takes.
        id: String,
        /// The name people read.
        name: String,
        /// The application of it to choose, when one was sent.
        #[serde(default)]
        app: Option<String>,
    },
    /// A game of a library.
    Title {
        /// Its name.
        name: String,
        /// Its page in the library, where it is played.
        #[serde(default)]
        address: Option<String>,
    },
    /// A kind this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

/// A game sent to a television, waiting for somebody there to answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentGame {
    /// What the answer names.
    pub id: String,
    /// Who sent it, by the name people read.
    pub from: String,
    /// What to play.
    pub what: SentWhat,
}

/// `GET /api/v1/games/sent`: what waits for an answer on the television that
/// asks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentView {
    /// The game, when one waits.
    pub sent: Option<SentGame>,
}

/// What a television says of a game sent to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SentAnswer {
    /// Somebody chose to play it: it is being opened.
    Play,
    /// Somebody chose not to.
    NotNow,
    /// After `play`: what plays it was opened.
    Opened,
    /// After `play`: it did not open, and the television says why.
    NotOpened,
}

/// The body of `POST /api/v1/games/sent/{id}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentReply {
    /// What the television says.
    pub answer: SentAnswer,
}
