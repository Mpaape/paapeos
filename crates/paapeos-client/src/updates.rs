//! Updates (`/api/v1/updates...`, ADR 34). Reads only: every action is in
//! the catalog, through [`Client::updates_action`].

use crate::actions::Called;
use crate::{Client, ClientError};
use paapeos_core::api::actions::{CallAnswer, CallRequest};
use paapeos_core::presentation::ui::Screen;
use paapeos_core::updates::index::{Offer, Offers};
use paapeos_core::updates::run::Run;
use paapeos_core::updates::view::Overview;
use serde_json::{Map, Value};
use std::time::Duration;

/// How long keeping a program may take: the server downloads it first.
const KEEP_LIMIT: Duration = Duration::from_secs(60 * 60);

impl Client {
    /// `GET /api/v1/updates`: where updates stand, with the last scan.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn updates(&self) -> Result<Overview, ClientError> {
        self.get("api/v1/updates").await
    }

    /// `GET /api/v1/updates/ui`: the same as a screen.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn updates_screen(&self) -> Result<Screen, ClientError> {
        self.get("api/v1/updates/ui").await
    }

    /// `GET /api/v1/updates/runs`: the runs, newest first; only `item`'s
    /// when given.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn updates_runs(
        &self,
        item: Option<&str>,
        limit: usize,
    ) -> Result<Vec<Run>, ClientError> {
        let mut path = format!("api/v1/updates/runs?limit={limit}");
        if let Some(item) = item {
            path.push_str("&item=");
            path.push_str(&crate::apps::encode(item));
        }
        self.get(&path).await
    }

    /// `GET /api/v1/updates/programs`: the programs the server keeps for the
    /// house's devices.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn offers(&self) -> Result<Offers, ClientError> {
        self.get("api/v1/updates/programs").await
    }

    /// `GET /api/v1/updates/programs/{key}`: one of them.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::NotFound`] when it is not kept.
    pub async fn offer(&self, key: &str) -> Result<Offer, ClientError> {
        self.get(&format!(
            "api/v1/updates/programs/{}",
            crate::apps::encode(key)
        ))
        .await
    }

    /// Runs the updates action `id` (`updates_apply`, ...) of the catalog
    /// with `arguments`. `updates_keep` may take as long as its download.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::Action`] when refused.
    pub async fn updates_action(
        &self,
        id: &str,
        arguments: Map<String, Value>,
    ) -> Result<CallAnswer, ClientError> {
        let request = CallRequest {
            arguments,
            dry_run: false,
        };
        let limit = (id == "updates_keep").then_some(KEEP_LIMIT);
        match self.call_action_within(id, &request, None, limit).await? {
            Called::Ran(answer) => Ok(answer),
            _ => Err(ClientError::Decode {
                path: format!("api/v1/actions/{id}"),
                message: "a dry run answered".to_string(),
            }),
        }
    }
}
