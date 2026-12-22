//! The server's address, remembered between runs in a file of the
//! application's private directory, beside the vault's records. It holds no
//! secret: the credential stays in the vault. Beside it, the digest of the
//! last invitation this device used up: Android hands the address that
//! opened the application over again when it recreates it.

use crate::entry;
use paapeos_client::Url;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Error, ErrorKind, Read, Write};
use std::path::Path;

/// The file's name.
const FILE: &str = "server";
/// The file of the last used invitation's digest.
const USED: &str = "invitation";
/// The longest address [`entry::parse`] accepts.
const MAX_BYTES: usize = 8192;

/// An address as it is kept: canonical, without a ticket, and never plain
/// HTTP to another machine.
fn canonical(text: &str) -> Option<Url> {
    let entry = entry::parse(text).ok()?;
    (entry.ticket().is_none() && entry.server.as_str() == text).then_some(entry.server)
}

/// The address kept in `directory`. `None` when there is none or the file
/// is damaged, which is never an error: the client asks again.
#[must_use]
pub fn load(directory: &Path) -> Option<Url> {
    canonical(&read(directory, FILE, MAX_BYTES)?)
}

/// The text of the file `name` in `directory`, when it is there and holds
/// at most `most` bytes.
pub(crate) fn read(directory: &Path, name: &str, most: usize) -> Option<String> {
    let mut text = String::new();
    File::open(directory.join(name))
        .ok()?
        .take(most as u64 + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= most).then_some(text)
}

/// Keeps `server` in `directory`, replacing the file as a whole.
///
/// # Errors
///
/// An address the client would not use, or a file that cannot be written.
pub fn save(directory: &Path, server: &Url) -> std::io::Result<()> {
    if canonical(server.as_str()).is_none() {
        return Err(Error::new(ErrorKind::InvalidInput, "not a server address"));
    }
    replace(directory, FILE, server.as_str().as_bytes())
}

/// Remembers that this device used up the invitation of `ticket`.
///
/// # Errors
///
/// A file that cannot be written.
pub fn used(directory: &Path, ticket: &str) -> std::io::Result<()> {
    replace(directory, USED, &Sha256::digest(ticket))
}

/// Whether `ticket` is the last invitation this device used up.
#[must_use]
pub fn was_used(directory: &Path, ticket: &str) -> bool {
    fs::read(directory.join(USED)).is_ok_and(|kept| kept[..] == Sha256::digest(ticket)[..])
}

/// Writes the file `name` in `directory`, replacing it as a whole.
pub(crate) fn replace(directory: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    fs::create_dir_all(directory)?;
    let path = directory.join(name);
    let temporary = path.with_extension("new");
    let result = (|| {
        let mut file = File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, &path)?;
        #[cfg(target_os = "android")]
        File::open(directory)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of this test's own, removed when it is dropped.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path = std::env::temp_dir().join(format!(
                "paapeos-android-place-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_address_comes_back_as_it_was_kept() {
        let scratch = Scratch::new("round-trip");
        assert_eq!(load(&scratch.0), None);
        for address in [
            "https://paapeos.example.org/",
            "https://example.org:8443/paapeos/",
        ] {
            let server = Url::parse(address).unwrap();
            save(&scratch.0, &server).unwrap();
            assert_eq!(load(&scratch.0), Some(server));
        }
        assert!(!scratch.0.join("server.new").exists());
    }

    #[test]
    fn only_the_invitation_used_last_is_known_as_used() {
        let scratch = Scratch::new("used");
        assert!(!was_used(&scratch.0, "synthetic"));
        used(&scratch.0, "synthetic").unwrap();
        assert!(was_used(&scratch.0, "synthetic"));
        assert!(!was_used(&scratch.0, "another"));
        let kept = fs::read(scratch.0.join(USED)).unwrap();
        assert!(!kept.windows(9).any(|part| part == b"synthetic"));
        used(&scratch.0, "another").unwrap();
        assert!(was_used(&scratch.0, "another"));
        assert!(!was_used(&scratch.0, "synthetic"));
    }

    #[test]
    fn a_damaged_file_is_no_address() {
        let scratch = Scratch::new("damaged");
        fs::create_dir_all(&scratch.0).unwrap();
        for bytes in [
            Vec::new(),
            b"not an address".to_vec(),
            b"https://example.org".to_vec(),
            b"https://example.org/\n".to_vec(),
            b"https://example.org/device/enrol#synthetic".to_vec(),
            vec![0xff, 0xfe, 0x00],
            format!("https://example.org/{}/", "a".repeat(MAX_BYTES)).into_bytes(),
        ] {
            fs::write(scratch.0.join(FILE), &bytes).unwrap();
            assert_eq!(load(&scratch.0), None, "{} bytes", bytes.len());
        }
    }

    #[test]
    fn plain_http_to_another_machine_is_neither_kept_nor_read() {
        let scratch = Scratch::new("http");
        let server = Url::parse("http://example.org/").unwrap();
        assert!(save(&scratch.0, &server).is_err());
        assert!(!scratch.0.join(FILE).exists());
        fs::create_dir_all(&scratch.0).unwrap();
        fs::write(scratch.0.join(FILE), server.as_str()).unwrap();
        assert_eq!(load(&scratch.0), None);
    }
}
