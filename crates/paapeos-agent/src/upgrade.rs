//! Upgrades of the agent (ADR 53), in two halves with a privilege boundary
//! between them.
//!
//! The agent, without privileges, only **asks**: it writes the version the
//! server named into a file of its directory. The **helper**
//! (`paapeos-agent upgrade`, [`Helper`]) runs as root, once per request. It
//! trusts nothing the agent's account can write: tasks run under it. What
//! may be installed is decided by the limit in the helper's own arguments
//! and by the project's signature, both checked here.

use crate::state::AgentPaths;
use flate2::read::GzDecoder;
use paapeos_core::model::time::now_unix;
use paapeos_core::pool::{valid_version, UpgradeMode, UpgradeSettings};
use paapeos_provenance::sigstore::Trust;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The version of this agent.
pub(crate) const RUNNING: &str = env!("CARGO_PKG_VERSION");

/// How long the agent does not ask for the same version again. Less than
/// the server waits, so that its next night is not missed.
const ASK_AGAIN: Duration = Duration::from_secs(12 * 3600);

/// Whether `mode` lets an agent of version `current` go to `offered`.
fn allows(mode: UpgradeMode, current: &str, offered: &str) -> bool {
    UpgradeSettings {
        mode,
        ..UpgradeSettings::default()
    }
    .allows(Some(current), offered)
}

/// Whether the agent of `paths` should ask for `offered`: within the
/// owner's limit, and not asked for lately (it would then have been refused,
/// or put back).
pub(crate) fn worth_asking(limit: UpgradeMode, paths: &AgentPaths, offered: &str) -> bool {
    let asked = paths.upgrade_asked();
    let lately = std::fs::metadata(&asked)
        .and_then(|metadata| metadata.modified())
        .is_ok_and(|at| at.elapsed().is_ok_and(|age| age < ASK_AGAIN));
    allows(limit, RUNNING, offered)
        && !(lately && std::fs::read_to_string(&asked).is_ok_and(|text| text == offered))
}

/// Asks the helper for `version`, and remembers it.
pub(crate) fn ask(paths: &AgentPaths, version: &str) -> std::io::Result<()> {
    std::fs::write(paths.upgrade_asked(), version)?;
    let request = paths.upgrade_request();
    // Whole or not there: the helper starts as soon as it is.
    let new = request.with_extension("new");
    std::fs::write(&new, version)?;
    std::fs::rename(&new, &request)
}

/// Most bytes of a request: a version is at most 64.
const REQUEST_MAX: u64 = 128;
/// Most bytes read of the agent's `status.json`.
const STATUS_MAX: u64 = 4 << 20;
/// Most bytes of `SHA256SUMS` and of its bundle.
const SUMS_MAX: usize = 1 << 20;
/// Most bytes of the archive.
const ARCHIVE_MAX: usize = 128 << 20;
/// Most bytes of the program inside it.
const PROGRAM_MAX: u64 = 512 << 20;

/// Why the helper did not leave a new agent working.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UpgradeError {
    /// Nothing was changed.
    #[error("refused: {0}; the agent stays as it was")]
    Refused(String),
    /// The new agent was installed and the old one is back.
    #[error("{0}; the agent before it was put back")]
    PutBack(String),
    /// The old one could not be put back.
    #[error("{0}")]
    Broken(String),
}

fn refused(why: impl Into<String>) -> UpgradeError {
    UpgradeError::Refused(why.into())
}

/// What running a program's `install` came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installed {
    /// The service runs that program.
    Done,
    /// It refused before changing anything.
    Refused(String),
    /// It failed; what it left is not known.
    Failed(String),
}

/// The root helper: what it may do, and where. Everything here comes from
/// its own arguments, the system's layout and this build.
pub struct Helper<'a> {
    /// The agent's request, a file the agent's account writes.
    pub request: PathBuf,
    /// The agent's status, a file the agent's account writes.
    pub status: PathBuf,
    /// The directory only root enters.
    pub state: PathBuf,
    /// The installed program.
    pub program: PathBuf,
    /// Its version.
    pub installed: String,
    /// How far from it an upgrade may go.
    pub within: UpgradeMode,
    /// Where the release files are, one directory per version.
    pub source: String,
    /// The repository whose release workflow must have signed them.
    pub repository: String,
    /// The Sigstore that must have vouched for it:
    /// [`Trust::public_good`] everywhere but in tests.
    pub trust: Trust,
    /// The system a release's archive is for, such as
    /// `x86_64-unknown-linux-musl`.
    pub target: String,
    /// How long the downloads may take in all. Less than the agent waits
    /// without work, so that no work is cut by an upgrade that comes late.
    pub download: Duration,
    /// How long the new agent has to reach its server.
    pub patience: Duration,
    /// Runs a program's `install`.
    pub install: &'a dyn Fn(&Path) -> Installed,
}

