//! Where the agent keeps what it needs between starts, and the machine
//! credential it got when it joined.
//!
//! Everything lives in one directory, [`AgentPaths`]: by default the
//! system's per-user data directory (`~/.local/share/paapeos-agent` on
//! Linux, `~/Library/Application Support/paapeos-agent` on macOS,
//! `%LOCALAPPDATA%\paapeos-agent` on Windows), or `PAAPEOS_AGENT_DIR`.
//!
//! The state file holds the credential. On Unix the directory is created
//! with mode `0700` and the file with `0600`, written to a temporary file
//! and renamed, so a crash never leaves half a credential; a state file
//! that others can read is refused. On Windows the per-user data directory
//! is readable only by its user, the administrators and the system, which
//! is the access list the file inherits.

use paapeos_core::pool::{Gpu, MachineId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// The name of the agent's directory under the system's data directory.
pub const DIR_NAME: &str = "paapeos-agent";

/// The environment variable that names the agent's directory.
pub const DIR_ENV: &str = "PAAPEOS_AGENT_DIR";

/// The files and directories of one agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentPaths {
    root: PathBuf,
}

impl AgentPaths {
    /// The paths under `root`.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> AgentPaths {
        AgentPaths { root: root.into() }
    }

    /// `PAAPEOS_AGENT_DIR` when set, else the system's per-user data
    /// directory; `None` when the system has none.
    #[must_use]
    pub fn default_root() -> Option<PathBuf> {
        match std::env::var_os(DIR_ENV) {
            Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
            _ => dirs::data_local_dir().map(|dir| dir.join(DIR_NAME)),
        }
    }

    /// The directory itself.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The state file: server, machine, credential.
    #[must_use]
    pub fn state_file(&self) -> PathBuf {
        self.root.join("state.toml")
    }

    /// What `run` last did, for `status`. Holds no secret.
    #[must_use]
    pub fn status_file(&self) -> PathBuf {
        self.root.join("status.json")
    }

    /// The file `run` holds locked while it works.
    #[must_use]
    pub fn lock_file(&self) -> PathBuf {
        self.root.join("run.lock")
    }

    /// Where every attempt gets its own scratch directory.
    #[must_use]
    pub fn work_dir(&self) -> PathBuf {
        self.root.join("work")
    }

    /// Where the secrets a task may name live, one file per secret.
    #[must_use]
    pub fn secrets_dir(&self) -> PathBuf {
        self.root.join("secrets")
    }

    /// Where input bundles are looked up, by digest.
    #[must_use]
    pub fn bundles_dir(&self) -> PathBuf {
        self.root.join("bundles")
    }

    /// Where the images of virtual machines are, each a file named by its
    /// content (`sha256-<64 hexadecimal digits>.qcow2`).
    #[must_use]
    pub fn images_dir(&self) -> PathBuf {
        self.root.join("images")
    }

    /// Where the agent asks root's helper for an upgrade (ADR 53): a
    /// version. The path unit of `deploy/agent` watches it.
    #[must_use]
    pub fn upgrade_request(&self) -> PathBuf {
        self.root.join("upgrade.request")
    }

    /// The version last asked for, so that it is not asked for again soon.
    #[must_use]
    pub fn upgrade_asked(&self) -> PathBuf {
        self.root.join("upgrade.asked")
    }

    /// Where the agent asks root's helper for the system's security updates
    /// (ADR 56): an empty file. The path unit of `deploy/agent` watches it.
    #[must_use]
    pub fn updates_request(&self) -> PathBuf {
        self.root.join("updates.request")
    }

    /// The run of security updates last asked for.
    #[must_use]
    pub fn updates_asked(&self) -> PathBuf {
        self.root.join("updates.asked")
    }

    /// Creates the directory (mode `0700` on Unix) and its work directory.
    ///
    /// # Errors
    ///
    /// The I/O error that stopped it.
    pub fn create(&self) -> std::io::Result<()> {
        create_private_dir(&self.root)?;
        std::fs::create_dir_all(self.work_dir())
    }
}

