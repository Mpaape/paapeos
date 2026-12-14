use serde::{Deserialize, Serialize};

/// The state of one piece of data on a screen.
///
/// paapeOS never invents data: a section is either not configured, ready
/// with what the provider returned, or failed with the provider's error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", content = "data", rename_all = "snake_case")]
pub enum Section<T> {
    NotConfigured,
    Ready(T),
    Failed(String),
}

impl<T> Section<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Section::Ready(value) => Some(value),
            _ => None,
        }
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            Section::Failed(message) => Some(message),
            _ => None,
        }
    }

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
