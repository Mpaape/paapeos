//! Updates (`/api/v1/updates...`, ADR 32). Reads only: every action is in
//! the catalog, through [`Client::updates_action`].

use crate::actions::Called;
use crate::{Client, ClientError};
use paapeos_core::api::actions::{CallAnswer, CallRequest};
use paapeos_core::presentation::ui::Screen;
use paapeos_core::updates::run::Run;
use paapeos_core::updates::view::Overview;
use serde_json::{Map, Value};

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

    /// Runs the updates action `id` (`updates_apply`, ...) of the catalog
    /// with `arguments`.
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
        match self.call_action(id, &request, None).await? {
            Called::Ran(answer) => Ok(answer),
            _ => Err(ClientError::Decode {
                path: format!("api/v1/actions/{id}"),
                message: "a dry run answered".to_string(),
            }),
        }
    }
}
