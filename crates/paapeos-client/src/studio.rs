//! The Studio (`/api/v1/studio/...`, ADR 29). Answers are the contract
//! types of [`paapeos_core::studio`].

use crate::apps::encode;
use crate::{Client, ClientError};
use paapeos_core::presentation::ui::Screen;
use paapeos_core::studio::photos::{PhotoSearch, PhotosView};

impl Client {
    /// `GET /api/v1/studio/ui`: the Studio as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn studio_screen(&self) -> Result<Screen, ClientError> {
        self.get("api/v1/studio/ui").await
    }

    /// `GET /api/v1/studio/photos`: the caller's own photo libraries.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn studio_photos(&self) -> Result<PhotosView, ClientError> {
        self.get("api/v1/studio/photos").await
    }

    /// `GET /api/v1/studio/photos/ui`: the caller's own photos as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn studio_photos_screen(&self) -> Result<Screen, ClientError> {
        self.get("api/v1/studio/photos/ui").await
    }

    /// `GET /api/v1/studio/photos/search?q=`: what the caller's own
    /// libraries find.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; HTTP 422 for an empty or too long search.
    pub async fn studio_photo_search(&self, query: &str) -> Result<PhotoSearch, ClientError> {
        self.get(&format!("api/v1/studio/photos/search?q={}", encode(query)))
            .await
    }

    /// The same search as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn studio_photo_search_screen(&self, query: &str) -> Result<Screen, ClientError> {
        self.get(&format!(
            "api/v1/studio/photos/search?q={}&view=ui",
            encode(query)
        ))
        .await
    }

    /// `GET /api/v1/studio/photos/{service}/{id}/thumbnail`: a small image
    /// of one of the caller's own items, with its media type.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::NotFound`] when it is not the
    /// caller's.
    pub async fn studio_photo_thumbnail(
        &self,
        service: &str,
        id: &str,
    ) -> Result<(String, Vec<u8>), ClientError> {
        self.bytes(&format!(
            "api/v1/studio/photos/{}/{}/thumbnail",
            encode(service),
            encode(id)
        ))
        .await
    }
}