/// A directory only its owner can enter (on Unix); missing parents are
/// created too.
pub(crate) fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// What the agent remembers about the pool it joined.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    /// The server's address, as given at join. The agent talks to it and
    /// nowhere else.
    pub server: String,
    /// The machine's id in the pool.
    pub machine: MachineId,
    /// The machine's name in the pool.
    pub name: String,
    /// The machine credential: a bearer token with the machine's role.
    pub credential: String,
    /// The machine's physical identity, kept so that joining again from
    /// this directory replaces the machine instead of adding a twin.
    pub identity: String,
    /// When it joined, in seconds since 1970 (UTC).
    pub joined_unix: u64,
    /// The labels it announces, all under `self.`.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// The most attempts it runs at once, when not one per processor.
    #[serde(default)]
    pub max_tasks: Option<u32>,
    /// The group of machines whose scratch space is the same storage.
    #[serde(default)]
    pub storage_group: Option<String>,
    /// A certificate authority (PEM) to trust besides the usual ones.
    #[serde(default)]
    pub ca_pem: Option<String>,
    /// The GPUs declared on `join`, for those the agent cannot detect.
    #[serde(default)]
    pub gpus: Vec<Gpu>,
    /// Whether the machine is a phone (`join --phone`, or `phone = true`
    /// here).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub phone: bool,
    /// Whether it offers virtual machines where it can run them (`join
    /// --virtual-machines`, or `virtual_machines = false` here); `run` may
    /// be told otherwise.
    #[serde(default = "yes", skip_serializing_if = "Clone::clone")]
    pub virtual_machines: bool,
}

fn yes() -> bool {
    true
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State")
            .field("server", &self.server)
            .field("machine", &self.machine)
            .field("name", &self.name)
            .field("credential", &"[hidden]")
            .field("identity", &self.identity)
            .field("joined_unix", &self.joined_unix)
            .field("labels", &self.labels)
            .field("max_tasks", &self.max_tasks)
            .field("storage_group", &self.storage_group)
            .field("ca_pem", &self.ca_pem.as_ref().map(|_| "[set]"))
            .field("gpus", &self.gpus)
            .finish()
    }
}

/// Why the state file could not be read or written.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StateError {
    /// Reading or writing failed.
    #[error("{path}: {source}")]
    Io {
        /// The file.
        path: PathBuf,
        /// What failed.
        source: std::io::Error,
    },
    /// The file is not a state file.
    #[error("{path} is not a valid state file: {message}")]
    Invalid {
        /// The file.
        path: PathBuf,
        /// What is wrong.
        message: String,
    },
    /// Others than its owner may read the file, which holds a credential.
    #[error(
        "{path} can be read by other users (mode {mode:o}); it holds the machine credential. \
         Make it private (chmod 600) and, if others may have read it, remove the machine \
         and join again"
    )]
    NotPrivate {
        /// The file.
        path: PathBuf,
        /// Its permission bits.
        mode: u32,
    },
}

impl State {
    /// Reads the state file at `path`; `None` when there is none.
    ///
    /// # Errors
    ///
    /// [`StateError::NotPrivate`] when others may read it (on Unix), and
    /// any other [`StateError`].
    pub fn load(path: &Path) -> Result<Option<State>, StateError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(StateError::Io {
                    path: path.to_path_buf(),
                    source,
                })
            }
        };
        check_private(path)?;
        toml::from_str(&text)
            .map(Some)
            .map_err(|error| StateError::Invalid {
                path: path.to_path_buf(),
                message: error.message().to_string(),
            })
    }

    /// Writes the state file at `path`: to a temporary file only its owner
    /// can read, then renamed over the old one.
    ///
    /// # Errors
    ///
    /// [`StateError::Io`].
    pub fn save(&self, path: &Path) -> Result<(), StateError> {
        let io = |source| StateError::Io {
            path: path.to_path_buf(),
            source,
        };
        let text = toml::to_string(self).map_err(|error| StateError::Invalid {
            path: path.to_path_buf(),
            message: error.to_string(),
        })?;
        if let Some(dir) = path.parent() {
            create_private_dir(dir).map_err(io)?;
        }
        let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
        let _ = std::fs::remove_file(&temporary);
        let mut file = private_file(&temporary).map_err(io)?;
        let written = file
            .write_all(text.as_bytes())
            .and_then(|()| file.sync_all());
        drop(file);
        if let Err(source) = written.and_then(|()| std::fs::rename(&temporary, path)) {
            let _ = std::fs::remove_file(&temporary);
            return Err(io(source));
        }
        Ok(())
    }

    /// Removes the state file at `path`; nothing when there is none.
    ///
    /// # Errors
    ///
    /// [`StateError::Io`].
    pub fn remove(path: &Path) -> Result<(), StateError> {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(StateError::Io {
                path: path.to_path_buf(),
                source,
            }),
        }
    }
}

