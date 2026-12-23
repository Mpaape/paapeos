//! Opening the places a screen leads to (`POST /api/v1/ui/open`) and
//! running its commands and forms (`POST /api/v1/commands`).

use crate::{decode, Client, ClientError};
use paapeos_core::api::commands::{CommandAnswer, CommandRequest};
use paapeos_core::presentation::ui::{Command, Screen, Target};
use reqwest::Method;
use std::collections::BTreeMap;

/// What the server answered to a command: its HTTP status (`200`, `422`
/// for a form to fill in again, `403`...) and what to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Ran {
    /// The HTTP status: how it went.
    pub status: u16,
    /// What to draw: a place to go to, or a screen.
    pub answer: CommandAnswer,
}

impl Ran {
    /// Whether the command was carried out (a `2xx` status).
    #[must_use]
    pub fn succeeded(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// A place's screen, with the HTTP status that says how it went.
#[derive(Debug, Clone, PartialEq)]
pub struct Opened {
    /// `200`, or `403` for a form the caller may not use, `404` for what
    /// does not exist: there is a screen to draw either way.
    pub status: u16,
    /// The screen.
    pub screen: Screen,
}

impl Client {
    /// `POST /api/v1/ui/open`: the screen of a place a card or a cell leads
    /// to, sent back as the screen carried it.
    ///
    /// # Errors
    ///
    /// [`ClientError::NotFound`] for a place this server does not know; any
    /// [`ClientError`] when the answer is not a screen.
    pub async fn open(&self, target: &Target) -> Result<Opened, ClientError> {
        let path = "api/v1/ui/open";
        let body = serde_json::to_value(target)
            .map_err(|error| ClientError::Config(format!("cannot encode the place: {error}")))?;
        let (status, text) = self
            .send_with(Method::POST, path, Some(&body), None)
            .await?;
        match serde_json::from_str::<Screen>(&text) {
            Ok(screen) => Ok(Opened {
                status: status.as_u16(),
                screen,
            }),
            Err(_) if !status.is_success() => {
                Err(ClientError::from_status(status.as_u16(), path, &text))
            }
            Err(_) => decode(path, &text).map(|screen| Opened {
                status: status.as_u16(),
                screen,
            }),
        }
    }

    /// `POST /api/v1/commands`: runs a command a screen carried (a button,
    /// or a form's submit with its `fields` by name). The answer comes back
    /// whatever its status, since a form with mistakes or a refusal is a
    /// screen to draw like any other.
    ///
    /// # Errors
    ///
    /// [`ClientError::Unauthorized`] without a token; any other
    /// [`ClientError`] when the answer is not a [`CommandAnswer`] (a server
    /// before 0.10, or a body it did not take).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use paapeos_client::{Client, ClientConfig};
    /// use paapeos_core::api::commands::CommandAnswer;
    /// use paapeos_core::presentation::ui::{Command, Screen, Target};
    /// use std::collections::BTreeMap;
    ///
    /// # async fn run() -> Result<(), paapeos_client::ClientError> {
    /// let client = Client::new(ClientConfig::new("http://192.0.2.10:8080")?.with_token("pe_..."))?;
    /// let ran = client.run_command(&Command::CreateEnrolment, &BTreeMap::new()).await?;
    /// match ran.answer {
    ///     CommandAnswer::Done { target, .. } => println!("go to {target:?}"),
    ///     CommandAnswer::Screen { screen } => println!("draw {} blocks", screen.blocks.len()),
    ///     _ => println!("show the current screen again"),
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn run_command(
        &self,
        command: &Command,
        fields: &BTreeMap<String, String>,
    ) -> Result<Ran, ClientError> {
        let path = "api/v1/commands";
        let request = CommandRequest {
            command: command.clone(),
            fields: fields.clone(),
        };
        let body = serde_json::to_value(&request)
            .map_err(|error| ClientError::Config(format!("cannot encode the command: {error}")))?;
        let (status, text) = self
            .send_with(Method::POST, path, Some(&body), None)
            .await?;
        match serde_json::from_str::<CommandAnswer>(&text) {
            Ok(answer) => Ok(Ran {
                status: status.as_u16(),
                answer,
            }),
            Err(_) if !status.is_success() => {
                Err(ClientError::from_status(status.as_u16(), path, &text))
            }
            Err(_) => decode(path, &text).map(|answer| Ran {
                status: status.as_u16(),
                answer,
            }),
        }
    }
}
