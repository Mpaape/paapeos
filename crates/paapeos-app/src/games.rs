//! The game libraries (ADR 26, ADR 50): read only, each under the time limit.

use crate::{section, Service};
use paapeos_core::games::{GameBrowse, GameQuery, GamesView, LibraryEntry, LibraryPage};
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

    /// What `query` finds in every library, for `asker`: `None` when the
    /// games are not shown to them, and nothing is read then.
    ///
    /// The `Ok` of the inner result carries one outcome per library; its
    /// `Err` says why the query itself is refused
    /// ([`GameQuery::bounded`]), and no library is asked.
    pub async fn browse_games_for(
        &self,
        asker: &Asker,
        query: GameQuery,
    ) -> Option<Result<GameBrowse, &'static str>> {
        if !self.household_shows(asker, crate::household::GAMES) {
            return None;
        }
        Some(match query.bounded() {
            Ok(query) => Ok(self.browse_games(&query).await),
            Err(why) => Err(why),
        })
    }

    async fn browse_games(&self, query: &GameQuery) -> GameBrowse {
        let reads = self.providers.games.iter().map(|library| async move {
            LibraryPage {
                id: library.source.clone(),
                name: library.name(),
                page: section(Some(library.browse(query)), self.limit).await,
            }
        });
        GameBrowse {
            libraries: futures::future::join_all(reads).await,
        }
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
