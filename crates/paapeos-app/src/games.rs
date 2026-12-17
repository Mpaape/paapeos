//! The game libraries (ADR 26): read only, each under the time limit.

use crate::{section, Service};
use paapeos_core::games::{GamesView, LibraryEntry};
use paapeos_core::people::Asker;

impl Service {
    /// The game libraries, for `asker`; `None` when they are not shown to
    /// them (ADR 31), and nothing is read then.
    pub async fn game_libraries_for(&self, asker: &Asker) -> Option<GamesView> {
        if !self.household_shows(asker, crate::household::GAMES) {
            return None;
        }
        Some(self.game_libraries().await)
    }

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
