//! What the API answers about updates, and how it refuses.

use super::policy::{Candidate, Decision, ItemPrefs};
use super::run::Run;
use super::{Advisory, Coverage, InstalledItem};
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

/// How one source did in the last scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceOutcome {
    /// Which (`inventory:<id>`, `registry`, `osv`, `kev`, `epss`,
    /// `image_contents`).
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
