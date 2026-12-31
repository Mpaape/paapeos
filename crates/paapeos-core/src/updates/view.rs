//! What the API answers about updates, and how it refuses.

use super::index::{Entry, Fit};
use super::policy::{Candidate, Decision, ItemPrefs};
use super::ports::Trust;
use super::run::Run;
use super::{same_reference, Advisory, Coverage, ImageRef, Installed, InstalledItem, ItemRef};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One item as the last scan left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ItemStatus {
    /// What is installed.
    pub installed: InstalledItem,
    /// What it could become, when something newer is allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<Candidate>,
    /// Whether the candidate works with this server.
    #[serde(default)]
    pub fit: Fit,
    /// The advisories that affect what is installed. **Outside text.**
    #[serde(default)]
    pub advisories: Vec<Advisory>,
    /// The names of those the candidate fixes, when known.
    #[serde(default)]
    pub fixes: Vec<String>,
    /// Whether, and how, its vulnerabilities were checked.
    pub coverage: Coverage,
    /// Whether a newer version was looked for, or why not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newer_error: Option<String>,
    /// When, and why.
    pub decision: Decision,
    /// When it will be applied, for an automatic decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<u64>,
    /// Whether something here can apply it.
    pub appliable: bool,
    /// Whether its change is proposed in git instead.
    pub managed: bool,
    /// A person's choices.
    #[serde(default)]
    pub prefs: ItemPrefs,
}

impl ItemStatus {
    /// Whether its candidate names the same image reference as what is
    /// installed, with one digest cut short: such an item is not an update.
    #[must_use]
    pub fn candidate_is_same(&self) -> bool {
        let Some(candidate) = &self.candidate else {
            return false;
        };
        let Installed::Image { image, running } = &self.installed.installed else {
            return false;
        };
        let tag = image.tag_or_latest();
        let installed = match image.digest.as_deref().or(running.as_deref()) {
            Some(digest) => format!("{tag}@{digest}"),
            None => tag.to_string(),
        };
        let version = candidate.version.as_str();
        let (version_tag, version_digest) = match version.split_once('@') {
            Some((tag, digest)) => (tag, Some(digest)),
            None => (version, None),
        };
        // A full target has the whole digest; fall back to the version when
        // the target is empty or does not belong to the version shown.
        let from_target = candidate
            .target
            .parse::<ImageRef>()
            .ok()
            .filter(|target| target.tag_or_latest() == version_tag)
            .map(|target| {
                let tag = target.tag_or_latest().to_string();
                let digest = target.digest.unwrap_or_default();
                if digest.is_empty() {
                    tag
                } else {
                    format!("{tag}@{digest}")
                }
            });
        let candidate = from_target.unwrap_or_else(|| match version_digest {
            Some(digest) => format!("{version_tag}@{digest}"),
            None => version_tag.to_string(),
        });
        same_reference(&installed, &candidate)
    }
}

/// How one source did in the last scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceOutcome {
    /// Which (`inventory:<id>`, `index:<id>`, `registry`, `osv`, `kev`,
    /// `epss`, `image_contents`).
    pub name: String,
    /// Whether it answered.
    pub ok: bool,
    /// What went wrong, when it did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// The last scan.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Scan {
    /// When it ended.
    pub at: u64,
    /// Every item.
    pub items: Vec<ItemStatus>,
    /// How each source did.
    pub sources: Vec<SourceOutcome>,
}

/// `GET /api/v1/updates`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Overview {
    /// Whether updates are on (read-only at least).
    pub enabled: bool,
    /// Whether they may be applied.
    pub apply: bool,
    /// Why applying is stopped, when it is (a failure in the window).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
    /// The next monthly window: start and end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<(u64, u64)>,
    /// The next quiet night: start and end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub night: Option<(u64, u64)>,
    /// The last scan; `None` before the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan: Option<Scan>,
    /// The run going on now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<Run>,
    /// The indexes of apps and programs this server looks at (ADR 59).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub indexes: Vec<IndexView>,
}

/// One index this server looks at, as its last good read left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IndexView {
    /// Its id.
    pub id: String,
    /// Its name in English, its id until it was read. **Outside text.**
    pub name: String,
    /// Where it is read from; empty for the project's until it was read.
    pub address: String,
    /// Why it is believed; `None` until it was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<Trust>,
    /// When it was last looked at, read or not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub looked_at: Option<u64>,
    /// Why the last look took nothing, when it did not; what is listed is
    /// then what an earlier one read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Whether a person added it, and may remove it; the others are in the
    /// configuration.
    #[serde(default)]
    pub added: bool,
    /// What it lists.
    #[serde(default)]
    pub entries: Vec<EntryView>,
}

/// One entry of an index, and what this server has of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntryView {
    /// The entry. Its texts are **outside text**.
    pub entry: Entry,
    /// Whether it works with this server.
    #[serde(default)]
    pub fit: Fit,
    /// The item that came from this entry, when one is installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<ItemRef>,
    /// The version of that item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<String>,
}

/// Why a call was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RefusalKind {
    /// `[updates]` is off.
    Disabled,
    /// `[updates] apply` is off.
    ReadOnly,
    /// Only an operator may.
    Forbidden,
    /// Too many actions in a short time.
    TooMany,
    /// No such item, run or version.
    NotFound,
    /// The request is wrong.
    Invalid,
    /// Not now: another run, the item or the lab is not ready.
    Conflict,
    /// Something it needs cannot be reached.
    Unavailable,
    /// A kind this build does not know.
    #[serde(other)]
    Unknown,
}

impl RefusalKind {
    /// Its name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            RefusalKind::Disabled => "disabled",
            RefusalKind::ReadOnly => "read_only",
            RefusalKind::Forbidden => "forbidden",
            RefusalKind::TooMany => "too_many",
            RefusalKind::NotFound => "not_found",
            RefusalKind::Invalid => "invalid",
            RefusalKind::Conflict => "conflict",
            RefusalKind::Unavailable => "unavailable",
            RefusalKind::Unknown => "unknown",
        }
    }
}

/// A refusal: `{error, kind, message}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Refusal {
    /// The message again, for older clients.
    pub error: String,
    /// What kind.
    pub kind: RefusalKind,
    /// In a sentence.
    pub message: String,
}

impl Refusal {
    /// A refusal of `kind`.
    #[must_use]
    pub fn new(kind: RefusalKind, message: impl Into<String>) -> Refusal {
        let message = message.into();
        Refusal {
            error: message.clone(),
            kind,
            message,
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Refusal {}
