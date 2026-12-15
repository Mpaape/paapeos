//! What `run` last did, written for `status` to read. Holds no secret.

use paapeos_core::pool::{AttemptRef, MachineId, RunnerKind};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Where an attempt the agent holds is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Its inputs are being fetched and checked; it has not started.
    Preparing,
    /// Its program runs.
    Running,
    /// It ended; its outcome is on its way to the server.
    Reporting,
}

/// An attempt the agent holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptStatus {
    /// The attempt.
    pub attempt: AttemptRef,
    /// The task's name.
    pub name: String,
    /// Where it is.
    pub phase: Phase,
}

/// What a running agent reports about itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    /// The process id of the agent.
    pub pid: u32,
    /// The server it works for.
    pub server: String,
    /// Its machine.
    pub machine: MachineId,
    /// The incarnation of its current session, when it has one.
    pub incarnation: Option<u64>,
    /// Whether its last call to the server was answered.
    pub connected: bool,
    /// When this was written, in seconds since 1970 (UTC).
    pub updated_unix: u64,
    /// When the server last answered a heartbeat.
    pub last_heartbeat_unix: Option<u64>,
    /// The last error, in words.
    pub last_error: Option<String>,
    /// The runners it offers.
    pub runners: Vec<RunnerKind>,
    /// The attempts it holds.
    pub attempts: Vec<AttemptStatus>,
}

impl Status {
    /// Writes the status to `path`, replacing the old one at once.
    ///
    /// # Errors
    ///
    /// The I/O error that stopped it.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, path).inspect_err(|_| {
            let _ = std::fs::remove_file(&temporary);
        })
    }

    /// Reads the status at `path`; `None` when there is none or it cannot
    /// be read.
    #[must_use]
    pub fn load(path: &Path) -> Option<Status> {
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::TempDir;
    use paapeos_core::pool::TaskId;

    #[test]
    fn the_status_survives_a_round_trip() {
        let dir = TempDir::new("status");
        let path = dir.0.join("status.json");
        assert_eq!(Status::load(&path), None);
        let status = Status {
            pid: 42,
            server: "https://paapeos.example.org".into(),
            machine: MachineId(1),
            incarnation: Some(3),
            connected: true,
            updated_unix: 100,
            last_heartbeat_unix: Some(99),
            last_error: None,
            runners: vec![RunnerKind::Process],
            attempts: vec![AttemptStatus {
                attempt: AttemptRef {
                    task: TaskId(1),
                    generation: 1,
                    machine: MachineId(1),
                    incarnation: 3,
                },
                name: "build".into(),
                phase: Phase::Running,
            }],
        };
        status.save(&path).unwrap();
        assert_eq!(Status::load(&path), Some(status));
    }
}
