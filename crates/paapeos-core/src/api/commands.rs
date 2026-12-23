//! Running a screen's command or form from any front end:
//! `POST /api/v1/commands`.
//!
//! A screen built for a caller who may act carries [`Command`]s: a button
//! in a table cell, or the submit of a [`Block::Form`](crate::presentation::ui::Block::Form).
//! A front end that draws screens sends the command back as it got it,
//! with the form's fields by name, and draws the answer: either the place
//! to go to now ([`CommandAnswer::Done`]), or a screen to show
//! ([`CommandAnswer::Screen`]): the form again with what is wrong, a
//! result to read once (a new enrolment token), or why it was refused. The
//! use case checks the role and audits, as for every action; the front end
//! holds no rule of its own.

use crate::presentation::ui::{Command, Screen, Target};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// `POST /api/v1/commands`: one command, and the form's fields.
///
/// # Examples
///
/// ```
/// use paapeos_core::api::commands::CommandRequest;
/// use paapeos_core::presentation::ui::Command;
///
/// let request: CommandRequest = serde_json::from_value(serde_json::json!({
///     "command": { "action": "cancel_task", "task": 7 }
/// }))?;
/// assert!(matches!(request.command, Command::CancelTask { .. }));
/// assert!(request.fields.is_empty());
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandRequest {
    /// The command, as the screen carried it.
    pub command: Command,
    /// The form's fields by name, as typed; none for a button.
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
}

/// What running a command gave. The HTTP status says how it went (`200`,
/// `422` for a form to fill in again, `403`, `404`, `409`...); the body is
/// always one of these, so a front end draws it whatever the status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
#[non_exhaustive]
pub enum CommandAnswer {
    /// It was done: show this place now (it shows what changed).
    Done {
        /// Where to go.
        target: Target,
        /// What the action said about it, in the caller's language, when
        /// it said something: a front end shows it once.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    /// Show this screen: a form again with what is wrong, a result to read
    /// once, or a refusal.
    Screen {
        /// The screen, translated into the caller's language.
        screen: Screen,
    },
    /// An outcome this build does not know, sent by a newer server: show
    /// the current screen again.
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Module;

    #[test]
    fn answers_read_back_and_newer_ones_are_unknown() {
        let done = CommandAnswer::Done {
            target: Target::Module {
                module: Module::Pool,
            },
            message: None,
        };
        let json = serde_json::to_value(&done).unwrap();
        assert_eq!(json["outcome"], "done");
        assert_eq!(json["target"]["kind"], "module");
        assert!(json.get("message").is_none(), "{json}");
        assert_eq!(serde_json::from_value::<CommandAnswer>(json).unwrap(), done);
        let newer: CommandAnswer =
            serde_json::from_value(serde_json::json!({ "outcome": "queued", "id": 3 })).unwrap();
        assert_eq!(newer, CommandAnswer::Unknown);
        assert!(serde_json::from_value::<CommandRequest>(serde_json::json!({
            "command": { "action": "create_enrolment" }, "csrf": "x"
        }))
        .is_err());
    }
}
