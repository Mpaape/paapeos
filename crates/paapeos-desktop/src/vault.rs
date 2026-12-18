//! Where the device's credential is kept: the system's vault (the Secret
//! Service on Linux, the Credential Manager on Windows, the Keychain on
//! macOS), never a file.
//!
//! The vault is a trait, [`Vault`], so the rules that use it are tested
//! with [`MemoryVault`]. [`Keeper`] is what the program holds: it keeps the
//! credential in the vault, and, on a system with no vault, for the run
//! only, saying so.

use std::collections::HashMap;
use std::sync::Mutex;

/// The name entries are kept under in the system's vault; the server's
/// address is the account.
pub const SERVICE: &str = "paapeos-desktop";

/// Why the vault did not do what was asked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum VaultError {
    /// This system has no vault the program can reach (a Linux desktop
    /// with no Secret Service running, for one).
    #[error("no vault on this system: {0}")]
    Unavailable(String),
    /// The vault is there but refused or failed.
    #[error("the vault failed: {0}")]
    Failed(String),
}

/// A place that keeps one credential per server.
pub trait Vault: Send + Sync {
    /// The credential kept for `server`, if any.
    ///
    /// # Errors
    ///
    /// [`VaultError`] when the vault cannot be read.
    fn load(&self, server: &str) -> Result<Option<String>, VaultError>;

    /// Keeps `credential` for `server`, replacing any other.
    ///
    /// # Errors
    ///
    /// [`VaultError`] when it cannot be kept; [`VaultError::Failed`] for an
    /// empty credential.
    fn store(&self, server: &str, credential: &str) -> Result<(), VaultError>;

    /// Forgets the credential of `server`; nothing kept is not an error.
    ///
    /// # Errors
    ///
    /// [`VaultError`] when the vault cannot be written.
    fn forget(&self, server: &str) -> Result<(), VaultError>;
}

/// The system's vault, through the `keyring` crate.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemVault;

/// How the Credential Manager keeps the entry: on this machine only
/// (`Local`), never `Enterprise`, which a roaming profile carries to every
/// machine the person signs in to.
#[cfg(windows)]
pub const WINDOWS_PERSISTENCE: &str = "Local";

impl SystemVault {
    fn entry(server: &str) -> Result<keyring::Entry, VaultError> {
        Self::new_entry(server).map_err(|error| match error {
            keyring::Error::NoDefaultStore
            | keyring::Error::NoStorageAccess(_)
            | keyring::Error::PlatformFailure(_) => VaultError::Unavailable(error.to_string()),
            other => VaultError::Failed(other.to_string()),
        })
    }

    #[cfg(not(windows))]
    fn new_entry(server: &str) -> keyring::Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, server)
    }

    #[cfg(windows)]
    fn new_entry(server: &str) -> keyring::Result<keyring::Entry> {
        // The `keyring` crate sets up the system's store on first use;
        // the entry is then made with the persistence it does not offer.
        if keyring::Entry::store_status().is_err() {
            return Err(keyring::Error::NoDefaultStore);
        }
        let modifiers = HashMap::from([("persistence", WINDOWS_PERSISTENCE)]);
        let inner = keyring_core::Entry::new_with_modifiers(SERVICE, server, &modifiers)?;
        Ok(keyring::Entry { inner })
    }

    /// How the system keeps the entry of `server`, as its store tells it
    /// (on Windows, `persistence` is `Local`, `Session` or `Enterprise`).
    ///
    /// # Errors
    ///
    /// [`VaultError`] when the vault cannot be read or holds nothing for
    /// `server`.
    pub fn attributes(server: &str) -> Result<HashMap<String, String>, VaultError> {
        Self::entry(server)?.inner.get_attributes().map_err(failure)
    }
}

fn failure(error: keyring::Error) -> VaultError {
    match error {
        keyring::Error::NoStorageAccess(_) | keyring::Error::NoDefaultStore => {
            VaultError::Unavailable(error.to_string())
        }
        other => VaultError::Failed(other.to_string()),
    }
}

impl Vault for SystemVault {
    fn load(&self, server: &str) -> Result<Option<String>, VaultError> {
        match Self::entry(server)?.get_password() {
            Ok(credential) => Ok(Some(credential).filter(|c| !c.trim().is_empty())),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(failure(error)),
        }
    }

