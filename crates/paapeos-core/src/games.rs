//! A game library: the platforms it holds and the games on each (ADR 26).
//! Read only; an adapter (`paapeos-providers`) fills it from a library
//! manager, and a declared section whose id is `games` shows it.

use crate::ports::ProviderResult;
use crate::Section;
use serde::{Deserialize, Serialize};

/// How many recently added games a library lists.
pub const RECENT: usize = 10;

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
    /// A [`ProviderError`](crate::ports::ProviderError) when it cannot be
    /// asked or answers something unreadable.
    async fn library(&self) -> ProviderResult<Library>;
}

/// One library, in `GET /api/v1/games`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryEntry {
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
