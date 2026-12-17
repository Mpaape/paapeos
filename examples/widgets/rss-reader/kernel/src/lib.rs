//! `paapeos-core` as the guide [Build a native widget] leaves it: the
//! whole core, plus the domain types of step 2 and the port of step 4.
//!
//! The adapter crate next to this one depends on it under the name
//! `paapeos_core`, so the adapter of step 5 compiles here exactly as it is
//! written in the guide. A test of that crate checks that every snippet the
//! guide marks as compiled is in these files, word for word.
//!
//! [Build a native widget]: ../../../docs/how-to/build-a-native-widget.md

pub use paapeos_core::*;

/// The core's domain types, and the types of step 2.
pub mod model {
    pub use paapeos_core::model::*;
    use serde::{Deserialize, Serialize};

    /// One feed of an RSS reader and how many of its entries are unread.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Feed {
        /// The feed's title, as the reader shows it.
        pub title: String,
        /// The category the feed is filed under, when it has one.
        pub category: Option<String>,
        /// The site the feed belongs to.
        pub site_url: Option<String>,
        /// Entries not read yet.
        pub unread: u64,
    }

    /// What an RSS reader has not read yet.
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Feeds {
        /// The feeds with unread entries, most unread first.
        pub items: Vec<Feed>,
        /// Unread entries in all feeds together.
        pub unread: u64,
    }
}

/// The core's ports, and the port of step 4.
pub mod ports {
    use crate::model::Feeds;
    use async_trait::async_trait;
    pub use paapeos_core::ports::*;

    /// An RSS reader: how many entries of each feed are unread.
    #[async_trait]
    pub trait FeedProvider: Send + Sync {
        /// Human-readable name of the reader, shown as the heading.
        fn name(&self) -> String;

        /// The feeds with unread entries, most unread first, and the total.
        ///
        /// # Errors
        ///
        /// A [`ProviderError`] when the reader cannot be asked.
        async fn feeds(&self) -> ProviderResult<Feeds>;
    }
}
