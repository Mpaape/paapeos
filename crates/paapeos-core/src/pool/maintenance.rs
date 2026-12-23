//! What an agent says of the security updates the server asked its machine
//! for (ADR 56).

use super::validate::{validate_text, ValidationError};
use serde::{Deserialize, Serialize};

/// The longest run id, in bytes.
const RUN_MAX: usize = 64;

/// How a run of security updates stands on its machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MaintenanceState {
    /// Asked of the machine's root helper, which has not ended.
    Waiting,
    /// The helper ended well.
    Done,
    /// It failed, or nothing on the machine took the request.
    Failed,
    /// A state this build does not know, sent by a newer agent.
    #[serde(other)]
    Unknown,
}

/// How the run a heartbeat's answer named stands.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::{MaintenanceReport, MaintenanceState};
///
/// let report = MaintenanceReport {
///     run: "1767225600-7".into(),
///     state: MaintenanceState::Failed,
///     detail: Some("apt-get update: exit status 100".into()),
/// };
/// assert!(report.validate().is_ok());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaintenanceReport {
    /// The run, as the server named it.
    pub run: String,
    /// Where it stands.
    pub state: MaintenanceState,
    /// Why it failed, in a few words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl MaintenanceReport {
    /// The longest `detail`, in bytes.
    pub const DETAIL_MAX: usize = 300;

    /// Checks that it is bounded, plain text.
    ///
    /// # Errors
    ///
    /// The [`ValidationError`] of the field at fault.
    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_text("maintenance.run", &self.run, RUN_MAX)?;
        match &self.detail {
            Some(detail) => validate_text("maintenance.detail", detail, Self::DETAIL_MAX),
            None => Ok(()),
        }
    }
}
