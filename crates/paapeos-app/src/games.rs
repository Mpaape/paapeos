//! The game libraries (ADR 26): read only, each under the time limit.

use crate::{section, Service};
use paapeos_core::games::{GamesView, LibraryEntry};

impl Service {
    /// Every configured game library, read now.
    pub async fn game_libraries(&self) -> GamesView {
        let reads = self.providers.games.iter().map(|library| async move {
            LibraryEntry {
                name: library.name(),
                library: section(Some(library.library()), self.limit).await,
            }
        });
        GamesView {
            libraries: futures::future::join_all(reads).await,
        }
    }
}
