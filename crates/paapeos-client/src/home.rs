//! The smart home (`/api/v1/home...`, ADR 26).

use crate::{Client, ClientError};
use paapeos_core::home::{HomeActionRequest, HomeAnswer, HomeView};
use paapeos_core::presentation::ui::Screen;
use reqwest::Method;

/// What an action on a device came to, with the HTTP status: `200` done,
/// `409` waiting for a confirmation, `403` refused, `502` the home server
/// failed.
#[derive(Debug, Clone, PartialEq)]
pub struct HomeActed {
    /// The HTTP status.
    pub status: u16,
    /// The answer.
    pub answer: HomeAnswer,
}

impl Client {
    /// `GET /api/v1/home`: the home, with what this token may do.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn home(&self) -> Result<HomeView, ClientError> {
        self.get("api/v1/home").await
    }

    /// `GET /api/v1/home/ui`: the home as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn home_screen(&self) -> Result<Screen, ClientError> {
        self.get("api/v1/home/ui").await
    }

    /// `POST /api/v1/home/actions`: an action on one device. A refusal
    /// comes back as an answer, not an error.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`] when the server answers something else.
    pub async fn home_act(&self, request: &HomeActionRequest) -> Result<HomeActed, ClientError> {
        let path = "api/v1/home/actions";
        let body = serde_json::to_value(request).map_err(|error| ClientError::Decode {
            path: path.into(),
            message: error.to_string(),
        })?;
        let (status, text) = self.send(Method::POST, path, Some(&body)).await?;
        match serde_json::from_str::<HomeAnswer>(&text) {
            Ok(answer) => Ok(HomeActed {
                status: status.as_u16(),
                answer,
            }),
            Err(_) if !status.is_success() => {
                Err(ClientError::from_status(status.as_u16(), path, &text))
            }
            Err(error) => Err(ClientError::Decode {
                path: path.into(),
                message: error.to_string(),
            }),
        }
    }
}
