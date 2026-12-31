//! Apps as installed things: the manifest contract (ADR 13), what an
//! installation keeps about each app, and what an operator grants it.
//!
//! - [`Manifest`]: what an app declares — identity, section, icon, the
//!   service it talks to ([`Entry`]), the permissions it asks for and its
//!   integration levels.
//! - [`InstalledApp`]: what the store keeps once an operator installed it:
//!   the manifest, its state, what was granted, where it answers.
//! - [`Grants`]: what the app may do. Nothing is granted by default, and a
//!   grant is never more than the manifest asked for.
//!
//! The use cases (`paapeos-app`) enforce every grant; the clients never do.

mod call;
pub mod exact;
mod manifest;
mod place;
mod version;

pub use call::{
    app_action_id, is_app_action, is_own_id, ExactProblem, Given, NotOwnCall, ParamProblem,
    BLOCKS_MAX, BUTTONS_MAX, COLUMNS_MAX, FIELD_PREFIX, FORMS_MAX, HANDLE_MAX, OPTIONS_MAX,
    OPTION_MAX, ROWS_MAX,
};
pub use manifest::{
    is_web_url, ActionDeclaration, AppInfo, AuditName, BlockKind, Entry, EventDeclaration,
    HealthCheck, Installation, Level, Manifest, ManifestError, ManifestRule, NotifyMode,
    OptionsFrom, Param, ParamKind, ParamWhen, Permissions, Placement, SearchDeclaration, Severity,
    Translations, Widget, ACTIONS_MAX, AUTHORS_MAX, CAPABILITIES_MAX, CHOICES_MAX, EVENTS_MAX,
    FILE_MEGABYTES_MAX, MANIFEST_MAX_BYTES, MANIFEST_VERSIONS, PARAMS_MAX, PROTOCOL, WIDGETS_MAX,
};
pub use place::{item, NotOwnPlace, ITEM_MAX, PLACES_MAX, PLACE_TITLE_MAX};
pub use version::{Identifier, Requirement, Version, VersionError};

use crate::model::Health;
use crate::sections::is_slug;
use crate::service::Capability;
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// The id of an app, such as `personal-finance`: a
/// [slug](crate::sections::is_slug), unique in an installation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, schemars::JsonSchema)]
#[serde(transparent)]
pub struct AppId(String);

impl AppId {
    /// The id, when `text` is a slug.
    ///
    /// # Errors
    ///
    /// A [`ManifestError`] about `app.id` when it is not.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::apps::AppId;
    ///
    /// assert!(AppId::new("rss-reader").is_ok());
    /// assert!(AppId::new("../etc").is_err());
    /// ```
    pub fn new(text: &str) -> Result<AppId, ManifestError> {
        if is_slug(text) {
            Ok(AppId(text.to_string()))
        } else {
            Err(ManifestError::new(
                "app.id",
                ManifestRule::OneOf(
                    "a lowercase letter, then lowercase letters, digits and '-', 2 to 32 characters",
                ),
            ))
        }
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AppId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for AppId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<AppId, D::Error> {
        let text = String::deserialize(deserializer)?;
        AppId::new(&text).map_err(serde::de::Error::custom)
    }
}

/// An id that is only unique inside one manifest (a widget, an action, a
/// parameter, an event, a screen, a choice, a kind of search result): a
/// lowercase letter, then lowercase letters, digits and `_`, at most 32
/// characters.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, schemars::JsonSchema)]
#[serde(transparent)]
pub struct LocalId(String);

impl LocalId {
    /// The id, when `text` follows the rule.
    ///
    /// # Errors
    ///
    /// [`ManifestRule::OneOf`] about `id` when it does not.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::apps::LocalId;
    ///
    /// assert!(LocalId::new("mark_paid").is_ok());
    /// assert!(LocalId::new("Mark-Paid").is_err());
    /// ```
    pub fn new(text: &str) -> Result<LocalId, ManifestError> {
        let bytes = text.as_bytes();
        let valid = (1..=32).contains(&bytes.len())
            && bytes[0].is_ascii_lowercase()
            && bytes
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_');
        if valid {
            Ok(LocalId(text.to_string()))
        } else {
            Err(ManifestError::new(
                "id",
                ManifestRule::OneOf(
                    "a lowercase letter, then lowercase letters, digits and '_', at most 32 characters",
                ),
            ))
        }
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for LocalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for LocalId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<LocalId, D::Error> {
        let text = String::deserialize(deserializer)?;
        LocalId::new(&text).map_err(serde::de::Error::custom)
    }
}

/// Whether an installed app is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppState {
    /// Shown, checked and asked.
    Enabled,
    /// Kept, but never contacted nor shown.
    Disabled,
    /// A state this build does not know, read from a newer server; taken as
    /// not enabled.
    #[serde(other)]
    Unknown,
}

/// What an operator granted an app. Denied by default: an empty grant lets
/// the app read nothing, run no action and notify nobody.
///
/// # Examples
///
/// ```
/// use paapeos_core::apps::Grants;
///
/// let nothing = Grants::default();
/// assert!(nothing.reads.is_empty() && nothing.actions.is_empty() && !nothing.notify);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grants {
    /// Capabilities of the core the app may read back.
    #[serde(default)]
    pub reads: Vec<Capability>,
    /// The app's actions an operator may run.
    #[serde(default)]
    pub actions: Vec<LocalId>,
    /// Whether the app's events may become notifications.
    #[serde(default)]
    pub notify: bool,
}

