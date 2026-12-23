//! The game libraries (ADR 26, ADR 50): read only, each under the time limit.

use crate::{section, Service};
use paapeos_core::games::{
    Game, GameBrowse, GameQuery, GamesView, LibraryEntry, LibraryPage, PLAYED,
};
use paapeos_core::people::Asker;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::studio::photos::Thumbnail;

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

    /// The cover of the game `id` of the library `service`, for `asker`:
    /// `None` when the games are not shown to them, and nothing is read then.
    ///
    /// The inner result is [`ProviderError::NotFound`] when there is no such
    /// library, game or cover.
    pub async fn game_cover_for(
        &self,
        asker: &Asker,
        service: &str,
        id: u64,
    ) -> Option<ProviderResult<Thumbnail>> {
        if !self.household_shows(asker, crate::household::GAMES) {
            return None;
        }
        let Some(library) = self
            .providers
            .games
            .iter()
            .find(|library| library.source == service)
        else {
            return Some(Err(ProviderError::NotFound("no such game library".into())));
        };
        let read = tokio::time::timeout(self.limit, library.cover(id)).await;
        Some(read.unwrap_or_else(|_| {
            Err(ProviderError::Timeout(
                "the game library did not answer in time".into(),
            ))
        }))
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

    /// The game `id` of the library `service`, read now; `NotFound` when
    /// there is no such library here.
    pub(crate) async fn library_game(&self, service: &str, id: u64) -> ProviderResult<Game> {
        let Some(library) = self
            .providers
            .games
            .iter()
            .find(|library| library.source == service)
        else {
            return Err(ProviderError::NotFound("no such game library".into()));
        };
        tokio::time::timeout(self.limit, library.game(id))
            .await
            .unwrap_or_else(|_| {
                Err(ProviderError::Timeout(
                    "the game library did not answer in time".into(),
                ))
            })
    }

    /// Every configured game library, read now.
    pub async fn game_libraries(&self) -> GamesView {
        let reads = self.providers.games.iter().map(|library| async move {
            let (held, played) = futures::future::join(
                section(Some(library.library()), self.limit),
                // One that keeps no such record is as one not configured.
                section(Some(library.recently_played(PLAYED)), self.limit),
            )
            .await;
            LibraryEntry {
                id: library.source.clone(),
                name: library.name(),
                library: held,
                played,
            }
        });
        GamesView {
            libraries: futures::future::join_all(reads).await,
        }
    }
}
