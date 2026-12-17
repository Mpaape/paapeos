//! What changes a network service: one action per request, always
//! confirmed by the caller and audited by the use case.

use crate::model::AuditEvent;
use serde::{Deserialize, Serialize};

use super::filter::ListKind;

/// The shortest pause of filtering, in minutes.
pub const PAUSE_MIN_MINUTES: u32 = 1;
/// The longest pause of filtering, in minutes: one day. Filtering always
/// comes back by itself.
pub const PAUSE_MAX_MINUTES: u32 = 24 * 60;

/// One action on a network service, by the id of its source.
///
/// In JSON, `{"action": "pause_filtering", "source": "dns", "minutes": 15}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
#[non_exhaustive]
pub enum NetworkAction {
    /// Stop blocking for a while; it comes back by itself.
    PauseFiltering {
        /// The filter.
        source: String,
        /// For how long, from 1 to 1440 minutes.
        minutes: u32,
    },
    /// Block again now.
    ResumeFiltering {
        /// The filter.
        source: String,
    },
    /// Answer a name with an address of the lab.
    AddRecord {
        /// The filter.
        source: String,
        /// The name.
        name: String,
        /// The IP address it answers.
        answer: String,
    },
    /// Stop answering a name the filter answered itself.
    RemoveRecord {
        /// The filter.
        source: String,
        /// The name.
        name: String,
        /// The IP address it answered.
        answer: String,
    },
    /// Allow or block a name, whatever the lists say.
    ListName {
        /// The filter.
        source: String,
        /// The name.
        name: String,
        /// `allow` or `block`.
        list: ListKind,
    },
    /// Take a name off the allow and block lists.
    UnlistName {
        /// The filter.
        source: String,
        /// The name.
        name: String,
    },
}

impl NetworkAction {
    /// The source the action is on.
    #[must_use]
    pub fn source(&self) -> &str {
        match self {
            NetworkAction::PauseFiltering { source, .. }
            | NetworkAction::ResumeFiltering { source }
            | NetworkAction::AddRecord { source, .. }
            | NetworkAction::RemoveRecord { source, .. }
            | NetworkAction::ListName { source, .. }
            | NetworkAction::UnlistName { source, .. } => source,
        }
    }

    /// The name the audit log records, such as `network.filter.pause`.
    #[must_use]
    pub fn audit_name(&self) -> &'static str {
        match self {
            NetworkAction::PauseFiltering { .. } => "network.filter.pause",
            NetworkAction::ResumeFiltering { .. } => "network.filter.resume",
            NetworkAction::AddRecord { .. } => "network.record.add",
            NetworkAction::RemoveRecord { .. } => "network.record.remove",
            NetworkAction::ListName { .. } => "network.name.list",
            NetworkAction::UnlistName { .. } => "network.name.unlist",
        }
    }

    /// What it is asked on, for the audit log: the source and the values,
    /// never a secret and never anything from a query log.
    #[must_use]
    pub fn audit_target(&self) -> String {
        let clean = |text: &str| text.escape_default().to_string();
        match self {
            NetworkAction::PauseFiltering { source, minutes } => {
                format!("{} for {minutes} min", clean(source))
            }
            NetworkAction::ResumeFiltering { source } => clean(source),
            NetworkAction::AddRecord {
                source,
                name,
                answer,
            }
            | NetworkAction::RemoveRecord {
                source,
                name,
                answer,
            } => format!("{}: {} -> {}", clean(source), clean(name), clean(answer)),
            NetworkAction::ListName { source, name, list } => {
                format!("{}: {} {}", clean(source), list.slug(), clean(name))
            }
            NetworkAction::UnlistName { source, name } => {
                format!("{}: {}", clean(source), clean(name))
            }
        }
    }
}

/// `POST /api/v1/network/actions`: an action, and the caller's word that
/// they mean it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionRequest {
    /// What to do.
    pub action: NetworkAction,
    /// `true` when the person (or the agent's owner) confirmed it. An
    /// action without it is refused, and the refusal is audited.
    #[serde(default)]
    pub confirm: bool,
}

/// What an action did: the last audit event written for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionAnswer {
    /// The event: refused, failed or succeeded, with the reason.
    pub event: AuditEvent,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_reads_from_its_tag_and_refuses_unknown_keys() {
        let request: ActionRequest = serde_json::from_str(
            r#"{"action": {"action": "pause_filtering", "source": "dns", "minutes": 15}, "confirm": true}"#,
        )
        .unwrap();
        assert_eq!(request.action.source(), "dns");
        assert!(request.confirm);
        assert!(serde_json::from_str::<NetworkAction>(
            r#"{"action": "pause_filtering", "source": "dns", "minutes": 15, "client": "x"}"#
        )
        .is_err());
        let unconfirmed: ActionRequest =
            serde_json::from_str(r#"{"action": {"action": "resume_filtering", "source": "dns"}}"#)
                .unwrap();
        assert!(!unconfirmed.confirm);
    }

    #[test]
    fn the_audit_target_escapes_control_characters() {
        let action = NetworkAction::ListName {
            source: "dns".into(),
            name: "a\nb".into(),
            list: ListKind::Block,
        };
        assert_eq!(action.audit_target(), "dns: block a\\nb");
    }
}