impl Grants {
    /// Everything the manifest asks for.
    #[must_use]
    pub fn all(manifest: &Manifest) -> Grants {
        Grants {
            reads: manifest.permissions.reads.clone(),
            actions: manifest.actions.iter().map(|a| a.id.clone()).collect(),
            notify: manifest.permissions.notify,
        }
    }

    /// Checks that every grant is something the manifest asks for.
    ///
    /// # Errors
    ///
    /// A [`ManifestError`] naming the grant (`grants.reads[0]`,
    /// `grants.actions[1]`, `grants.notify`) that the manifest does not ask
    /// for, or that is repeated.
    pub fn check(&self, manifest: &Manifest) -> Result<(), ManifestError> {
        for (index, capability) in self.reads.iter().enumerate() {
            let field = format!("grants.reads[{index}]");
            if self.reads[..index].contains(capability) {
                return Err(ManifestError::new(field, ManifestRule::Duplicate));
            }
            if !manifest.permissions.reads.contains(capability) {
                return Err(ManifestError::new(
                    field,
                    ManifestRule::OneOf("a capability in permissions.reads"),
                ));
            }
        }
        for (index, action) in self.actions.iter().enumerate() {
            let field = format!("grants.actions[{index}]");
            if self.actions[..index].contains(action) {
                return Err(ManifestError::new(field, ManifestRule::Duplicate));
            }
            if manifest.action(action.as_str()).is_none() {
                return Err(ManifestError::new(
                    field,
                    ManifestRule::OneOf("the id of one of the manifest's [[actions]]"),
                ));
            }
        }
        if self.notify && !manifest.permissions.notify {
            return Err(ManifestError::new(
                "grants.notify",
                ManifestRule::LevelNeeds("permissions.notify = true in the manifest"),
            ));
        }
        Ok(())
    }

    /// The grants an update to `new` keeps without the operator saying so:
    /// only what `new` still asks for **unchanged** from `old`. An update
    /// never widens what a grant covers:
    ///
    /// - a read is kept while `new` still asks for it;
    /// - an action is kept only when its terms are the same in both
    ///   manifests: who it is for (its role, its audience and the app's own
    ///   audience), what a person is told (its label and its question, in
    ///   every language) and what it does (its parameters, audit name,
    ///   `danger`, `undo` and `personal`);
    /// - `notify` is kept only when every event `new` declares `opt_in` was
    ///   declared `opt_in` in `old` with the same severity.
    ///
    /// Anything else needs the operator to grant it again.
    #[must_use]
    pub fn kept_for(&self, old: &Manifest, new: &Manifest) -> Grants {
        let same_terms = |id: &LocalId| match (old.action(id.as_str()), new.action(id.as_str())) {
            (Some(before), Some(after)) => {
                // The two are of the same id, so this is every other key: one
                // added later is a term too.
                old.app.audience == new.app.audience && before == after
            }
            _ => false,
        };
        let opt_in_kept = new
            .events
            .iter()
            .filter(|event| event.notify == NotifyMode::OptIn)
            .all(|event| {
                old.event(event.id.as_str()).is_some_and(|before| {
                    before.notify == NotifyMode::OptIn && before.severity == event.severity
                })
            });
        Grants {
            reads: self
                .reads
                .iter()
                .filter(|c| new.permissions.reads.contains(c))
                .copied()
                .collect(),
            actions: self
                .actions
                .iter()
                .filter(|a| same_terms(a))
                .cloned()
                .collect(),
            notify: self.notify && new.permissions.notify && opt_in_kept,
        }
    }

    /// Whether the app may read `capability`.
    #[must_use]
    pub fn may_read(&self, capability: Capability) -> bool {
        self.reads.contains(&capability)
    }

    /// Whether the app's action `id` may run.
    #[must_use]
    pub fn may_run(&self, id: &str) -> bool {
        self.actions.iter().any(|action| action.as_str() == id)
    }

