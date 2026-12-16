//! The communications layer (`/api/v1/comms/...`, ADR 18). Bodies and
//! answers are the contract types of [`paapeos_core::api::comms`].
//!
//! A call that is refused comes back as [`ClientError::CommsRefused`],
//! with the refusal's kind.

use crate::apps::encode;
use crate::{Client, ClientError};
use paapeos_core::api::comms::{ChannelList, OutboxList, Published, TestRequest};
use paapeos_core::comms::{Delivery, DeliveryId, Message, Recipient};
use reqwest::Method;

impl Client {
    /// `GET /api/v1/comms/channels`: the channels and what their attempts
    /// did.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn comms_channels(&self) -> Result<ChannelList, ClientError> {
        self.get("api/v1/comms/channels").await
    }

    /// `GET /api/v1/comms/outbox`: deliveries, newest first, only those in
    /// `state` when given, below `before` when given.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn comms_outbox(
        &self,
        state: Option<&str>,
        before: Option<DeliveryId>,
        limit: usize,
    ) -> Result<OutboxList, ClientError> {
        let mut path = format!("api/v1/comms/outbox?limit={limit}");
        if let Some(state) = state {
            path.push_str(&format!("&state={}", encode(state)));
        }
        if let Some(before) = before {
            path.push_str(&format!("&before={before}"));
        }
        self.get(&path).await
    }

    /// `POST /api/v1/comms/send`: sends a message, routed by the server's
    /// `[comms]`. Needs an operator's token.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::CommsRefused`] when refused.
    pub async fn comms_send(&self, message: &Message) -> Result<Published, ClientError> {
        self.send_json(Method::POST, "api/v1/comms/send", Some(message))
            .await
    }

    /// `POST /api/v1/comms/test`: a test message through one channel.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::CommsRefused`] when refused.
    pub async fn comms_test(
        &self,
        channel: &str,
        recipient: Option<Recipient>,
    ) -> Result<Published, ClientError> {
        let request = TestRequest {
            channel: channel.to_string(),
            recipient,
        };
        self.send_json(Method::POST, "api/v1/comms/test", Some(&request))
            .await
    }

    /// `POST /api/v1/comms/outbox/{id}/retry`: sends a dead or uncertain
    /// delivery again.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::CommsRefused`] when refused.
    pub async fn comms_retry(&self, id: DeliveryId) -> Result<Delivery, ClientError> {
        self.send_json::<(), Delivery>(
            Method::POST,
            &format!("api/v1/comms/outbox/{id}/retry"),
            None,
        )
        .await
    }
}
