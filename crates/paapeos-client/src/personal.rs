//! Personal sections (ADR 25): `/api/v1/sections/{id}/data` and
//! `/api/v1/sections/{id}/screen`.

use crate::apps::encode;
use crate::{decode, Client, ClientError, Opened};
use paapeos_core::personal::SectionData;
use paapeos_core::presentation::ui::Screen;
use reqwest::Method;

impl Client {
    /// `GET /api/v1/sections/{id}/data`: what a personal section shows.
    ///
    /// # Errors
    ///
    /// [`ClientError::NotFound`] for no such section, one the caller does
    /// not see (its audience and readers decide), or one that shows nothing
    /// personal; any other [`ClientError`].
    pub async fn section_data(&self, id: &str) -> Result<SectionData, ClientError> {
        self.get(&format!("api/v1/sections/{}/data", encode(id)))
            .await
    }

    /// `GET /api/v1/sections/{id}/screen`: a section's screen, whatever its
    /// status (a screen that says what failed comes with `503`).
    ///
    /// # Errors
    ///
    /// [`ClientError::NotFound`] for no such section, or one the caller does
    /// not see; any [`ClientError`] when the answer is not a screen.
    pub async fn section_screen(&self, id: &str) -> Result<Opened, ClientError> {
        let path = format!("api/v1/sections/{}/screen", encode(id));
        let (status, text) = self.send_with(Method::GET, &path, None, None).await?;
        match serde_json::from_str::<Screen>(&text) {
            Ok(screen) => Ok(Opened {
                status: status.as_u16(),
                screen,
            }),
            Err(_) if !status.is_success() => {
                Err(ClientError::from_status(status.as_u16(), &path, &text))
            }
            Err(_) => decode(&path, &text).map(|screen| Opened {
                status: status.as_u16(),
                screen,
            }),
        }
    }
}
