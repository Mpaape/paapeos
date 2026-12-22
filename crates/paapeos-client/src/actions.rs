//! The action catalog (`/api/v1/actions`, `/api/v1/operations`, ADR 23).
//! Bodies and answers are the contract types of
//! [`paapeos_core::api::actions`]; a refusal comes back as
//! [`ClientError::Action`], with the server's error envelope.

use crate::{decode, describe, Client, ClientError};
use paapeos_core::api::actions::{ActionList, CallAnswer, CallRequest, DryRun, Operation};
use reqwest::Method;
use std::time::Duration;

/// What `POST /api/v1/actions/{id}` answered.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Called {
    /// It ran, or the key's first call is answered (`replayed`).
    Ran(CallAnswer),
    /// What a dry run would do.
    DryRun(DryRun),
}

impl Client {
    /// `GET /api/v1/actions`: every action the server offers now.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn actions(&self) -> Result<ActionList, ClientError> {
        self.get("api/v1/actions").await
    }

    /// `POST /api/v1/actions/{id}`: runs an action, once per `key` (the
    /// `Idempotency-Key`), or only tries it with `request.dry_run`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Action`] when refused.
    pub async fn call_action(
        &self,
        id: &str,
        request: &CallRequest,
        key: Option<&str>,
    ) -> Result<Called, ClientError> {
        self.call_action_within(id, request, key, None).await
    }

    /// [`Client::call_action`], with a time limit of its own for this call.
    pub(crate) async fn call_action_within(
        &self,
        id: &str,
        request: &CallRequest,
        key: Option<&str>,
        limit: Option<Duration>,
    ) -> Result<Called, ClientError> {
        let path = format!("api/v1/actions/{}", crate::apps::encode(id));
        let mut call = self
            .http
            .request(Method::POST, self.url(&path)?)
            .json(request);
        if let Some(key) = key {
            call = call.header("idempotency-key", key);
        }
        if let Some(limit) = limit {
            call = call.timeout(limit);
        }
        let response = call.send().await.map_err(|error| describe(&error, &path))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|error| describe(&error, &path))?;
        // A failed operation is an answer too (502): it carries the
        // operation, which says what happened.
        let operation_failed = status.as_u16() == 502 && text.contains("\"operation\"");
        if !status.is_success() && !operation_failed {
            return Err(ClientError::from_status(status.as_u16(), &path, &text));
        }
        if request.dry_run {
            decode(&path, &text).map(Called::DryRun)
        } else {
            decode(&path, &text).map(Called::Ran)
        }
    }

    /// `GET /api/v1/operations/{id}`: where one of the caller's operations
    /// stands.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Action`] when it is not found.
    pub async fn operation(&self, id: &str) -> Result<Operation, ClientError> {
        self.get(&format!("api/v1/operations/{}", crate::apps::encode(id)))
            .await
    }
}
