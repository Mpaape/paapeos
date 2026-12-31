//! Apps, sections, events and notifications (`/api/v1/apps/...`,
//! `/api/v1/sections`, `/api/v1/events`, `/api/v1/notifications`). Bodies
//! and answers are the contract types of [`paapeos_core::api::apps`].
//!
//! A call that is refused comes back as [`ClientError::AppRefused`], with
//! the refusal's kind and, for a manifest that breaks a rule, the field.

use crate::{decode, Client, ClientError};
use paapeos_core::api::apps::{
    ActionDone, ActionRequest, AppDetail, AppList, AppRequestList, InstallRequest, Installed,
    MarkRead, Marked, NotificationList, SearchResults, Sections, Subscriptions, UpdateRequest,
};
use paapeos_core::apps::InstalledApp;
use paapeos_core::events::{EventPage, Topic};
use paapeos_core::presentation::ui::Screen;
use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::Serialize;

/// Percent-encodes a path segment or a query value.
pub(crate) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

impl Client {
    pub(crate) async fn send_json<B: Serialize, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<T, ClientError> {
        let body = body
            .map(serde_json::to_value)
            .transpose()
            .map_err(|error| ClientError::Config(format!("cannot encode the body: {error}")))?;
        let text = self.text_with(method, path, body.as_ref(), None).await?;
        decode(path, &text)
    }

    /// `GET /api/v1/sections`: every section, in order.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn sections(&self) -> Result<Sections, ClientError> {
        self.get("api/v1/sections").await
    }

    /// `GET /api/v1/menu`: the caller's menu (ADR 92): the places they
    /// are shown, in few groups, as they arranged them. A server from before
    /// it answers [`ClientError::NotFound`].
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn menu(&self) -> Result<paapeos_core::shell::menu::MenuView, ClientError> {
        self.get("api/v1/menu").await
    }

    /// `GET /api/v1/sections/{id}/apps`: the apps of a section, as blocks.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn section_apps(&self, id: &str) -> Result<Screen, ClientError> {
        self.get(&format!("api/v1/sections/{}/apps", encode(id)))
            .await
    }

    /// `GET /api/v1/apps/installed`: every installed app.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn installed_apps(&self) -> Result<AppList, ClientError> {
        self.get("api/v1/apps/installed").await
    }

    /// `GET /api/v1/apps/installed/{id}`: one app and its manifests.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn installed_app(&self, id: &str) -> Result<AppDetail, ClientError> {
        self.get(&format!("api/v1/apps/installed/{}", encode(id)))
            .await
    }

    /// `POST /api/v1/apps/installed`: installs an app; the answer holds its
    /// secret, shown this once.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::AppRefused`] when refused.
    pub async fn install_app(&self, request: &InstallRequest) -> Result<Installed, ClientError> {
        self.send_json(Method::POST, "api/v1/apps/installed", Some(request))
            .await
    }

    /// `PUT /api/v1/apps/installed/{id}`: updates an app.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::AppRefused`] when refused.
    pub async fn update_app(
        &self,
        id: &str,
        request: &UpdateRequest,
    ) -> Result<InstalledApp, ClientError> {
        self.send_json(
            Method::PUT,
            &format!("api/v1/apps/installed/{}", encode(id)),
            Some(request),
        )
        .await
    }

    /// `DELETE /api/v1/apps/installed/{id}`: removes an app.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::AppRefused`] when refused.
    pub async fn remove_app(&self, id: &str) -> Result<(), ClientError> {
        self.text_with(
            Method::DELETE,
            &format!("api/v1/apps/installed/{}", encode(id)),
            None,
            None,
        )
        .await
        .map(|_| ())
    }

    /// `POST /api/v1/apps/installed/{id}/enable` or `/disable`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::AppRefused`] when refused.
    pub async fn set_app_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<InstalledApp, ClientError> {
        let verb = if enabled { "enable" } else { "disable" };
        self.send_json::<(), _>(
            Method::POST,
            &format!("api/v1/apps/installed/{}/{verb}", encode(id)),
            None,
        )
        .await
    }

    /// `GET /api/v1/apps/installed/{id}/screens/{widget}`: one widget.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::AppRefused`] when refused.
    pub async fn app_screen(&self, id: &str, widget: &str) -> Result<Screen, ClientError> {
        self.get(&format!(
            "api/v1/apps/installed/{}/screens/{}",
            encode(id),
            encode(widget)
        ))
        .await
    }

    /// `POST /api/v1/apps/installed/{id}/actions/{action}`: runs an action.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::AppRefused`] when refused.
    pub async fn run_app_action(
        &self,
        id: &str,
        action: &str,
        request: &ActionRequest,
    ) -> Result<ActionDone, ClientError> {
        self.send_json(
            Method::POST,
            &format!(
                "api/v1/apps/installed/{}/actions/{}",
                encode(id),
                encode(action)
            ),
            Some(request),
        )
        .await
    }

    /// `GET /api/v1/apps/search?q=`: asks every app that offers search.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn search_apps(&self, query: &str) -> Result<SearchResults, ClientError> {
        self.get(&format!("api/v1/apps/search?q={}", encode(query)))
            .await
    }

    /// `GET /api/v1/apps/requests`: the installed apps' requests waiting for
    /// the caller.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn app_requests(&self) -> Result<AppRequestList, ClientError> {
        self.get("api/v1/apps/requests").await
    }

    /// `GET /api/v1/events?after=&limit=`: a page of the event log.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn events(&self, after: u64, limit: usize) -> Result<EventPage, ClientError> {
        self.get(&format!("api/v1/events?after={after}&limit={limit}"))
            .await
    }

    /// `GET /api/v1/notifications`: the caller's notifications.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn notifications(&self, unread: bool) -> Result<NotificationList, ClientError> {
        self.get(&format!("api/v1/notifications?unread={unread}"))
            .await
    }

    /// `POST /api/v1/notifications/read`: marks one notification read, or
    /// every one.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn mark_read(&self, id: Option<u64>) -> Result<Marked, ClientError> {
        self.send_json(
            Method::POST,
            "api/v1/notifications/read",
            Some(&MarkRead { id }),
        )
        .await
    }

    /// `GET /api/v1/notifications/subscriptions`.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`].
    pub async fn subscriptions(&self) -> Result<Subscriptions, ClientError> {
        self.get("api/v1/notifications/subscriptions").await
    }

    /// `PUT /api/v1/notifications/subscriptions`: replaces the topics.
    ///
    /// # Errors
    ///
    /// Any [`ClientError`]; [`ClientError::AppRefused`] when refused.
    pub async fn subscribe(&self, topics: Vec<Topic>) -> Result<Subscriptions, ClientError> {
        self.send_json(
            Method::PUT,
            "api/v1/notifications/subscriptions",
            Some(&Subscriptions { topics }),
        )
        .await
    }
}
