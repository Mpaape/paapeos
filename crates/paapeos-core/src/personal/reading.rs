//! Reading: the books, comics and manga in progress in a reading server,
//! and its libraries. Not sensitive (ADR 25): a section that shows it is
//! seen as the built-in modules are, unless its owner narrows it.

use serde::{Deserialize, Serialize};

/// What a library holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ShelfKind {
    /// Books.
    Books,
    /// Comics.
    Comics,
    /// Manga.
    Manga,
    /// Light novels.
    LightNovels,
    /// Images.
    Images,
    /// A kind this build does not know.
    #[serde(other)]
    Unknown,
}

impl ShelfKind {
    /// Its name in the JSON API and in translations (`reading.kind.<slug>`).
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            ShelfKind::Books => "books",
            ShelfKind::Comics => "comics",
            ShelfKind::Manga => "manga",
            ShelfKind::LightNovels => "light_novels",
            ShelfKind::Images => "images",
            ShelfKind::Unknown => "unknown",
        }
    }
}

/// One library of the reading server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shelf {
    /// Its name.
    pub name: String,
    /// What it holds.
    pub kind: ShelfKind,
}

/// A title being read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reading {
    /// Its name.
    pub name: String,
    /// The library it is in, when the server says.
    pub library: Option<String>,
    /// Pages read.
    pub pages_read: u64,
    /// Pages in all; 0 when unknown.
    pub pages: u64,
    /// When it was last read, as the server wrote it (RFC 3339), when it
    /// says.
    pub last_read: Option<String>,
}

impl Reading {
    /// How far through it is, from 0 to 100; `None` without a page count.
    #[must_use]
    pub fn percent(&self) -> Option<u8> {
        (self.pages > 0).then(|| {
            let read = self.pages_read.min(self.pages);
            u8::try_from(read * 100 / self.pages).unwrap_or(100)
        })
    }
}

/// What is being read, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    /// The titles in progress, most recently read first.
    pub reading: Vec<Reading>,
    /// The libraries the reader may see.
    pub shelves: Vec<Shelf>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_whole_percent_and_never_above_100() {
        let mut title = Reading {
            name: "A".into(),
            library: None,
            pages_read: 1,
            pages: 3,
            last_read: None,
        };
        assert_eq!(title.percent(), Some(33));
        title.pages_read = 9;
        assert_eq!(title.percent(), Some(100));
        title.pages = 0;
        assert_eq!(title.percent(), None);
    }
}
