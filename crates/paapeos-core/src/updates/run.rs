//! The journal of one update, and what a restart does with a run it finds
//! unfinished.
//!
//! A run is written to the store before each of its steps, so a server
//! that stops at any point finds the step it was in:
//!
//! ```text
//! planned → checked → snapshotting → applying → verifying → succeeded
//!                                        │            └→ restoring → restored
//!                                        └→ failed (nothing changed)
//! ```
//!
//! [`recover`] says what to do with each step, given what the item runs
//! now; no run is ever left in a step that is not one of these.

use super::{ItemHealth, ItemRef};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Where a run stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Written, nothing done.
    Planned,
    /// The lab and the item were healthy.
    Checked,
    /// A snapshot is being taken.
    Snapshotting,
    /// The change is being made.
    Applying,
    /// The change was accepted; its health is being watched.
    Verifying,
    /// It got worse; the previous version is being put back.
    Restoring,
    /// Done, and healthy.
    Succeeded,
    /// Put back, and healthy again.
    Restored,
    /// Proposed as a change request where the item is declared.
    Proposed,
    /// Ended with nothing changed.
    Failed,
    /// Not started: the lab or the item was unhealthy, or a rule refused.
    Skipped,
    /// The previous version could not be put back healthy: a person must
    /// look. Stops every update until resumed.
    Broken,
}

impl Run {
    /// What putting it back writes.
    #[must_use]
    pub fn previous(&self) -> &str {
        self.restore.as_deref().unwrap_or(&self.from)
    }
}

impl RunState {
    /// Whether it has ended.
    #[must_use]
    pub fn ended(self) -> bool {
        matches!(
            self,
            RunState::Succeeded
                | RunState::Restored
                | RunState::Proposed
                | RunState::Failed
                | RunState::Skipped
                | RunState::Broken
        )
    }

    /// Whether its end stops the window.
    #[must_use]
    pub fn stops_the_window(self) -> bool {
        matches!(self, RunState::Restored | RunState::Broken)
    }

    /// Its name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            RunState::Planned => "planned",
            RunState::Checked => "checked",
            RunState::Snapshotting => "snapshotting",
            RunState::Applying => "applying",
            RunState::Verifying => "verifying",
            RunState::Restoring => "restoring",
            RunState::Succeeded => "succeeded",
            RunState::Restored => "restored",
            RunState::Proposed => "proposed",
            RunState::Failed => "failed",
            RunState::Skipped => "skipped",
            RunState::Broken => "broken",
        }
    }
}

/// Why a run started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Trigger {
    /// At a quiet night, for something urgent.
    Night,
    /// At the monthly window.
    Window,
    /// A person asked.
    Person {
        /// Who.
        name: String,
    },
    /// A person asked to put the previous version back.
    Return {
        /// Who.
        name: String,
    },
}

/// One update of one item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Run {
    /// `run-` and a number, larger for a later run.
    pub id: String,
    /// The item.
    pub item: ItemRef,
    /// What it ran, as declared: what tells whether it changed since.
    pub from: String,
    /// What putting it back writes, when it is not `from`: the tag it ran
    /// pinned to the digest it ran, so a tag that moved since does not
    /// bring back something else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore: Option<String>,
    /// What it is changed to, exactly.
    pub to: String,
    /// The version people read.
    pub version: String,
    /// Where it stands.
    pub state: RunState,
    /// Why it started.
    pub trigger: Trigger,
    /// When it started.
    pub started: u64,
    /// When it last changed.
    pub updated: u64,
    /// Until when its health is watched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<u64>,
    /// Its health before the change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<ItemHealth>,
    /// The snapshot taken before, when one was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
    /// The change request, when it was proposed in git.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<String>,
    /// The advisories it fixes, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixes: Vec<String>,
    /// What happened, in a few words, when it did not succeed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// What a restart does with a run it finds unfinished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recovery {
    /// End it as failed: nothing was changed.
    Abandon,
    /// Watch the change's health again, from now.
    Verify,
    /// Put the previous version back.
    Restore,
}

/// What to do with `run` when the item runs `current` (as declared, exactly)
/// now; `None` when the run has ended.
///
/// # Examples
///
/// ```
/// use paapeos_core::updates::run::{recover, Recovery, RunState};
///
/// assert_eq!(recover(RunState::Applying, "a:2", "a:1", "a:2"), Some(Recovery::Verify));
/// assert_eq!(recover(RunState::Applying, "a:1", "a:1", "a:2"), Some(Recovery::Abandon));
/// assert_eq!(recover(RunState::Applying, "a:3", "a:1", "a:2"), Some(Recovery::Restore));
/// assert_eq!(recover(RunState::Restoring, "a:2", "a:1", "a:2"), Some(Recovery::Restore));
/// assert_eq!(recover(RunState::Succeeded, "a:2", "a:1", "a:2"), None);
/// ```
#[must_use]
pub fn recover(state: RunState, current: &str, from: &str, to: &str) -> Option<Recovery> {
    match state {
        RunState::Planned | RunState::Checked | RunState::Snapshotting => {
            if current == from {
                Some(Recovery::Abandon)
            } else {
                Some(Recovery::Restore)
            }
        }
        RunState::Applying | RunState::Verifying => {
            if current == to {
                Some(Recovery::Verify)
            } else if current == from {
                Some(Recovery::Abandon)
            } else {
                Some(Recovery::Restore)
            }
        }
        RunState::Restoring => Some(Recovery::Restore),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_unfinished_state_has_a_way_out() {
        for state in [
            RunState::Planned,
            RunState::Checked,
            RunState::Snapshotting,
            RunState::Applying,
            RunState::Verifying,
            RunState::Restoring,
        ] {
            assert!(!state.ended());
            for current in ["a:1", "a:2", "a:9"] {
                assert!(recover(state, current, "a:1", "a:2").is_some());
            }
        }
        assert_eq!(
            recover(RunState::Verifying, "a:1", "a:1", "a:2"),
            Some(Recovery::Abandon)
        );
        assert_eq!(
            recover(RunState::Snapshotting, "a:9", "a:1", "a:2"),
            Some(Recovery::Restore),
            "someone else changed it: put back what the run found"
        );
        assert!(RunState::Restored.stops_the_window());
        assert!(!RunState::Failed.stops_the_window());
    }
}
