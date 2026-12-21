//! The Android device-credential vault. Persistent storage contains an
//! authenticated encrypted record, with a separate system key per server.

#[cfg(target_os = "android")]
mod keystore;
#[cfg(target_os = "android")]
pub use keystore::AndroidVault;

#[cfg(any(target_os = "android", test))]
use paapeos_desktop::vault::{Vault, VaultError};
#[cfg(any(target_os = "android", test))]
use sha2::{Digest, Sha256};
#[cfg(any(target_os = "android", test))]
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

#[cfg(any(target_os = "android", test))]
const MAGIC: &[u8; 8] = b"PAAPKV01";
#[cfg(any(target_os = "android", test))]
const IV_BYTES: usize = 12;
#[cfg(any(target_os = "android", test))]
const TAG_BYTES: usize = 16;
#[cfg(any(target_os = "android", test))]
const MAX_CREDENTIAL_BYTES: usize = 4096;
#[cfg(any(target_os = "android", test))]
const MAX_RECORD_BYTES: usize = MAGIC.len() + IV_BYTES + TAG_BYTES + MAX_CREDENTIAL_BYTES;

#[cfg(any(target_os = "android", test))]
struct Sealed {
    iv: [u8; IV_BYTES],
    ciphertext: Vec<u8>,
}

#[cfg(any(target_os = "android", test))]
impl Sealed {
    fn encode(&self) -> Result<Vec<u8>, VaultError> {
        if !(TAG_BYTES + 1..=TAG_BYTES + MAX_CREDENTIAL_BYTES).contains(&self.ciphertext.len()) {
            return Err(failed("invalid encrypted credential length"));
        }
        let mut record = Vec::with_capacity(MAGIC.len() + IV_BYTES + self.ciphertext.len());
        record.extend_from_slice(MAGIC);
        record.extend_from_slice(&self.iv);
        record.extend_from_slice(&self.ciphertext);
        Ok(record)
    }

    fn decode(record: &[u8]) -> Result<Self, VaultError> {
        let offset = MAGIC.len() + IV_BYTES;
        if !(offset + TAG_BYTES + 1..=MAX_RECORD_BYTES).contains(&record.len())
            || !record.starts_with(MAGIC)
        {
            return Err(failed("invalid encrypted credential record"));
        }
        let iv = record[MAGIC.len()..offset]
            .try_into()
            .map_err(|_| failed("invalid encrypted credential IV"))?;
        Ok(Self {
            iv,
            ciphertext: record[offset..].to_vec(),
        })
    }
}

#[cfg(any(target_os = "android", test))]
fn failed(message: &str) -> VaultError {
    VaultError::Failed(message.into())
}

/// The platform encryption boundary. In the application, only Android's
/// non-exportable key performs these operations.
#[cfg(any(target_os = "android", test))]
trait Cipher: Send + Sync {
    fn seal(&self, alias: &str, aad: &[u8], plain: &[u8]) -> Result<Sealed, VaultError>;
    fn open(&self, alias: &str, aad: &[u8], sealed: &Sealed) -> Result<Vec<u8>, VaultError>;
    fn forget(&self, alias: &str) -> Result<(), VaultError>;
}

#[cfg(any(target_os = "android", test))]
struct EncryptedVault<C> {
    directory: PathBuf,
    cipher: C,
    lock: Mutex<()>,
}

#[cfg(any(target_os = "android", test))]
fn alias(server: &str) -> String {
    let digest = Sha256::digest(server.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("paapeos.android.v1.{hex}")
}

#[cfg(any(target_os = "android", test))]
fn associated_data(server: &str) -> Result<Vec<u8>, VaultError> {
    if server.is_empty()
        || server.len() > 2048
        || server.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(failed("invalid server address"));
    }
    Ok([MAGIC.as_slice(), server.as_bytes()].concat())
}

#[cfg(any(target_os = "android", test))]
fn credential_bytes(credential: &str) -> Result<&[u8], VaultError> {
    if credential.is_empty()
        || credential.len() > MAX_CREDENTIAL_BYTES
        || credential
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(failed("invalid device credential"));
    }
    Ok(credential.as_bytes())
}

#[cfg(any(target_os = "android", test))]
impl<C> EncryptedVault<C> {
    fn new(directory: PathBuf, cipher: C) -> Self {
        Self {
            directory,
            cipher,
            lock: Mutex::new(()),
        }
    }

    fn path(&self, server: &str) -> PathBuf {
        self.directory.join(format!("{}.bin", alias(server)))
    }

    fn write_record(&self, server: &str, record: &[u8]) -> Result<(), VaultError> {
        fs::create_dir_all(&self.directory)
            .map_err(|_| failed("cannot create the credential directory"))?;
        let path = self.path(server);
        let temporary = path.with_extension("new");
        let result = (|| -> std::io::Result<()> {
            let mut file = File::create(&temporary)?;
            file.write_all(record)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &path)?;
            #[cfg(target_os = "android")]
            File::open(&self.directory)?.sync_all()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
            return Err(failed("cannot save the encrypted credential"));
        }
        Ok(())
    }
}

#[cfg(any(target_os = "android", test))]
fn remove(path: &Path) -> Result<(), VaultError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(_) => Err(failed("cannot remove the encrypted credential")),
    }
}

#[cfg(any(target_os = "android", test))]
impl<C: Cipher> Vault for EncryptedVault<C> {
    fn load(&self, server: &str) -> Result<Option<String>, VaultError> {
        let aad = associated_data(server)?;
        let _guard = self
            .lock
            .lock()
            .map_err(|_| failed("credential vault is busy"))?;
        let file = match File::open(self.path(server)) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(failed("cannot read the encrypted credential")),
        };
        let mut record = Vec::new();
        file.take((MAX_RECORD_BYTES + 1) as u64)
            .read_to_end(&mut record)
            .map_err(|_| failed("cannot read the encrypted credential"))?;
        let sealed = Sealed::decode(&record)?;
        let plain = self.cipher.open(&alias(server), &aad, &sealed)?;
        let credential =
            String::from_utf8(plain).map_err(|_| failed("invalid device credential"))?;
        credential_bytes(&credential)?;
        Ok(Some(credential))
    }

    fn store(&self, server: &str, credential: &str) -> Result<(), VaultError> {
        let aad = associated_data(server)?;
        let plain = credential_bytes(credential)?;
        let _guard = self
            .lock
            .lock()
            .map_err(|_| failed("credential vault is busy"))?;
        let sealed = self.cipher.seal(&alias(server), &aad, plain)?;
        self.write_record(server, &sealed.encode()?)
    }

    fn forget(&self, server: &str) -> Result<(), VaultError> {
        associated_data(server)?;
        let _guard = self
            .lock
            .lock()
            .map_err(|_| failed("credential vault is busy"))?;
        // Always try both the key and the records. Either deletion alone
        // prevents recovery through the normal load path.
        let key = self.cipher.forget(&alias(server));
        let path = self.path(server);
        let record = remove(&path);
        let temporary = remove(&path.with_extension("new"));
        key.and(record).and(temporary)
    }
}

#[cfg(test)]
mod tests;