    /// The ids of the actions `manifest` declares that these grants do not
    /// include, in the manifest's order.
    #[must_use]
    pub fn ungranted(&self, manifest: &Manifest) -> Vec<LocalId> {
        manifest
            .actions
            .iter()
            .filter(|action| !self.may_run(action.id.as_str()))
            .map(|action| action.id.clone())
            .collect()
    }
}

/// What the store keeps about one installed app. Its secret is kept apart
/// ([`AppRecord`]) and never served.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledApp {
    /// The manifest in use.
    pub manifest: Manifest,
    /// Whether it is used.
    pub state: AppState,
    /// What the operator granted.
    pub grants: Grants,
    /// The actions the manifest declares that were not granted when it was
    /// installed or last changed, in the manifest's order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ungranted: Vec<LocalId>,
    /// For an `http` entry, the address it answers at, as the operator gave
    /// it (`http://192.0.2.40:8080`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// For a `native` entry, the id of the `[[services]]` entry it talks
    /// to, when the operator named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// Who installed it, as the audit log names them.
    pub installed_by: String,
    /// When it was installed, unix seconds.
    pub installed_at: u64,
    /// When it last changed, unix seconds.
    pub updated_at: u64,
    /// Counts every change, from 1; the store refuses a write made over an
    /// older revision.
    pub revision: u64,
    /// The last health check's verdict; `None` before the first, or for an
    /// app without the `health` level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<Health>,
    /// Where the core stopped reading the app's events: the `next` cursor
    /// the app last returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub events_cursor: Option<String>,
    /// The index it was installed from; `None` when it was installed by
    /// hand, and then no index offers it a newer version (ADR 59).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
}

/// Which entry of which index an app was installed from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    /// The index's id.
    pub index: String,
    /// The address it was read from.
    pub address: String,
    /// The [digest](crate::updates::index::Entry::digest) of the entry, 64
    /// hexadecimal digits.
    pub digest: String,
}

impl InstalledApp {
    /// The app's id.
    #[must_use]
    pub fn id(&self) -> &AppId {
        &self.manifest.app.id
    }

    /// Whether it is enabled.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.state == AppState::Enabled
    }
}

/// An installed app and the secret it shares with the core: the core sends
/// it as `Authorization: Bearer` to the app, and the app sends it to read
/// back what it was granted. Created at install, shown once.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRecord {
    /// The app.
    pub app: InstalledApp,
    /// The shared secret.
    pub secret: String,
}

impl fmt::Debug for AppRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppRecord")
            .field("app", &self.app)
            .field("secret", &"<redacted>")
            .finish()
    }
}

/// One revision of an app's manifest, as the store keeps them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestRevision {
    /// The revision of the app it was installed at.
    pub revision: u64,
    /// The app's version in it.
    pub version: Version,
    /// When it was installed, unix seconds.
    pub at: u64,
    /// The manifest.
    pub manifest: Manifest,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_ids_follow_their_rule() {
        for good in ["a", "mark_paid", "x9"] {
            assert!(LocalId::new(good).is_ok(), "{good}");
        }
        for bad in ["", "A", "9a", "mark-paid", "a b", &"a".repeat(33)] {
            assert!(LocalId::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn ungranted_lists_the_declared_actions_without_a_grant() {
        let manifest = Manifest::from_toml(include_str!("manifest/fixtures/http.toml")).unwrap();
        let ids = |grants: &Grants| -> Vec<String> {
            grants
                .ungranted(&manifest)
                .into_iter()
                .map(|id| id.to_string())
                .collect()
        };
        assert_eq!(ids(&Grants::default()), ["mark_paid", "archive"]);
        let one = Grants {
            actions: vec![LocalId::new("archive").unwrap()],
            ..Grants::default()
        };
        assert_eq!(ids(&one), ["mark_paid"]);
        assert!(ids(&Grants::all(&manifest)).is_empty());
    }

    #[test]
    fn a_record_never_prints_its_secret() {
        let manifest = Manifest::from_toml(include_str!("manifest/fixtures/link.toml")).unwrap();
        let record = AppRecord {
            app: InstalledApp {
                manifest,
                state: AppState::Enabled,
                grants: Grants::default(),
                ungranted: Vec::new(),
                endpoint: None,
                service: None,
                installed_by: "owner".to_string(),
                installed_at: 1,
                updated_at: 1,
                revision: 1,
                health: None,
                events_cursor: None,
                origin: None,
            },
            secret: "s3cret-value".to_string(),
        };
        assert!(!format!("{record:?}").contains("s3cret-value"));
    }
}
