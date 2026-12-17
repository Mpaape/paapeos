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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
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
    /// Let a new device in through a way into the lab. Gives back a
    /// one-time configuration; refused unless `[network] remote_access`.
    EnrolDevice {
        /// The way in.
        source: String,
        /// The device's name.
        device: String,
    },
    /// Take a device out: it cannot come in any more.
    RevokePeer {
        /// The way in.
        source: String,
        /// The peer's id.
        peer: String,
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
            | NetworkAction::UnlistName { source, .. }
            | NetworkAction::EnrolDevice { source, .. }
            | NetworkAction::RevokePeer { source, .. } => source,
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
            NetworkAction::EnrolDevice { .. } => "network.access.enrol",
            NetworkAction::RevokePeer { .. } => "network.access.revoke",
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
            NetworkAction::EnrolDevice { source, device } => {
                format!("{}: device {}", clean(source), clean(device))
            }
            NetworkAction::RevokePeer { source, peer } => {
                format!("{}: peer {}", clean(source), clean(peer))
            }
        }
    }
}

/// A form of a network service, whose fields complete an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum NetworkForm {
    /// Fields `name` and `answer`: [`NetworkAction::AddRecord`].
    AddRecord,
    /// Fields `name` and `list`: [`NetworkAction::ListName`].
    ListName,
    /// Field `device`: [`NetworkAction::EnrolDevice`].
    EnrolDevice,
    /// A form this build does not know. Refused.
    #[serde(other)]
    Unknown,
}

impl NetworkForm {
    /// The action the form's `fields` (by name) complete for `source`, or
    /// the names of the fields that are missing.
    ///
    /// # Errors
    ///
    /// The fields that are missing or hold a value the form does not offer.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::network::action::NetworkForm;
    /// use std::collections::BTreeMap;
    ///
    /// let mut fields = BTreeMap::new();
    /// fields.insert("name".to_string(), "nas.example.org".to_string());
    /// assert_eq!(NetworkForm::AddRecord.action("dns", &fields).unwrap_err(), vec!["answer"]);
    /// ```
    pub fn action(
        self,
        source: &str,
        fields: &std::collections::BTreeMap<String, String>,
    ) -> Result<NetworkAction, Vec<&'static str>> {
        let field = |name: &'static str| {
            fields
                .get(name)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .ok_or(name)
        };
        let source = source.to_string();
        match self {
            NetworkForm::AddRecord => match (field("name"), field("answer")) {
                (Ok(name), Ok(answer)) => Ok(NetworkAction::AddRecord {
                    source,
                    name,
                    answer,
                }),
                (name, answer) => Err([name.err(), answer.err()].into_iter().flatten().collect()),
            },
            NetworkForm::ListName => {
                let list = match field("list").as_deref() {
                    Ok("allow") => Ok(ListKind::Allow),
                    Ok("block") => Ok(ListKind::Block),
                    _ => Err("list"),
                };
                match (field("name"), list) {
                    (Ok(name), Ok(list)) => Ok(NetworkAction::ListName { source, name, list }),
                    (name, list) => Err([name.err(), list.err()].into_iter().flatten().collect()),
                }
            }
            NetworkForm::EnrolDevice => match field("device") {
                Ok(device) => Ok(NetworkAction::EnrolDevice { source, device }),
                Err(missing) => Err(vec![missing]),
            },
            NetworkForm::Unknown => Err(Vec::new()),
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

/// What an action did: the last audit event written for it, and for an
/// enrolment that succeeded, its one-time configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionAnswer {
    /// The event: refused, failed or succeeded, with the reason. It never
    /// holds a secret.
    pub event: AuditEvent,
    /// The new device's configuration: shown once to the caller, never
    /// stored, logged or audited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enrolment: Option<super::access::Enrolment>,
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
