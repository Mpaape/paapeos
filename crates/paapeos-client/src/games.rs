//! The game libraries (`/api/v1/games...`, ADR 26).

use crate::{Client, ClientError};
use paapeos_core::games::GamesView;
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
}
