//! The bodies of the apps, sections, events and notifications routes
//! (`/api/v1/apps/installed`, `/api/v1/sections`, `/api/v1/events`,
//! `/api/v1/notifications`).

use crate::apps::{AppId, Grants, InstalledApp, LocalId, ManifestRevision};
use crate::events::{Notification, Topic};
use crate::model::AuditEvent;
use crate::presentation::ui::Target;
use crate::sections::SectionDeclaration;
use serde::{Deserialize, Serialize};

/// Why a call about apps was refused, as a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AppRefusalKind {
    /// The caller may not do this: only an operator installs or changes apps
    /// and runs an action that is not for members.
    Forbidden,
    /// Installing apps is off (`[app_platform] enabled = false`).
    Off,
    /// The request or the manifest breaks a rule; `field` names which.
    Invalid,
    /// No app, widget, action or capability of that name.
    NotFound,
    /// Someone changed the app first, it is installed already, or the
    /// update is not newer.
    Conflict,
    /// The app's address is not in `[app_platform] allowed_hosts`.
    HostNotAllowed,
    /// The app did not answer, or answered something that is not valid.
    Unreachable,
    /// The app is disabled.
    Disabled,
    /// The operator did not grant this to the app.
    NotGranted,
    /// The app does not offer this (its entry kind or levels).
    NotOffered,
    /// Too many actions in a short time.
    TooMany,
    /// A file is larger than the action takes.
    TooLarge,
    /// A file is of a kind the action does not take.
    NotAccepted,
    /// A kind this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl AppRefusalKind {
    /// The kind's name in the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            AppRefusalKind::Forbidden => "forbidden",
            AppRefusalKind::Off => "off",
            AppRefusalKind::Invalid => "invalid",
            AppRefusalKind::NotFound => "not_found",
            AppRefusalKind::Conflict => "conflict",
            AppRefusalKind::HostNotAllowed => "host_not_allowed",
            AppRefusalKind::Unreachable => "unreachable",
            AppRefusalKind::Disabled => "disabled",
            AppRefusalKind::NotGranted => "not_granted",
            AppRefusalKind::NotOffered => "not_offered",
            AppRefusalKind::TooMany => "too_many",
            AppRefusalKind::TooLarge => "too_large",
            AppRefusalKind::NotAccepted => "not_accepted",
            AppRefusalKind::Unknown => "unknown",
        }
    }
}

/// The body of a refused call about apps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRefusal {
    /// Why, as a word.
    pub kind: AppRefusalKind,
    /// Why, as a sentence for people. Never a secret.
    pub message: String,
    /// The field of the request or the manifest at fault, such as
    /// `app.section` or `grants.actions[0]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

impl AppRefusal {
    /// A refusal without a field.
    #[must_use]
    pub fn new(kind: AppRefusalKind, message: impl Into<String>) -> AppRefusal {
        AppRefusal {
            kind,
            message: message.into(),
            field: None,
        }
    }
}

impl std::fmt::Display for AppRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// `POST /api/v1/apps/installed`: install an app.
///
/// An `http` app is installed from its address (`endpoint`): the server
/// reads the manifest the app serves. A `link` or `native` app is installed
/// from its manifest file (`manifest`, as TOML). Nothing is granted that is
/// not in `grants`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallRequest {
    /// The address of an `http` app, such as `http://192.0.2.40:8080`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// The manifest of a `link` or `native` app, as TOML.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest: Option<String>,
    /// What the operator grants.
    #[serde(default)]
    pub grants: Grants,
    /// For a `native` app: the id of the `[[services]]` entry it talks to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// Install it disabled; enabled when absent.
    #[serde(default)]
    pub disabled: bool,
}

