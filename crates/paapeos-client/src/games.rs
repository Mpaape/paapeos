//! The game libraries and the gaming computers (`/api/v1/games...`, ADR 26,
//! ADR 50).

use crate::{Client, ClientError};
use paapeos_core::games::{GameBrowse, GameQuery, GamesView, TelevisionsView};
use paapeos_core::gaming::{ComputersView, GamesToPlay};
use paapeos_core::presentation::ui::Screen;

impl Client {
    /// `GET /api/v1/games`: every game library.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn games(&self) -> Result<GamesView, ClientError> {
        self.get("api/v1/games").await
    }

    /// `GET /api/v1/games/ui`: the libraries as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn games_screen(&self) -> Result<Screen, ClientError> {
        self.get("api/v1/games/ui").await
    }

    /// `GET /api/v1/games/play`: the games of the gaming computers, each
    /// with the one it would be played on now.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn games_to_play(&self) -> Result<GamesToPlay, ClientError> {
        self.get("api/v1/games/play").await
    }

    /// `GET /api/v1/games/computers`: every gaming computer.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn gaming_computers(&self) -> Result<ComputersView, ClientError> {
        self.get("api/v1/games/computers").await
    }

    /// `GET /api/v1/games/computers/ui`: the computers as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn gaming_computers_screen(&self) -> Result<Screen, ClientError> {
        self.get("api/v1/games/computers/ui").await
    }

    /// `GET /api/v1/games/televisions`: the televisions the caller may send
    /// a game to.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn games_televisions(&self) -> Result<TelevisionsView, ClientError> {
        self.get("api/v1/games/televisions").await
    }

    /// `GET /api/v1/games/library`: the page of games each library finds.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn games_library(&self, query: &GameQuery) -> Result<GameBrowse, ClientError> {
        self.get(&format!("api/v1/games/library{}", query_string(query)))
            .await
    }

    /// `GET /api/v1/games/library/ui`: what a search found, as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn games_library_screen(&self, query: &GameQuery) -> Result<Screen, ClientError> {
        self.get(&format!("api/v1/games/library/ui{}", query_string(query)))
            .await
    }

    /// `GET /api/v1/games/{service}/{id}/cover`: the cover the library
    /// holds of a game, with its media type.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::NotFound`] when there is none.
    pub async fn game_cover(
        &self,
        service: &str,
        id: u64,
    ) -> Result<(String, Vec<u8>), ClientError> {
        self.bytes(&format!(
            "api/v1/games/{}/{id}/cover",
            crate::apps::encode(service)
        ))
        .await
    }
}

/// `query` as the parameters of a path, `?` included; nothing for the plain
/// first page.
fn query_string(query: &GameQuery) -> String {
    let mut pairs = Vec::new();
    if let Some(search) = &query.search {
        pairs.push(format!("search={}", crate::apps::encode(search)));
    }
    if let Some(platform) = &query.platform {
        pairs.push(format!("platform={}", crate::apps::encode(platform)));
    }
    if query.favourites {
        pairs.push("favourites=true".to_string());
    }
    if query.playable {
        pairs.push("playable=true".to_string());
    }
    if query.offset > 0 {
        pairs.push(format!("offset={}", query.offset));
    }
    if let Some(limit) = query.limit {
        pairs.push(format!("limit={limit}"));
    }
    if pairs.is_empty() {
        return String::new();
    }
    format!("?{}", pairs.join("&"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_becomes_a_query_string() {
        assert_eq!(query_string(&GameQuery::default()), "");
        let query = GameQuery {
            search: Some("ratchet & clank".into()),
            platform: Some("ps2".into()),
            favourites: true,
            playable: true,
            offset: 30,
            limit: Some(5),
        };
        assert_eq!(
            query_string(&query),
            "?search=ratchet%20%26%20clank&platform=ps2&favourites=true&playable=true&offset=30&limit=5"
        );
    }
}
