//! The network services (`/api/v1/network/...`, ADR 28). Bodies and
//! answers are the contract types of [`paapeos_core::network`].

use crate::apps::encode;
use crate::{Client, ClientError};
use paapeos_core::network::{
    AccessView, ActionAnswer, ActionRequest, FilterDetail, FirewallView, QueryEntry,
};
use reqwest::Method;
use serde::Deserialize;

/// What an action answered, and with which HTTP status.
#[derive(Debug, Clone)]
pub struct NetworkOutcome {
    /// The HTTP status: 200 done, 403 refused, 502 failed at the service.
    pub status: u16,
    /// The answer: the last audit event written for the action.
    pub answer: ActionAnswer,
}

#[derive(Deserialize)]
struct Queries {
    queries: Vec<QueryEntry>,
}

impl Client {
    /// `GET /api/v1/network/filters/{id}`: one DNS filter in detail.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::NotFound`] for an unknown id.
    pub async fn network_filter(&self, id: &str) -> Result<FilterDetail, ClientError> {
        self.get(&format!("api/v1/network/filters/{}", encode(id)))
            .await
    }

    /// `GET /api/v1/network/firewalls/{id}`: one firewall, read only.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::NotFound`] for an unknown id.
    pub async fn network_firewall(&self, id: &str) -> Result<FirewallView, ClientError> {
        self.get(&format!("api/v1/network/firewalls/{}", encode(id)))
            .await
    }

    /// `GET /api/v1/network/access/{id}`: one way in, its devices and
    /// whether it can work from outside.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::NotFound`] for an unknown id.
    pub async fn network_access(&self, id: &str) -> Result<AccessView, ClientError> {
        self.get(&format!("api/v1/network/access/{}", encode(id)))
            .await
    }

    /// `GET /api/v1/network/filters/{id}/queries`: what each device asked
    /// for. Needs an operator's token and `[network] query_log` on the
    /// server.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::NotFound`] while the query log
    /// is off.
    pub async fn network_queries(
        &self,
        id: &str,
        limit: usize,
    ) -> Result<Vec<QueryEntry>, ClientError> {
        let answer: Queries = self
            .get(&format!(
                "api/v1/network/filters/{}/queries?limit={limit}",
                encode(id)
            ))
            .await?;
        Ok(answer.queries)
    }

    /// `POST /api/v1/network/actions`: carries out an action. Returns the
    /// answer whatever its status: a refusal is an answer too.
    ///
    /// # Errors
    ///
    /// [`ClientError::Unauthorized`] without a token, and any error that
    /// left no audit event (too many actions, no audit log).
    pub async fn network_act(
        &self,
        request: &ActionRequest,
    ) -> Result<NetworkOutcome, ClientError> {
        let path = "api/v1/network/actions";
        let body = serde_json::to_value(request)
            .map_err(|error| ClientError::Config(format!("cannot encode the body: {error}")))?;
        let (status, text) = self.send(Method::POST, path, Some(&body)).await?;
        match serde_json::from_str::<ActionAnswer>(&text) {
            Ok(answer) => Ok(NetworkOutcome {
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
