//! What each person keeps of the visual shell (ADR 27): their theme, their
//! own themes and the arrangement of their home screen, on the server, so
//! it follows them from one device to the next.
//!
//! It is kept in the state store under `shell.prefs/<person>`, as the JSON
//! of [`Prefs`], and read back through the same strict reader every time: a
//! document that was changed behind paapeOS's back, or written by a newer
//! version, is not drawn; the defaults are.

use paapeos_core::ports::{ProviderError, ProviderResult, StateStore};
use paapeos_core::shell::prefs::{Prefs, PrefsError};
use std::sync::Arc;

/// The prefix of the keys in the state store.
const PREFIX: &str = "shell.prefs/";

/// The longest name of a person a key is made for.
const PERSON_MAX: usize = 128;

/// Why preferences could not be kept.
#[derive(Debug)]
#[non_exhaustive]
pub enum ShellError {
    /// The document is not valid preferences.
    Invalid(PrefsError),
    /// The store could not be read or written.
    Store(ProviderError),
    /// The caller has no name to keep them under.
    Nobody,
}

impl std::fmt::Display for ShellError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ShellError::Invalid(error) => error.fmt(f),
            ShellError::Store(error) => write!(f, "the preferences could not be kept: {error}"),
            ShellError::Nobody => f.write_str("only a person who signed in keeps preferences"),
        }
    }
}

impl std::error::Error for ShellError {}

impl From<PrefsError> for ShellError {
    fn from(error: PrefsError) -> ShellError {
        ShellError::Invalid(error)
    }
}

impl From<ProviderError> for ShellError {
    fn from(error: ProviderError) -> ShellError {
        ShellError::Store(error)
    }
}

/// The visual shell's use cases over the state store.
pub struct Shell {
    store: Arc<dyn StateStore>,
}

fn key(person: &str) -> Result<String, ShellError> {
    if person.is_empty() || person.len() > PERSON_MAX {
        return Err(ShellError::Nobody);
    }
    Ok(format!("{PREFIX}{person}"))
}

impl Shell {
    /// The use cases over `store`.
    #[must_use]
    pub fn new(store: Arc<dyn StateStore>) -> Shell {
        Shell { store }
    }

    /// What `person` keeps; the defaults when nothing is kept, or when what
    /// is kept is not valid any more.
    ///
    /// # Errors
    ///
    /// [`ShellError::Store`] when the store cannot be read.
    pub async fn load(&self, person: &str) -> Result<Prefs, ShellError> {
        let Some(bytes) = self.store.get(&key(person)?).await? else {
            return Ok(Prefs::default());
        };
        let text = String::from_utf8_lossy(&bytes);
        Ok(Prefs::parse(&text).unwrap_or_default())
    }

    /// Keeps `prefs` for `person`, replacing what was kept.
    ///
    /// # Errors
    ///
    /// [`ShellError::Store`] when the store cannot be written.
    pub async fn save(&self, person: &str, prefs: &Prefs) -> ProviderResult<()> {
        let key = key(person).map_err(|e| ProviderError::Invalid(e.to_string()))?;
        self.store
            .put(&key, prefs.to_value().to_string().into_bytes())
            .await
    }

    /// Reads `text` as preferences and keeps them for `person`.
    ///
    /// # Errors
    ///
    /// [`ShellError::Invalid`] naming what is wrong, or
    /// [`ShellError::Store`].
    pub async fn replace(&self, person: &str, text: &str) -> Result<Prefs, ShellError> {
        key(person)?;
        let prefs = Prefs::parse(text)?;
        self.save(person, &prefs).await?;
        Ok(prefs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::async_trait;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Memory(Mutex<BTreeMap<String, Vec<u8>>>);

    #[async_trait]
    impl StateStore for Memory {
        async fn get(&self, key: &str) -> ProviderResult<Option<Vec<u8>>> {
            Ok(self.0.lock().unwrap().get(key).cloned())
        }
        async fn put(&self, key: &str, value: Vec<u8>) -> ProviderResult<()> {
            self.0.lock().unwrap().insert(key.to_string(), value);
            Ok(())
        }
        async fn delete(&self, key: &str) -> ProviderResult<()> {
            self.0.lock().unwrap().remove(key);
            Ok(())
        }
        async fn keys(&self, prefix: &str) -> ProviderResult<Vec<String>> {
            let map = self.0.lock().unwrap();
            Ok(map
                .keys()
                .filter(|k| k.starts_with(prefix))
                .cloned()
                .collect())
        }
    }

    #[tokio::test]
    async fn each_person_keeps_their_own() {
        let store = Arc::new(Memory::default());
        let shell = Shell::new(store.clone());
        assert_eq!(shell.load("ana").await.unwrap(), Prefs::default());
        let kept = shell
            .replace(
                "ana",
                r#"{"theme":"cyberpunk","arrangement":{"dock":["m:media"]}}"#,
            )
            .await
            .unwrap();
        assert_eq!(shell.load("ana").await.unwrap(), kept);
        assert_eq!(shell.load("bea").await.unwrap(), Prefs::default());
        assert!(matches!(
            shell.replace("ana", r#"{"theme":"nowhere"}"#).await,
            Err(ShellError::Invalid(_))
        ));
        assert_eq!(shell.load("ana").await.unwrap().theme, "cyberpunk");
        assert!(matches!(shell.load("").await, Err(ShellError::Nobody)));
    }

    #[tokio::test]
    async fn a_recycled_name_does_not_inherit_the_former_identitys_preferences() {
        let store = Arc::new(Memory::default());
        let shell = Shell::new(store);
        shell
            .replace("ana", r#"{"theme":"cyberpunk"}"#)
            .await
            .unwrap();
        let replacement = paapeos_core::roster::state_key("ana", 3);
        assert_eq!(shell.load(&replacement).await.unwrap(), Prefs::default());
        shell
            .replace(&replacement, r#"{"theme":"dark"}"#)
            .await
            .unwrap();
        assert_eq!(shell.load("ana").await.unwrap().theme, "cyberpunk");
        assert_eq!(shell.load(&replacement).await.unwrap().theme, "dark");
    }

    #[tokio::test]
    async fn what_is_kept_is_read_strictly_again() {
        let store = Arc::new(Memory::default());
        store
            .put("shell.prefs/ana", br#"{"theme":"t9"}"#.to_vec())
            .await
            .unwrap();
        let shell = Shell::new(store);
        assert_eq!(shell.load("ana").await.unwrap(), Prefs::default());
    }
}