    fn store(&self, server: &str, credential: &str) -> Result<(), VaultError> {
        refuse_empty(credential)?;
        Self::entry(server)?
            .set_password(credential.trim())
            .map_err(failure)
    }

    fn forget(&self, server: &str) -> Result<(), VaultError> {
        match Self::entry(server)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(failure(error)),
        }
    }
}

fn refuse_empty(credential: &str) -> Result<(), VaultError> {
    if credential.trim().is_empty() {
        return Err(VaultError::Failed("an empty credential is not kept".into()));
    }
    Ok(())
}

/// A vault in memory: what the tests use, and what keeps a credential for
/// one run on a system without a vault.
#[derive(Debug, Default)]
pub struct MemoryVault {
    entries: Mutex<HashMap<String, String>>,
    unavailable: bool,
}

impl MemoryVault {
    /// A vault that answers as a system without one does.
    #[must_use]
    pub fn unavailable() -> MemoryVault {
        MemoryVault {
            unavailable: true,
            ..MemoryVault::default()
        }
    }

    fn entries(&self) -> Result<std::sync::MutexGuard<'_, HashMap<String, String>>, VaultError> {
        if self.unavailable {
            return Err(VaultError::Unavailable("a vault made to be missing".into()));
        }
        Ok(self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner))
    }
}

impl Vault for MemoryVault {
    fn load(&self, server: &str) -> Result<Option<String>, VaultError> {
        Ok(self.entries()?.get(server).cloned())
    }

    fn store(&self, server: &str, credential: &str) -> Result<(), VaultError> {
        refuse_empty(credential)?;
        self.entries()?
            .insert(server.to_string(), credential.trim().to_string());
        Ok(())
    }

    fn forget(&self, server: &str) -> Result<(), VaultError> {
        self.entries()?.remove(server);
        Ok(())
    }
}

/// Where a credential ended up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    /// In the system's vault: the next run finds it.
    InTheVault,
    /// In memory only, for this run: the vault is missing or failed.
    ForThisRun,
}

/// The program's keeper of credentials: the vault, and memory when the
/// vault cannot keep it.
///
/// # Examples
///
/// ```
/// use paapeos_desktop::vault::{Keeper, Kept, MemoryVault};
///
/// let keeper = Keeper::new(Box::new(MemoryVault::unavailable()));
/// let server = "https://paapeos.homelab.example/";
/// assert_eq!(keeper.store(server, "paapeos_device_x"), Kept::ForThisRun);
/// assert_eq!(keeper.load(server).as_deref(), Some("paapeos_device_x"));
/// ```
pub struct Keeper {
    vault: Box<dyn Vault>,
    run: MemoryVault,
}

impl std::fmt::Debug for Keeper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keeper").finish_non_exhaustive()
    }
}

impl Keeper {
    /// A keeper over `vault`.
    #[must_use]
    pub fn new(vault: Box<dyn Vault>) -> Keeper {
        Keeper {
            vault,
            run: MemoryVault::default(),
        }
    }

    /// The credential of `server`: the one kept for this run, else the
    /// vault's. A vault that cannot be read holds nothing.
    #[must_use]
    pub fn load(&self, server: &str) -> Option<String> {
        if let Ok(Some(credential)) = self.run.load(server) {
            return Some(credential);
        }
        self.vault.load(server).ok().flatten()
    }

    /// Keeps `credential` for `server`: in the vault, or for this run when
    /// the vault cannot keep it.
    #[must_use]
    pub fn store(&self, server: &str, credential: &str) -> Kept {
        if self.vault.store(server, credential).is_ok() {
            // Nothing stays in memory that the vault already keeps.
            let _ = self.run.forget(server);
            return Kept::InTheVault;
        }
        let _ = self.run.store(server, credential);
        Kept::ForThisRun
    }

    /// Forgets the credential of `server` everywhere it was kept.
    pub fn forget(&self, server: &str) {
        let _ = self.run.forget(server);
        let _ = self.vault.forget(server);
    }
}

#[cfg(test)]
mod tests;
