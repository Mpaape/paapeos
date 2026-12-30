//! The keys that sign what an application is told: made here, kept in the
//! state store, and replaced every month.

use paapeos_core::ports::{ProviderError, ProviderResult, StateStore};
use rsa::pkcs1::{EncodeRsaPrivateKey, LineEnding};
use rsa::Generate;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::Mutex;

/// Where they are kept.
const KEYS: &str = "openid/keys";
/// How long one signs: thirty days, in seconds.
pub(super) const SIGNS_FOR: u64 = 30 * 24 * 3600;
/// For how long after that it is still published: a day. What it signed was
/// good for minutes, and an application may read it a little late.
pub(super) const SHOWN_FOR: u64 = 24 * 3600;

/// One key. It has no `Debug`: it is private.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Key {
    /// Its name, which every signature says.
    pub(super) id: String,
    /// When it was made, in unix seconds.
    pub(super) made: u64,
    /// The private key, as PKCS #1 in PEM.
    pub(super) pem: String,
}

impl Key {
    /// Makes an RSA key of 2048 bits: RS256 is the one signature that every
    /// application has to read.
    async fn make(now: u64) -> ProviderResult<Key> {
        let bad = |error: String| ProviderError::Invalid(format!("a key to sign with: {error}"));
        let id = crate::forward_auth::random().ok_or_else(|| bad("no randomness".into()))?;
        // About a second of work.
        let made = tokio::task::spawn_blocking(|| {
            let key = rsa::PrivateKey::try_generate().map_err(|error| error.to_string())?;
            key.to_pkcs1_pem(LineEnding::LF)
                .map(|pem| pem.to_string())
                .map_err(|error| error.to_string())
        });
        let pem = made.await.map_err(|error| bad(error.to_string()))?;
        Ok(Key {
            id,
            made: now,
            pem: pem.map_err(bad)?,
        })
    }
}

/// `keys`, the newest first, without those that were replaced more than a day
/// before `now`.
fn shown(mut keys: Vec<Key>, now: u64) -> Vec<Key> {
    let mut replaced_at = u64::MAX;
    keys.retain(|key| {
        let shown = now < replaced_at.saturating_add(SHOWN_FOR);
        replaced_at = key.made;
        shown
    });
    keys
}

/// The keys of this server, the newest first.
pub(super) struct Keys {
    state: Arc<dyn StateStore>,
    /// Read once, and held while one is made, so that two at once make one.
    kept: Mutex<Option<Vec<Key>>>,
}

impl Keys {
    pub(super) fn new(state: Arc<dyn StateStore>) -> Keys {
        Keys {
            state,
            kept: Mutex::default(),
        }
    }

    /// The keys that are good at `now`, never none: the first signs, and the
    /// others are still published. One that signed for its time is replaced
    /// here, and is used only once it is kept.
    pub(super) async fn at(&self, now: u64) -> ProviderResult<Vec<Key>> {
        let mut kept = self.kept.lock().await;
        let mut keys = match kept.take() {
            Some(keys) => keys,
            None => match self.state.get(KEYS).await? {
                // The error names no value: the keys are in it.
                Some(bytes) => serde_json::from_slice(&bytes).map_err(|_| {
                    ProviderError::Invalid(format!("{KEYS} in the state store cannot be read"))
                })?,
                None => Vec::new(),
            },
        };
        // One that a clock which was ahead made would sign until that time
        // comes, and a month more.
        let signs = keys
            .first()
            .is_some_and(|key: &Key| now.abs_diff(key.made) < SIGNS_FOR);
        if !signs {
            let mut next = vec![Key::make(now).await?];
            next.append(&mut keys);
            let next = shown(next, now);
            let bytes = serde_json::to_vec(&next)
                .map_err(|_| ProviderError::Invalid("the keys cannot be written".into()))?;
            self.state.put(KEYS, bytes).await?;
            keys = next;
        }
        *kept = Some(keys.clone());
        Ok(shown(keys, now))
    }
}
