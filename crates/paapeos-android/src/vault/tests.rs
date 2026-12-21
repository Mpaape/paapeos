use super::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const FIRST: &str = "https://one.example.org/";
const SECOND: &str = "https://two.example.org/";
const CREDENTIAL: &str = "device-credential-for-the-test";

/// The tests control the system cipher only. The vault uses the same
/// filesystem, record format and server binding as on Android.
#[derive(Clone, Default)]
struct TestCipher {
    state: Arc<Mutex<TestKeys>>,
}

type CipherRecord = (String, Vec<u8>, [u8; IV_BYTES], Vec<u8>);

#[derive(Default)]
struct TestKeys {
    next: u8,
    records: HashMap<CipherRecord, Vec<u8>>,
}

impl Cipher for TestCipher {
    fn seal(&self, alias: &str, aad: &[u8], plain: &[u8]) -> Result<Sealed, VaultError> {
        let mut state = self.state.lock().unwrap();
        state.next += 1;
        let ciphertext = vec![state.next; plain.len() + TAG_BYTES];
        let iv = [state.next; IV_BYTES];
        state.records.insert(
            (alias.into(), aad.to_vec(), iv, ciphertext.clone()),
            plain.to_vec(),
        );
        Ok(Sealed { iv, ciphertext })
    }

    fn open(&self, alias: &str, aad: &[u8], sealed: &Sealed) -> Result<Vec<u8>, VaultError> {
        self.state
            .lock()
            .unwrap()
            .records
            .get(&(
                alias.into(),
                aad.to_vec(),
                sealed.iv,
                sealed.ciphertext.clone(),
            ))
            .cloned()
            .ok_or_else(|| failed("authentication failed"))
    }

    fn forget(&self, alias: &str) -> Result<(), VaultError> {
        self.state
            .lock()
            .unwrap()
            .records
            .retain(|(key, _, _, _), _| key != alias);
        Ok(())
    }
}

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!(
            "paapeos-android-vault-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).unwrap();
        Self(directory)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_restarted_vault_restores_only_its_servers_credential() {
    let directory = Directory::new();
    let keys = TestCipher::default();
    let first = EncryptedVault::new(directory.0.clone(), keys.clone());
    assert_eq!(first.load(FIRST).unwrap(), None);
    first.store(FIRST, CREDENTIAL).unwrap();
    first.store(SECOND, "another-credential").unwrap();
    let path = first.path(FIRST);
    let encrypted = std::fs::read(path).unwrap();
    assert!(!encrypted
        .windows(CREDENTIAL.len())
        .any(|bytes| bytes == CREDENTIAL.as_bytes()));
    assert!(!encrypted
        .windows(FIRST.len())
        .any(|bytes| bytes == FIRST.as_bytes()));
    drop(first);
    let again = EncryptedVault::new(directory.0.clone(), keys);
    assert_eq!(again.load(FIRST).unwrap().as_deref(), Some(CREDENTIAL));
    assert_eq!(
        again.load(SECOND).unwrap().as_deref(),
        Some("another-credential")
    );
    std::fs::write(again.path(SECOND), encrypted).unwrap();
    assert!(
        again.load(SECOND).is_err(),
        "a copied record cannot sign in at another server"
    );
    assert_eq!(again.load(FIRST).unwrap().as_deref(), Some(CREDENTIAL));
}

#[test]
fn logout_destroys_the_key_and_even_a_restored_ciphertext_cannot_sign_in() {
    let directory = Directory::new();
    let keys = TestCipher::default();
    let vault = EncryptedVault::new(directory.0.clone(), keys.clone());
    vault.store(FIRST, CREDENTIAL).unwrap();
    vault.store(SECOND, "another-credential").unwrap();
    let saved = std::fs::read(vault.path(FIRST)).unwrap();
    vault.forget(FIRST).unwrap();
    vault.forget(FIRST).unwrap();
    assert!(!vault.path(FIRST).exists());
    assert_eq!(vault.load(FIRST).unwrap(), None);
    assert_eq!(
        vault.load(SECOND).unwrap().as_deref(),
        Some("another-credential")
    );
    std::fs::write(vault.path(FIRST), saved).unwrap();
    let restarted = EncryptedVault::new(directory.0.clone(), keys);
    assert!(restarted.load(FIRST).is_err());
}

#[test]
fn malformed_records_and_empty_credentials_are_refused() {
    let directory = Directory::new();
    let vault = EncryptedVault::new(directory.0.clone(), TestCipher::default());
    assert!(vault.store(FIRST, "").is_err());
    assert!(vault.store(FIRST, " \n").is_err());
    assert!(vault
        .store(FIRST, &"x".repeat(MAX_CREDENTIAL_BYTES + 1))
        .is_err());
    std::fs::write(vault.path(FIRST), b"not an encrypted record").unwrap();
    assert!(vault.load(FIRST).is_err());
    std::fs::write(vault.path(FIRST), vec![0; MAX_RECORD_BYTES + 1]).unwrap();
    assert!(vault.load(FIRST).is_err());
}

#[test]
fn replacing_a_credential_is_atomic_and_a_tampered_iv_is_refused() {
    let directory = Directory::new();
    let vault = EncryptedVault::new(directory.0.clone(), TestCipher::default());
    vault.store(FIRST, CREDENTIAL).unwrap();
    let original = std::fs::read(vault.path(FIRST)).unwrap();
    vault.store(FIRST, "new-credential").unwrap();
    assert_eq!(
        vault.load(FIRST).unwrap().as_deref(),
        Some("new-credential")
    );
    let mut replaced = std::fs::read(vault.path(FIRST)).unwrap();
    assert_ne!(
        &original[MAGIC.len()..MAGIC.len() + IV_BYTES],
        &replaced[MAGIC.len()..MAGIC.len() + IV_BYTES]
    );
    assert!(!vault.path(FIRST).with_extension("new").exists());
    replaced[MAGIC.len()] ^= 1;
    std::fs::write(vault.path(FIRST), replaced).unwrap();
    assert!(vault.load(FIRST).is_err());
}