/// `PUT /api/v1/apps/installed/{id}`: update an app.
///
/// With `grants` and no `manifest`, only the grants change: the app is not
/// asked and its manifest is kept, so an operator can always narrow what an
/// app may do, even when the app is down or no longer fits the
/// installation. Otherwise the manifest is read again (from an `http` app's
/// address, or from `manifest` for the others): a newer version replaces
/// the installed one, and keeps only the grants it still asks for unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateRequest {
    /// The new manifest of a `link` or `native` app, as TOML.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest: Option<String>,
    /// What the operator grants now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grants: Option<Grants>,
}

/// The answer to an install: the app, and the secret it shares with the
/// server. The secret is shown this once; the operator gives it to the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installed {
    /// The app as installed.
    pub app: InstalledApp,
    /// The shared secret.
    pub secret: String,
}

/// `GET /api/v1/apps/installed`: every installed app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppList {
    /// Whether operators may install apps (`[app_platform] enabled`).
    pub enabled: bool,
    /// The installed apps, by id; empty until an operator installs one.
    pub apps: Vec<InstalledApp>,
}

/// `POST /api/v1/notifications/read`: which notification to mark read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarkRead {
    /// The notification's id; every one when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
}

/// `GET /api/v1/apps/installed/{id}`: one app and every manifest it was
/// installed with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppDetail {
    /// The app.
    pub app: InstalledApp,
    /// Its manifest revisions, oldest first.
    pub manifests: Vec<ManifestRevision>,
}

/// One request of an installed app waiting for the person (ADR 87): an
/// unresolved event declared with `attention = true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRequest {
    /// The app that asks.
    pub app: AppId,
    /// Its name in the reader's language.
    pub name: String,
    /// What is asked, as clean text.
    pub text: String,
    /// Since when, as an RFC 3339 timestamp in UTC.
    pub since: String,
    /// Where it opens in the app, when it has a screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
    /// The address of that place, for front ends that follow no target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// `GET /api/v1/apps/requests`: the installed apps' requests that wait for
/// the caller, in the reader's language.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRequestList {
    /// The requests, oldest first.
    pub requests: Vec<AppRequest>,
}

/// `POST /api/v1/apps/installed/{id}/actions/{action}`: the parameters.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionRequest {
    /// The values, by parameter name.
    #[serde(default)]
    pub params: serde_json::Map<String, serde_json::Value>,
}

/// The answer to an app's action: the audit record written last, and the
/// app's own words, when it answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionDone {
    /// The audit record of the outcome.
    pub event: AuditEvent,
    /// What the app said, cut and cleaned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The declared parameter that the app says a failure is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<LocalId>,
    /// Whether the app said how it went: `false` when it could not be asked
    /// or understood, so nobody knows whether it was carried out.
    #[serde(default)]
    pub answered: bool,
}

/// One result of `GET /api/v1/apps/search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    /// The app that answered.
    pub app: AppId,
    /// The kind of result, as the app declares it.
    pub kind: LocalId,
    /// Its title.
    pub title: String,
    /// One more line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Where it is, `http` or `https`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The app's screen it is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<LocalId>,
    /// The place it opens, when that is a screen of the app's own (ADR 87).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
}

/// The answer of `GET /api/v1/apps/search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResults {
    /// The results, app by app.
    pub hits: Vec<SearchHit>,
    /// The apps that could not be asked, with why.
    pub failed: Vec<SearchFailure>,
}

/// An app that could not answer a search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchFailure {
    /// The app.
    pub app: AppId,
    /// Why, for people.
    pub message: String,
}

/// `GET /api/v1/sections`: every section, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sections {
    /// The sections.
    pub sections: Vec<SectionDeclaration>,
}

/// `GET /api/v1/notifications`: the caller's newest notifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationList {
    /// Newest first.
    pub notifications: Vec<Notification>,
    /// How many are unread, in all.
    pub unread: u64,
}

/// `GET` and `PUT /api/v1/notifications/subscriptions`: the topics.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscriptions {
    /// The topics, such as `health` or `app:personal-finance`.
    pub topics: Vec<Topic>,
}

/// The answer to marking notifications read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marked {
    /// How many changed.
    pub marked: u64,
}
