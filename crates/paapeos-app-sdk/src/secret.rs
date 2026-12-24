//! The secret an app shares with the core: made by the core at install,
//! shown once to the operator, and sent by the core as
//! `Authorization: Bearer <secret>` on every call but the manifest.

use std::fmt;
use std::path::PathBuf;
use subtle::ConstantTimeEq;

/// Where the app finds its secret. A file is read again at each check, so
/// the operator can install the app (which makes the secret) while it
/// runs, and rotate it by re-installing, without a restart.
#[derive(Clone)]
pub enum Secret {
    /// The secret itself.
    Value(String),
    /// A file that holds it (surrounding white space is ignored).
    File(PathBuf),
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Secret::Value(_) => f.write_str("Secret::Value(<redacted>)"),
            Secret::File(path) => f.debug_tuple("Secret::File").field(path).finish(),
        }
    }
}

impl Secret {
    /// The secret from the environment: `PAAPEOS_APP_SECRET`, or else the
    /// file named by `PAAPEOS_APP_SECRET_FILE`.
    ///
    /// # Errors
    ///
    /// When neither is set, as a sentence that says what to set.
    pub fn from_env() -> Result<Secret, String> {
        if let Ok(value) = std::env::var("PAAPEOS_APP_SECRET") {
            if !value.trim().is_empty() {
                return Ok(Secret::Value(value.trim().to_string()));
            }
        }
        match std::env::var_os("PAAPEOS_APP_SECRET_FILE") {
            Some(path) if !path.is_empty() => Ok(Secret::File(PathBuf::from(path))),
            _ => Err(
                "set PAAPEOS_APP_SECRET, or PAAPEOS_APP_SECRET_FILE to a file, to the secret paapeOS printed at install"
                    .to_string(),
            ),
        }
    }

    /// The secret now, if there is one: `None` for a file that does not
    /// exist yet or is empty, so every call is refused until there is.
    #[must_use]
    pub fn current(&self) -> Option<String> {
        let value = match self {
            Secret::Value(value) => value.trim().to_string(),
            Secret::File(path) => std::fs::read_to_string(path).ok()?.trim().to_string(),
        };
        (!value.is_empty()).then_some(value)
    }

    /// Whether an `Authorization` header carries this secret, as
    /// `Bearer <secret>` (the scheme in any case). Compared in constant
    /// time; refused when there is no secret yet.
    #[must_use]
    pub fn verify(&self, authorization: Option<&str>) -> bool {
        let Some(expected) = self.current() else {
            return false;
        };
        let Some(given) = authorization.and_then(bearer) else {
            return false;
        };
        bool::from(given.as_bytes().ct_eq(expected.as_bytes()))
    }
}

/// The credentials of an `Authorization: Bearer` header.
fn bearer(header: &str) -> Option<&str> {
    let (scheme, credentials) = header.trim().split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| credentials.trim())
        .filter(|credentials| !credentials.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_secret_as_a_bearer_passes() {
        let secret = Secret::Value("s3cret-0123456789".into());
        assert!(secret.verify(Some("Bearer s3cret-0123456789")));
        assert!(secret.verify(Some("bearer s3cret-0123456789")));
        assert!(!secret.verify(Some("Bearer s3cret-012345678")));
        assert!(!secret.verify(Some("Bearer s3cret-01234567890")));
        assert!(!secret.verify(Some("Basic s3cret-0123456789")));
        assert!(!secret.verify(Some("s3cret-0123456789")));
        assert!(!secret.verify(Some("Bearer ")));
        assert!(!secret.verify(None));
    }

    #[test]
    fn no_secret_yet_refuses_everything() {
        let dir = tempfile::TempDir::with_prefix("paapeos-sdk-").unwrap();
        let missing = Secret::File(dir.path().join("no-such-secret"));
        assert!(!missing.verify(Some("Bearer anything")));
        assert!(!missing.verify(Some("Bearer ")));
        let empty = Secret::Value("  ".into());
        assert!(!empty.verify(Some("Bearer  ")));
    }

    #[test]
    fn a_file_is_read_again_at_each_check() {
        let path = tempfile::TempDir::with_prefix("paapeos-sdk-secret-").unwrap();
        let path = path.path().join("d");
        let secret = Secret::File(path.clone());
        assert!(!secret.verify(Some("Bearer first")));
        std::fs::write(&path, "first\n").unwrap();
        assert!(secret.verify(Some("Bearer first")));
        std::fs::write(&path, "second").unwrap();
        assert!(!secret.verify(Some("Bearer first")));
        assert!(secret.verify(Some("Bearer second")));
    }

    #[test]
    fn debug_never_shows_the_secret() {
        let shown = format!("{:?}", Secret::Value("s3cret".into()));
        assert!(!shown.contains("s3cret"), "{shown}");
    }
}
