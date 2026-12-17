//! News: what a feed reader has not read yet. Not sensitive (ADR 25).
//!
//! Titles and addresses come from the feeds, written by anyone on the web:
//! they are untrusted data, which the MCP answers mark as such and every
//! front end escapes.

use serde::{Deserialize, Serialize};

/// An unread entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Headline {
    /// Its title.
    pub title: String,
    /// Its address on the web, when it is `http` or `https`.
    pub url: Option<String>,
    /// The feed it came from.
    pub feed: String,
    /// When it was published (RFC 3339), when the reader says.
    pub published: Option<String>,
    /// About how long it takes to read, in minutes, when the reader says.
    pub minutes: Option<u64>,
}

/// One feed and how much of it is unread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedUnread {
    /// The feed's title.
    pub title: String,
    /// The category it is filed under, when it has one.
    pub category: Option<String>,
    /// Entries not read yet.
    pub unread: u64,
}

/// What a feed reader has not read yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct News {
    /// Unread entries in every feed together: the main thing.
    pub unread: u64,
    /// The newest unread entries, newest first.
    pub headlines: Vec<Headline>,
    /// The feeds with unread entries, most unread first.
    pub feeds: Vec<FeedUnread>,
    /// Feeds whose last refreshes failed.
    pub failing: u64,
}
