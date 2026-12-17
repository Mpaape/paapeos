//! The caller's own messages (`/api/v1/messages...`, ADR 26). A refusal
//! comes back as [`ClientError`] with the status and the server's sentence.

use crate::apps::encode;
use crate::{Client, ClientError};
use paapeos_core::messages::{MessagesView, ReadRequest, Replied, ReplyRequest, Thread};
use paapeos_core::presentation::ui::Screen;
use reqwest::Method;

impl Client {
    /// `GET /api/v1/messages`: the caller's own inboxes.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn messages(&self) -> Result<MessagesView, ClientError> {
        self.get("api/v1/messages").await
    }

    /// `GET /api/v1/messages/ui`: the caller's messages as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn messages_screen(&self) -> Result<Screen, ClientError> {
        self.get("api/v1/messages/ui").await
    }

    /// `GET /api/v1/messages/{inbox}/thread`: one conversation.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn conversation(
        &self,
        inbox: &str,
        conversation: &str,
    ) -> Result<Thread, ClientError> {
        self.get(&format!(
            "api/v1/messages/{}/thread?conversation={}",
            encode(inbox),
            encode(conversation)
        ))
        .await
    }

    /// `GET /api/v1/messages/{inbox}/thread/ui`: one conversation as a
    /// screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn conversation_screen(
        &self,
        inbox: &str,
        conversation: &str,
    ) -> Result<Screen, ClientError> {
        self.get(&format!(
            "api/v1/messages/{}/thread/ui?conversation={}",
            encode(inbox),
            encode(conversation)
        ))
        .await
    }

    /// `POST /api/v1/messages/{inbox}/read`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn mark_conversation_read(
        &self,
        inbox: &str,
        request: &ReadRequest,
    ) -> Result<(), ClientError> {
        let path = format!("api/v1/messages/{}/read", encode(inbox));
        let body = serde_json::to_value(request)
            .map_err(|error| ClientError::Config(format!("cannot encode the body: {error}")))?;
        let (status, text) = self.send(Method::POST, &path, Some(&body)).await?;
        if status.is_success() {
            Ok(())
        } else {
            Err(ClientError::from_status(status.as_u16(), &path, &text))
        }
    }

    /// `POST /api/v1/messages/{inbox}/reply`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn reply_in(
        &self,
        inbox: &str,
        request: &ReplyRequest,
    ) -> Result<Replied, ClientError> {
        self.send_json(
            Method::POST,
            &format!("api/v1/messages/{}/reply", encode(inbox)),
            Some(request),
        )
        .await
    }
}
