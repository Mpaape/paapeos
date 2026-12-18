//! Where the web views keep their data (cookies, caches, storage, service
//! workers): a folder of the program in the user's local data directory,
//! never the roaming one, readable by the user only.
//!
//! The shell's web view gets one folder per server, named by a digest of
//! the server's address: what one server's pages leave on the local origin
//! (a service worker, storage) is never there when the program opens
//! another server's shell (ADR 42).

use paapeos_client::Url;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The program's own folder under `base`, the user's local data directory
/// (`%LOCALAPPDATA%` on Windows, `~/.local/share` on Linux,
/// `~/Library/Application Support` on macOS), or `None` when the system
/// names none.
#[must_use]
pub fn root(base: Option<PathBuf>) -> Option<PathBuf> {
    base.map(|dir| dir.join("paapeos-desktop"))
}

/// The folder of the user's local data directory: what [`root`] is given
/// when no `--data-dir` is.
#[must_use]
pub fn local_data_dir() -> Option<PathBuf> {
    dirs::data_local_dir()
}

/// The shell's folder for `server`: `shell/<digest>` under `root`, the
/// same for the same address on every run and different for any other.
///
/// # Examples
///
/// ```
/// use paapeos_client::Url;
/// use paapeos_desktop::profile::shell_dir;
/// use std::path::Path;
///
/// let root = Path::new("/data/paapeos-desktop");
/// let a = shell_dir(root, &Url::parse("https://a.homelab.example/")?);
/// let b = shell_dir(root, &Url::parse("https://b.homelab.example/")?);
/// assert_ne!(a, b);
/// assert!(a.starts_with("/data/paapeos-desktop/shell"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn shell_dir(root: &Path, server: &Url) -> PathBuf {
    let digest = Sha256::digest(server.as_str().as_bytes());
    let name: String = digest[..12].iter().map(|b| format!("{b:02x}")).collect();
    root.join("shell").join(name)
}

/// The shell's folder before any server is known (the address page).
#[must_use]
pub fn first_run_dir(root: &Path) -> PathBuf {
    root.join("shell").join("none")
}

/// The services' windows' folder.
#[must_use]
pub fn services_dir(root: &Path) -> PathBuf {
    root.join("services")
}

/// Creates `dir` and what leads to it, readable by the user only on Unix
/// (`0700`), before a web view writes in it; a folder that exists is made
/// so too.
///
/// # Errors
///
/// The [`std::io::Error`] of a folder that cannot be created or changed.
pub fn prepare(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    {
        // On Windows the folder is under the user's own profile, whose
        // permissions it inherits.
        std::fs::create_dir_all(dir)
    }
}

#[cfg(test)]
mod tests;
