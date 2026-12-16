//! Reading input strictly while the types read leniently.
//!
//! The types a client reads back from a newer server (events, sections,
//! manifests, grants) accept keys they do not know, so an older client
//! keeps working. What paapeOS itself is given (a configuration file, a
//! manifest, a request body) is read through these functions, which refuse
//! a key the type does not know and name where it is.

use serde::de::DeserializeOwned;
use std::fmt;

/// Why strict input was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StrictError {
    /// Not of the right shape; the parser's message.
    Syntax(String),
    /// A key the type does not know, by its path (`app.colour`,
    /// `widgets.0.size`).
    UnknownKey(String),
}

impl fmt::Display for StrictError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StrictError::Syntax(message) => f.write_str(message),
            StrictError::UnknownKey(path) => write!(f, "unknown key `{path}`"),
        }
    }
}

impl std::error::Error for StrictError {}

fn read<'de, T, D>(deserializer: D) -> Result<T, StrictError>
where
    T: DeserializeOwned,
    D: serde::Deserializer<'de>,
    D::Error: fmt::Display,
{
    let mut unknown = None;
    let value: T = serde_ignored::deserialize(deserializer, |path| {
        if unknown.is_none() {
            unknown = Some(path.to_string());
        }
    })
    .map_err(|error| StrictError::Syntax(error.to_string()))?;
    match unknown {
        Some(path) => Err(StrictError::UnknownKey(path)),
        None => Ok(value),
    }
}

/// `T` from JSON, refusing a key it does not know.
///
/// # Errors
///
/// [`StrictError`].
///
/// # Examples
///
/// ```
/// use paapeos_core::apps::Grants;
/// use paapeos_core::strict::{json, StrictError};
///
/// assert!(json::<Grants>(br#"{"notify": true}"#).is_ok());
/// assert_eq!(
///     json::<Grants>(br#"{"admin": true}"#).unwrap_err(),
///     StrictError::UnknownKey("admin".into())
/// );
/// ```
pub fn json<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, StrictError> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let value = read(&mut deserializer)?;
    deserializer
        .end()
        .map_err(|error| StrictError::Syntax(error.to_string()))?;
    Ok(value)
}

/// `T` from a JSON value, refusing a key it does not know.
///
/// # Errors
///
/// [`StrictError`].
pub fn json_value<T: DeserializeOwned>(value: serde_json::Value) -> Result<T, StrictError> {
    read(value)
}

/// `T` from TOML text, refusing a key it does not know.
///
/// # Errors
///
/// [`StrictError`].
pub fn toml_text<T: DeserializeOwned>(text: &str) -> Result<T, StrictError> {
    let table: toml::Value = toml::from_str(text)
        .map_err(|error: toml::de::Error| StrictError::Syntax(error.message().to_string()))?;
    toml_value(table)
}

/// `T` from a TOML value, refusing a key it does not know.
///
/// # Errors
///
/// [`StrictError`].
pub fn toml_value<T: DeserializeOwned>(value: toml::Value) -> Result<T, StrictError> {
    read(value)
}
