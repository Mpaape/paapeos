use serde::Serialize;

/// The state of one piece of data on a screen.
///
/// paapeOS never invents data: a section is either not configured, ready
/// with what the provider returned, or failed with the provider's error.
#[derive(Debug, Clone, PartialEq, Serialize)]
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
