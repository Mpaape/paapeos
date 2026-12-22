//! `[pool.upgrade]`: which newer agent version the server asks a machine to
//! run, and when. Only a decision: the server checks the release's signature
//! before it names a version (ADR 43), and the agent does the upgrade.

use crate::apps::Version;
use crate::updates::settings::{minutes, Nights};
use crate::updates::slots::night;
use serde::{Deserialize, Serialize};

/// How far from the version it runs an agent may be taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UpgradeMode {
    /// No upgrade is asked for.
    #[default]
    Off,
    /// Newer patches of the minor version it runs.
    Patch,
    /// Newer minor versions and patches of the major version it runs.
    Minor,
    /// Any newer release.
    Any,
}

/// `[pool.upgrade]`: the upgrades of the machines' agents. Off by default.
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::{UpgradeMode, UpgradeSettings};
///
/// let rules = UpgradeSettings {
///     mode: UpgradeMode::Patch,
///     ..UpgradeSettings::default()
/// };
/// assert!(rules.allows(Some("1.2.0"), "1.2.1"));
/// assert!(!rules.allows(Some("1.2.0"), "1.3.0"));
/// assert!(!rules.allows(Some("1.2.1"), "1.2.0"));
/// // 03:00 UTC, inside the night, with no other machine upgrading.
/// assert!(rules.asks(Some("1.2.0"), "1.2.1", 3 * 3600, 0));
/// assert!(!rules.asks(Some("1.2.0"), "1.2.1", 12 * 3600, 0));
/// assert!(!rules.asks(Some("1.2.0"), "1.2.1", 3 * 3600, 1));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct UpgradeSettings {
    /// How far an agent may be taken.
    pub mode: UpgradeMode,
    /// Most machines that upgrade together.
    pub at_once: u32,
    /// `[pool.upgrade.nights]`: when an upgrade may begin, in UTC.
    pub nights: Nights,
}

impl Default for UpgradeSettings {
    fn default() -> Self {
        UpgradeSettings {
            mode: UpgradeMode::Off,
            at_once: 1,
            nights: Nights::default(),
        }
    }
}

impl UpgradeSettings {
    /// Checks the number and the hours.
    ///
    /// # Errors
    ///
    /// A sentence that names the key at fault.
    pub fn validate(&self) -> Result<(), String> {
        if self.at_once == 0 {
            return Err("pool.upgrade.at_once must be at least 1".to_string());
        }
        for (key, text) in [("start", &self.nights.start), ("end", &self.nights.end)] {
            if minutes(text).is_none() {
                return Err(format!(
                    "pool.upgrade.nights.{key} must be HH:MM, not {text:?}"
                ));
            }
        }
        Ok(())
    }

    /// Whether the policy lets an agent that runs `current` go to `offered`,
    /// whenever that is: only a newer release, never a pre-release, and no
    /// further than `mode` says. A version that is not one, or none, is left
    /// alone.
    #[must_use]
    pub fn allows(&self, current: Option<&str>, offered: &str) -> bool {
        let read = |text: &str| text.parse::<Version>().ok();
        let (Some(current), Some(offered)) = (current.and_then(read), read(offered)) else {
            return false;
        };
        if !offered.pre.is_empty() || offered <= current {
            return false;
        }
        match self.mode {
            UpgradeMode::Off => false,
            UpgradeMode::Patch => (offered.major, offered.minor) == (current.major, current.minor),
            UpgradeMode::Minor => offered.major == current.major,
            UpgradeMode::Any => true,
        }
    }

    /// Whether to ask for `offered` at `now`, while `upgrading` other
    /// machines do: [`allows`](Self::allows), inside the night, and with a
    /// place left among `at_once`.
    #[must_use]
    pub fn asks(&self, current: Option<&str>, offered: &str, now: u64, upgrading: usize) -> bool {
        self.allows(current, offered)
            && night(&self.nights, now).holds(now)
            && u32::try_from(upgrading).is_ok_and(|upgrading| upgrading < self.at_once)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(mode: UpgradeMode) -> UpgradeSettings {
        UpgradeSettings {
            mode,
            ..UpgradeSettings::default()
        }
    }

    #[test]
    fn each_mode_goes_no_further_than_it_says() {
        use UpgradeMode::{Any, Minor, Off, Patch};
        for (offered, patch, minor, any) in [
            ("1.2.4", true, true, true),
            ("1.3.0", false, true, true),
            ("2.0.0", false, false, true),
            // The same and older ones: never.
            ("1.2.3", false, false, false),
            ("1.2.2", false, false, false),
            ("0.9.0", false, false, false),
            // A pre-release: never.
            ("1.2.4-rc.1", false, false, false),
            ("not a version", false, false, false),
        ] {
            let current = Some("1.2.3");
            assert!(!rules(Off).allows(current, offered), "{offered}");
            assert_eq!(rules(Patch).allows(current, offered), patch, "{offered}");
            assert_eq!(rules(Minor).allows(current, offered), minor, "{offered}");
            assert_eq!(rules(Any).allows(current, offered), any, "{offered}");
        }
        // A machine that says no version is left alone; one on a
        // pre-release may take its release.
        assert!(!rules(Any).allows(None, "1.0.0"));
        assert!(rules(Patch).allows(Some("1.0.0-rc.1"), "1.0.0"));
    }

    #[test]
    fn it_asks_only_inside_the_night_and_while_there_is_a_place() {
        let mut rules = rules(UpgradeMode::Any);
        rules.nights = Nights {
            start: "23:00".to_string(),
            end: "01:00".to_string(),
        };
        rules.at_once = 2;
        let asks = |seconds: u64, upgrading| {
            rules.asks(Some("1.0.0"), "1.0.1", 86_400 * 10 + seconds, upgrading)
        };
        assert!(asks(23 * 3600, 0));
        assert!(asks(1800, 1));
        assert!(!asks(1800, 2));
        assert!(!asks(3600, 0));
        assert!(!asks(12 * 3600, 0));
    }

    #[test]
    fn its_keys_are_checked() {
        let read = |text: &str| {
            toml::from_str::<UpgradeSettings>(text)
                .map_err(|error| error.to_string())
                .and_then(|rules| rules.validate().map(|()| rules))
        };
        assert_eq!(read("").unwrap().mode, UpgradeMode::Off);
        assert!(read("mode = \"minor\"\n[nights]\nstart = \"01:00\"\n").is_ok());
        assert!(read("mode = \"major\"\n").is_err());
        assert!(read("at_once = 0\n").is_err());
        assert!(read("[nights]\nend = \"25:00\"\n").is_err());
    }
}
