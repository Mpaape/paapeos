//! The clocks of the pool: how often machines report, how long a lease
//! lasts, when a machine is stale or offline, and how waiting tasks age.

use serde::{Deserialize, Serialize};

/// Every duration the pool's rules use, in seconds.
///
/// The rules are written so that a lease is never shorter than two
/// heartbeats (one lost heartbeat does not fence an attempt), a machine
/// goes stale before it goes offline, and the margin after a lease expires
/// leaves the agent time to kill what it ran before another attempt may
/// start ([`Timing::validate`]).
///
/// # Examples
///
/// ```
/// use paapeos_core::pool::Timing;
///
/// let timing = Timing::default();
/// assert!(timing.validate().is_ok());
/// assert!(timing.lease_seconds >= 2 * timing.heartbeat_seconds);
/// let broken = Timing { lease_seconds: timing.heartbeat_seconds, ..timing };
/// assert!(broken.validate().is_err());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Timing {
    /// How often an agent sends a heartbeat.
    pub heartbeat_seconds: u64,
    /// How long a lease lasts after each renewal. The agent kills an
    /// attempt it could not renew within this time.
    pub lease_seconds: u64,
    /// How long after a lease expired the server waits before it treats the
    /// attempt as gone and may start another.
    pub lease_margin_seconds: u64,
    /// How old a machine's newest sample may be for it to take new work.
    pub stale_after_seconds: u64,
    /// How long without contact before a machine is offline.
    pub offline_after_seconds: u64,
    /// How long a reserved attempt may wait for its machine to fetch it.
    pub reserve_timeout_seconds: u64,
    /// How long a fetched attempt may wait for its agent to start it.
    pub dispatch_timeout_seconds: u64,
    /// The longest an agent's request for work is held open.
    pub poll_seconds: u64,
    /// How long a waiting task waits before it climbs one priority class.
    pub aging_seconds: u64,
    /// How long a task that does not fit anywhere waits before the
    /// scheduler holds a machine for it, so smaller tasks stop filling it.
    pub hold_after_seconds: u64,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            heartbeat_seconds: 10,
            lease_seconds: 45,
            lease_margin_seconds: 30,
            stale_after_seconds: 35,
            offline_after_seconds: 120,
            reserve_timeout_seconds: 120,
            dispatch_timeout_seconds: 60,
            poll_seconds: 25,
            aging_seconds: 600,
            hold_after_seconds: 900,
        }
    }
}

/// A [`Timing`] that breaks a rule. Holds the rule, in words.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("pool timing: {0}")]
pub struct TimingError(pub String);

impl Timing {
    /// Checks the rules between the durations: every one at least one
    /// second; a lease of at least two heartbeats; a margin of at least one
    /// heartbeat; stale after more than one heartbeat; offline after stale;
    /// a poll shorter than the lease; a time to start no shorter than the
    /// lease (an agent preparing an attempt counts that lease, and must
    /// give it up before the server does).
    ///
    /// # Errors
    ///
    /// The first [`TimingError`] found.
    pub fn validate(&self) -> Result<(), TimingError> {
        let all = [
            ("heartbeat_seconds", self.heartbeat_seconds),
            ("lease_seconds", self.lease_seconds),
            ("lease_margin_seconds", self.lease_margin_seconds),
            ("stale_after_seconds", self.stale_after_seconds),
            ("offline_after_seconds", self.offline_after_seconds),
            ("reserve_timeout_seconds", self.reserve_timeout_seconds),
            ("dispatch_timeout_seconds", self.dispatch_timeout_seconds),
            ("poll_seconds", self.poll_seconds),
            ("aging_seconds", self.aging_seconds),
            ("hold_after_seconds", self.hold_after_seconds),
        ];
        if let Some((name, _)) = all.iter().find(|(_, seconds)| *seconds == 0) {
            return Err(TimingError(format!("{name} must be at least 1")));
        }
        let rules = [
            (
                self.lease_seconds >= 2 * self.heartbeat_seconds,
                "lease_seconds must be at least twice heartbeat_seconds",
            ),
            (
                self.lease_margin_seconds >= self.heartbeat_seconds,
                "lease_margin_seconds must be at least heartbeat_seconds",
            ),
            (
                self.stale_after_seconds > self.heartbeat_seconds,
                "stale_after_seconds must be more than heartbeat_seconds",
            ),
            (
                self.offline_after_seconds > self.stale_after_seconds,
                "offline_after_seconds must be more than stale_after_seconds",
            ),
            (
                self.poll_seconds < self.lease_seconds,
                "poll_seconds must be less than lease_seconds",
            ),
            (
                self.dispatch_timeout_seconds >= self.lease_seconds,
                "dispatch_timeout_seconds must be at least lease_seconds",
            ),
        ];
        match rules.iter().find(|(holds, _)| !holds) {
            Some((_, rule)) => Err(TimingError((*rule).to_string())),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_follow_the_rules() {
        assert_eq!(Timing::default().validate(), Ok(()));
    }

    #[test]
    fn each_rule_is_checked() {
        let base = Timing::default();
        let broken = [
            Timing {
                heartbeat_seconds: 0,
                ..base
            },
            Timing {
                lease_seconds: 19,
                ..base
            },
            Timing {
                lease_margin_seconds: 9,
                ..base
            },
            Timing {
                stale_after_seconds: 10,
                ..base
            },
            Timing {
                offline_after_seconds: 35,
                ..base
            },
            Timing {
                poll_seconds: 45,
                ..base
            },
            Timing {
                dispatch_timeout_seconds: 44,
                ..base
            },
        ];
        for timing in broken {
            assert!(timing.validate().is_err(), "{timing:?}");
        }
    }

    #[test]
    fn missing_keys_take_the_defaults_and_unknown_ones_are_refused() {
        let timing: Timing = toml::from_str("lease_seconds = 60\n").unwrap();
        assert_eq!(timing.lease_seconds, 60);
        assert_eq!(timing.heartbeat_seconds, 10);
        assert!(toml::from_str::<Timing>("lease = 60\n").is_err());
    }
}