impl Helper<'_> {
    /// Takes the request and does it; answers the version that now runs.
    ///
    /// # Errors
    ///
    /// [`UpgradeError`], whose text says which check failed and in what
    /// state the agent was left.
    pub async fn run(&self) -> Result<String, UpgradeError> {
        let version = take_request(&self.request)?;
        self.permitted(&version)?;
        println!(
            "upgrading from {} to {version}, from {}",
            self.installed, self.source
        );
        let work = self.state.join("work");
        fresh_dir(&work).map_err(|error| refused(format!("{}: {error}", work.display())))?;
        let done = self.replace(&version, &work).await;
        // What was put back came from here: kept when that failed.
        if !matches!(done, Err(UpgradeError::Broken(_))) {
            let _ = std::fs::remove_dir_all(&work);
        }
        done.map(|()| version)
    }

    /// Refuses a version that is not newer, or beyond the limit.
    fn permitted(&self, version: &str) -> Result<(), UpgradeError> {
        let installed = &self.installed;
        if !allows(UpgradeMode::Any, installed, version) {
            return Err(refused(format!(
                "{version} is not a release newer than the installed {installed}"
            )));
        }
        if !allows(self.within, installed, version) {
            return Err(refused(format!(
                "{version} is further from the installed {installed} than this machine's \
                 --upgrades allows"
            )));
        }
        Ok(())
    }

    /// Fetches `version` into `work`, installs it, and goes back when it
    /// does not work.
    async fn replace(&self, version: &str, work: &Path) -> Result<(), UpgradeError> {
        let new = tokio::time::timeout(self.download, self.fetch(version, work))
            .await
            .map_err(|_| {
                refused(format!(
                    "{version} was not downloaded in {} seconds",
                    self.download.as_secs()
                ))
            })??;
        let old = work.join("before");
        std::fs::copy(&self.program, &old).map_err(|error| {
            refused(format!(
                "cannot keep a copy of {}: {error}",
                self.program.display()
            ))
        })?;
        let why = match (self.install)(&new) {
            Installed::Refused(why) => return Err(refused(why)),
            Installed::Failed(why) => format!("installing {version} failed ({why})"),
            Installed::Done => {
                if self.reaches_its_server().await {
                    return Ok(());
                }
                format!(
                    "the agent {version} did not reach its server in {} seconds",
                    self.patience.as_secs()
                )
            }
        };
        println!("{why}: putting {} back", self.installed);
        match (self.install)(&old) {
            Installed::Done => Err(UpgradeError::PutBack(why)),
            Installed::Refused(error) | Installed::Failed(error) => {
                Err(UpgradeError::Broken(format!(
                    "{why}, and the agent before it could not be put back ({error}): it is in {}; \
                     run its install",
                    old.display()
                )))
            }
        }
    }

    /// Downloads the program of `version` into `work`, once the release is
    /// proven signed and the archive is the one it lists.
    async fn fetch(&self, version: &str, work: &Path) -> Result<PathBuf, UpgradeError> {
        // Release files are often served from another host after a redirect;
        // an https source never goes on to http.
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(300))
            .redirect(reqwest::redirect::Policy::limited(10))
            .https_only(self.source.starts_with("https://"))
            .user_agent(concat!("paapeos-agent/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| refused(format!("cannot build the HTTP client: {error}")))?;
        let base = format!("{}/v{version}", self.source);
        let sums = read(&http, &format!("{base}/SHA256SUMS"), SUMS_MAX).await?;
        let bundle = read(&http, &format!("{base}/SHA256SUMS.sigstore.json"), SUMS_MAX).await?;
        let release = paapeos_provenance::check_with(
            &self.trust,
            // The release of everything: one of a program alone, signed for
            // another tag, never proves an agent.
            &paapeos_provenance::Tag::Release(version.into()),
            &self.source,
            &self.repository,
            &sums,
            &bundle,
        )
        .map_err(|error| refused(error.to_string()))?;
        println!("SHA256SUMS is signed by {}", release.signer);

        let name = format!("paapeos-agent-{version}-{}", self.target);
        let archive = format!("{name}.tar.gz");
        let listed = release
            .sums
            .iter()
            .find(|sum| sum.name == archive)
            .ok_or_else(|| refused(format!("release {version} has no {archive}")))?;
        let bytes = read(&http, &format!("{base}/{archive}"), ARCHIVE_MAX).await?;
        let sum: String = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if sum != listed.sha256 {
            return Err(refused(format!(
                "{archive} does not match its checksum in SHA256SUMS (it lists {}, this is {sum})",
                listed.sha256
            )));
        }
        let program = work.join("paapeos-agent");
        unpack(&bytes, &format!("{name}/paapeos-agent"), &program)
            .map_err(|error| refused(format!("{archive}: {error}")))?;
        Ok(program)
    }

    /// Whether the agent that starts now has a heartbeat answered in time.
    async fn reaches_its_server(&self) -> bool {
        /// Of `status.json`, all that is read, so that another version's
        /// can be.
        #[derive(Deserialize)]
        struct Contact {
            last_heartbeat_unix: Option<u64>,
        }
        let since = now_unix();
        let limit = tokio::time::Instant::now() + self.patience;
        loop {
            // The old agent stopped before `since`.
            let answered = read_untrusted(&self.status, STATUS_MAX)
                .ok()
                .and_then(|text| serde_json::from_str::<Contact>(&text).ok())
                .and_then(|contact| contact.last_heartbeat_unix)
                .is_some_and(|at| at > since);
            if answered {
                return true;
            }
            if tokio::time::Instant::now() >= limit {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}

/// Reads and deletes the request at `path`. It is deleted whatever it holds:
/// while it is there, the path unit starts the helper again.
fn take_request(path: &Path) -> Result<String, UpgradeError> {
    let text = read_untrusted(path, REQUEST_MAX);
    std::fs::remove_file(path)
        .or_else(|_| std::fs::remove_dir(path))
        .map_err(|error| refused(format!("cannot take the request: {error}")))?;
    let text = text.map_err(|error| refused(format!("the request {error}")))?;
    let version = text.strip_suffix('\n').unwrap_or(&text);
    // What else it held is not repeated: it is anyone's text.
    if !valid_version(version) {
        return Err(refused("the request is not a version"));
    }
    Ok(version.to_string())
}

/// Reads a file another account may have put there: a regular file of at
/// most `max` bytes, never through a link.
fn read_untrusted(path: &Path, max: u64) -> Result<String, String> {
    let link = std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_symlink());
    if link {
        return Err("is a link, which is never followed".into());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A link put there since fails to open, and a pipe does not wait.
        options.custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|error| format!("cannot be read: {error}"))?;
    if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return Err("is not a regular file".into());
    }
    let mut text = String::new();
    file.take(max + 1)
        .read_to_string(&mut text)
        .map_err(|error| format!("cannot be read: {error}"))?;
    if text.len() as u64 > max {
        return Err(format!("is longer than {max} bytes"));
    }
    Ok(text)
}

/// An empty directory at `path` that only its owner enters.
fn fresh_dir(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    if let Some(parent) = path.parent() {
        crate::state::create_private_dir(parent)?;
    }
    crate::state::create_private_dir(path)
}

/// The body at `url`, given up as soon as it passes `max` bytes.
async fn read(http: &reqwest::Client, url: &str, max: usize) -> Result<Vec<u8>, UpgradeError> {
    let unreadable = |error: String| refused(format!("{url} could not be read: {error}"));
    let mut response = http
        .get(url)
        .send()
        .await
        .map_err(|error| unreadable(error.to_string()))?;
    if !response.status().is_success() {
        return Err(unreadable(format!("answered {}", response.status())));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| unreadable(error.to_string()))?
    {
        if body.len() + chunk.len() > max {
            return Err(unreadable(format!("longer than {max} bytes")));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Writes the file `entry` of a `.tar.gz` to `to`, as a program. Nothing
/// else of the archive is written, and no name of it is used.
fn unpack(archive: &[u8], entry: &str, to: &Path) -> Result<(), String> {
    let mut archive = tar::Archive::new(GzDecoder::new(archive));
    let broken = |error: std::io::Error| format!("cannot be unpacked: {error}");
    for file in archive.entries().map_err(broken)? {
        let file = file.map_err(broken)?;
        let wanted = file.header().entry_type().is_file()
            && file.path().map_err(broken)?.as_ref() == Path::new(entry);
        if !wanted {
            continue;
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o700);
        }
        let mut out = options.open(to).map_err(broken)?;
        let size = std::io::copy(&mut file.take(PROGRAM_MAX + 1), &mut out).map_err(broken)?;
        if size > PROGRAM_MAX {
            return Err(format!("its program is longer than {PROGRAM_MAX} bytes"));
        }
        return out.sync_all().map_err(broken);
    }
    Err(format!("holds no {entry}"))
}

#[cfg(test)]
mod tests;
