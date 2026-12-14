//! [`Section`]: the three states of every piece of data paapeOS shows.

use serde::{Deserialize, Serialize};

/// The state of one piece of data on a screen.
///
/// paapeOS never invents data: a section is either not configured, ready
/// with what the provider returned, or failed with the provider's error.
/// There is no fourth state and no default value, so a client cannot show a
/// number that no provider supplied.
///
/// In JSON a section is `{"state": "ready", "data": ...}`,
/// `{"state": "not_configured"}` or `{"state": "failed", "data": "reason"}`.
///
/// # Examples
///
/// ```
/// use paapeos_core::Section;
///
/// let disks: Section<Vec<u64>> = Section::Ready(vec![512, 1024]);
/// assert_eq!(disks.ready().map(Vec::len), Some(2));
/// assert!(disks.is_configured());
///
/// let failed: Section<Vec<u64>> = Section::Failed("prometheus: HTTP 502".into());
/// assert_eq!(failed.error(), Some("prometheus: HTTP 502"));
/// assert!(failed.ready().is_none());
///
/// assert!(!Section::<u8>::NotConfigured.is_configured());
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", content = "data", rename_all = "snake_case")]
pub enum Section<T> {
    /// No provider was configured for this data.
    NotConfigured,
    /// What the provider returned.
    Ready(T),
    /// The provider's error, as a sentence for people.
    Failed(String),
}

impl<T> Section<T> {
    /// The data, when the section is ready.
    #[must_use]
    pub fn ready(&self) -> Option<&T> {
        match self {
            Section::Ready(value) => Some(value),
            _ => None,
        }
    }

    /// The error, when the section failed.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        match self {
            Section::Failed(message) => Some(message),
            _ => None,
        }
    }

    /// Whether a provider was configured for it, whatever it returned.
    #[must_use]
    pub fn is_configured(&self) -> bool {
        !matches!(self, Section::NotConfigured)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_survives_a_json_round_trip() {
        for section in [
            Section::NotConfigured,
            Section::Ready(vec![1_u64, 2]),
            Section::Failed("gatus: HTTP 500".to_string()),
        ] {
            let json = serde_json::to_string(&section).unwrap();
            let back: Section<Vec<u64>> = serde_json::from_str(&json).unwrap();
            assert_eq!(back, section);
        }
        let json = serde_json::to_value(Section::Ready(1_u64)).unwrap();
        assert_eq!(json, serde_json::json!({"state": "ready", "data": 1}));
    }
}
