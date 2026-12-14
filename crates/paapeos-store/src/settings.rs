//! The `[state]` section of the configuration file.

use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;

/// Where paapeOS keeps its own state, and how much health history it keeps.
///
/// ```toml
/// [state]
/// path = "/var/lib/paapeos/state.redb"
/// history_days = 7
/// sample_seconds = 60
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct StateSettings {
    /// The redb file. Without it, state is kept in memory and lost on
    /// restart, audit log included.
    pub path: Option<PathBuf>,
    /// Days of health history to keep. 0 keeps none.
    pub history_days: u64,
    /// Seconds between two health samples of every service. At least 10.
    pub sample_seconds: u64,
}

impl Default for StateSettings {
    fn default() -> Self {
        StateSettings {
            path: None,
            history_days: 7,
            sample_seconds: 60,
        }
    }
}

impl StateSettings {
    /// How long health samples are kept; `None` when history is off.
    #[must_use]
    pub fn retention(&self) -> Option<Duration> {
        (self.history_days > 0).then(|| Duration::from_secs(self.history_days * 86_400))
    }

    /// The time between two health samples, never under ten seconds.
    #[must_use]
    pub fn sample_every(&self) -> Duration {
        Duration::from_secs(self.sample_seconds.max(10))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_keep_a_week_in_memory() {
        let settings: StateSettings = toml::from_str("").unwrap();
        assert_eq!(settings, StateSettings::default());
        assert_eq!(settings.path, None);
        assert_eq!(settings.retention(), Some(Duration::from_secs(7 * 86_400)));
        assert_eq!(settings.sample_every(), Duration::from_secs(60));
    }

    #[test]
    fn keys_are_read_and_mistakes_refused() {
        let settings: StateSettings =
            toml::from_str("path = \"/data/state.redb\"\nhistory_days = 0\nsample_seconds = 1\n")
                .unwrap();
        assert_eq!(settings.path, Some(PathBuf::from("/data/state.redb")));
        assert_eq!(settings.retention(), None);
        assert_eq!(settings.sample_every(), Duration::from_secs(10));
        assert!(toml::from_str::<StateSettings>("file = \"x\"\n").is_err());
    }
}