/// A new file only its owner can read and write (mode `0600` on Unix).
fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Refuses a file that others than its owner may read (on Unix).
#[allow(clippy::unnecessary_wraps)]
fn check_private(path: &Path) -> Result<(), StateError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)
            .map_err(|source| StateError::Io {
                path: path.to_path_buf(),
                source,
            })?
            .permissions()
            .mode();
        if mode & 0o077 != 0 {
            return Err(StateError::NotPrivate {
                path: path.to_path_buf(),
                mode: mode & 0o777,
            });
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// A scratch directory for tests, removed when dropped.
#[cfg(test)]
pub(crate) struct TempDir(pub PathBuf);

#[cfg(test)]
impl TempDir {
    pub(crate) fn new(name: &str) -> TempDir {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "paapeos-agent-test-{}-{name}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }
}

#[cfg(test)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        State {
            server: "https://paapeos.example.org".into(),
            machine: MachineId(3),
            name: "desk".into(),
            credential: "pe_machine_secret-value".into(),
            identity: "0123456789abcdef0123".into(),
            joined_unix: 100,
            labels: BTreeMap::from([("self.zone".into(), "attic".into())]),
            max_tasks: Some(2),
            storage_group: None,
            ca_pem: None,
            gpus: vec![
                crate::gpu::parse_declared("id=0,vendor=amd,memory=8GiB").unwrap(),
                crate::gpu::parse_declared("id=1").unwrap(),
            ],
            phone: true,
            virtual_machines: false,
        }
    }

    #[test]
    fn the_state_survives_a_round_trip_and_hides_its_credential() {
        let dir = TempDir::new("state");
        let paths = AgentPaths::new(dir.0.join("agent"));
        paths.create().unwrap();
        assert_eq!(State::load(&paths.state_file()).unwrap(), None);
        state().save(&paths.state_file()).unwrap();
        assert_eq!(State::load(&paths.state_file()).unwrap(), Some(state()));
        assert!(!format!("{:?}", state()).contains("secret-value"));
        // A file of before offers them, and one that does says nothing.
        let mut offers = state();
        offers.virtual_machines = true;
        let text = toml::to_string(&offers).unwrap();
        assert!(!text.contains("virtual_machines"), "{text}");
        assert_eq!(toml::from_str::<State>(&text).unwrap(), offers);
        // Saving again replaces it, and leaves no temporary file behind.
        let mut other = state();
        other.name = "desk-2".into();
        other.save(&paths.state_file()).unwrap();
        assert_eq!(
            State::load(&paths.state_file()).unwrap().unwrap().name,
            "desk-2"
        );
        let files = std::fs::read_dir(paths.root()).unwrap().count();
        assert_eq!(files, 2, "state.toml and work/");
        State::remove(&paths.state_file()).unwrap();
        State::remove(&paths.state_file()).unwrap();
        assert_eq!(State::load(&paths.state_file()).unwrap(), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_credential_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("private");
        let paths = AgentPaths::new(dir.0.join("agent"));
        state().save(&paths.state_file()).unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&paths.state_file()), 0o600);
        assert_eq!(mode(paths.root()), 0o700);

        std::fs::set_permissions(paths.state_file(), std::fs::Permissions::from_mode(0o644))
            .unwrap();
        let error = State::load(&paths.state_file()).unwrap_err();
        assert!(matches!(error, StateError::NotPrivate { mode: 0o644, .. }));
        assert!(!error.to_string().contains("secret-value"));
    }

    #[test]
    fn a_broken_state_file_says_so() {
        let dir = TempDir::new("broken");
        let path = dir.0.join("state.toml");
        private_file(&path)
            .unwrap()
            .write_all(b"server = 1")
            .unwrap();
        assert!(matches!(
            State::load(&path),
            Err(StateError::Invalid { .. })
        ));
    }
}
