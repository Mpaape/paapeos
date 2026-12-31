//! A newer version of this client, from the server it is signed in to and
//! from nowhere else: when to look, whether what the server offers is for
//! this device, the download, and the checks before Android's installer.
//!
//! The server already checked who published the package. The phone checks
//! the bytes against what the server said, and that the package is this
//! application, the version offered, newer than the one installed and
//! signed with the same key.

use crate::place;
use paapeos_client::{Client, ClientError};
use paapeos_core::apps::Version;
use paapeos_core::contract::ApiVersion;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::updates::index::{Offer, OfferFile};
pub use paapeos_desktop::download::Cancel;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// The key of this client among the programs a server keeps.
const KEY: &str = "android";
/// The file's name, beside the server's address.
const FILE: &str = "updates";
/// The largest file of its own the client reads.
const MAX_BYTES: usize = 16 * 1024;
/// How many versions a person may have silenced.
const MAX_SILENCED: usize = 64;
/// Seconds from one look to the next.
const EVERY: u64 = 12 * 3600;
/// How often the page is told how much has arrived.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// What the client remembers about updates between runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// When it last looked, in seconds since 1970.
    pub looked_at: u64,
    /// The versions a person does not want to be reminded of.
    pub silenced: Vec<String>,
}

impl Kept {
    /// What `directory` keeps. No file, or a damaged one, is an empty one.
    #[must_use]
    pub fn load(directory: &Path) -> Kept {
        place::read(directory, FILE, MAX_BYTES)
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Keeps it in `directory`, replacing the file as a whole.
    ///
    /// # Errors
    ///
    /// A file that cannot be written.
    pub fn save(&self, directory: &Path) -> std::io::Result<()> {
        place::replace(directory, FILE, &serde_json::to_vec(self)?)
    }

    /// Does not offer `version` again, unless a person looks by hand.
    pub fn silence(&mut self, version: &Version) {
        if self.silences(version) {
            return;
        }
        self.silenced.push(version.to_string());
        let extra = self.silenced.len().saturating_sub(MAX_SILENCED);
        self.silenced.drain(..extra);
    }

    fn silences(&self, version: &Version) -> bool {
        self.silenced.iter().any(|silenced| {
            silenced
                .parse()
                .is_ok_and(|silenced: Version| silenced == *version)
        })
    }
}

/// This client's own version: the one `packaging/android/build.sh` was given,
/// since a client released alone is ahead of the rest, else Cargo's.
///
/// # Panics
///
/// Never in a package: `build.gradle` refuses a version that is not one.
#[must_use]
pub fn own_version() -> Version {
    option_env!("PAAPEOS_ANDROID_VERSION")
        .unwrap_or(env!("CARGO_PKG_VERSION"))
        .parse()
        .expect("the version this was built as is a semantic version")
}

/// What the packages for this device's processor are called in an index.
#[must_use]
pub fn platform() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "android-arm64"
    } else {
        "android-x86_64"
    }
}

/// Whether it is time to look again at `now`: twelve hours after the last
/// look, whatever it answered, or when the clock went back behind it.
#[must_use]
pub fn due(now: u64, kept: &Kept) -> bool {
    now.checked_sub(kept.looked_at)
        .is_none_or(|passed| passed >= EVERY)
}

/// A newer version of this client that a server hands to whoever asks, for
/// the pages before anybody is signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Newer {
    /// The address of that server.
    pub server: String,
    /// The version.
    pub version: Version,
}

impl Newer {
    /// The page of that server that starts the download and shows the steps,
    /// for the person's browser.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_android::update::Newer;
    ///
    /// let newer = Newer {
    ///     server: "https://paapeos.example.org/".into(),
    ///     version: "1.3.0".parse().unwrap(),
    /// };
    /// assert_eq!(newer.page(), "https://paapeos.example.org/get/android?start=1");
    /// ```
    #[must_use]
    pub fn page(&self) -> String {
        format!("{}/get/android?start=1", self.server.trim_end_matches('/'))
    }
}

/// The version of this client that the server at `server` hands out, by what
/// it `said` of itself, when it is newer than `own`.
#[must_use]
pub fn newer(server: &str, said: &ApiVersion, own: &Version) -> Option<Newer> {
    let version: Version = said.android.as_deref()?.parse().ok()?;
    (version > *own).then(|| Newer {
        server: server.to_owned(),
        version,
    })
}

/// A newer version for this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// What the server offers.
    pub offer: Offer,
    /// Its package for this device.
    pub file: OfferFile,
}

impl Found {
    /// The release's page, when it is one a browser may open.
    #[must_use]
    pub fn page(&self) -> Option<String> {
        self.offer
            .page
            .clone()
            .filter(|page| page.starts_with("https://"))
    }
}

/// What to do about an offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Nothing: it is not newer, not for this device, or silenced.
    Nothing,
    /// Ask the person.
    Offer(Box<Found>),
}

/// What to do about `offer` on a device of `platform` that runs `own`.
/// A look `by_hand` also offers a version that was silenced.
#[must_use]
pub fn decide(own: &Version, offer: Offer, platform: &str, kept: &Kept, by_hand: bool) -> Step {
    if offer.key != KEY || offer.version <= *own || (!by_hand && kept.silences(&offer.version)) {
        return Step::Nothing;
    }
    let file = offer
        .files
        .iter()
        .find(|file| file.platform == platform && path_on_server(file).is_some())
        .cloned();
    match file {
        Some(file) => Step::Offer(Box::new(Found { offer, file })),
        None => Step::Nothing,
    }
}

/// The path of `file` for the client. Only a path of the server's own API:
/// the request carries the device's credential, so an address that leads
/// anywhere else is no file.
fn path_on_server(file: &OfferFile) -> Option<&str> {
    file.url
        .strip_prefix('/')
        .filter(|path| path.starts_with("api/v1/"))
}

/// Asks the server which version of this client it offers. `None` when it
/// offers none, as an older server does.
///
/// # Errors
///
/// Any other [`ClientError`].
pub async fn look(client: &Client) -> Result<Option<Offer>, ClientError> {
    match client.get("api/v1/updates/programs/android").await {
        Ok(offer) => Ok(Some(offer)),
        Err(ClientError::NotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// What a look ends in, for the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The screen stays as it is.
    Quiet,
    /// A person asked, and there is nothing newer.
    Nothing,
    /// A person asked, and the server could not be.
    Failed(Failure),
    /// There is a newer version.
    Offer(Box<Found>),
}

/// Looks, and says what to show on a device of `platform` that runs `own`.
/// Only a look `by_hand` says that there is nothing, or why it failed.
pub async fn ask(
    client: &Client,
    own: &Version,
    platform: &str,
    kept: &Kept,
    by_hand: bool,
) -> Answer {
    let step = match look(client).await {
        Ok(Some(offer)) => decide(own, offer, platform, kept, by_hand),
        Ok(None) => Step::Nothing,
        Err(error) if by_hand => return Answer::Failed(Failure::Look(error.to_string())),
        Err(_) => Step::Nothing,
    };
    match step {
        Step::Offer(found) => Answer::Offer(found),
        Step::Nothing if by_hand => Answer::Nothing,
        Step::Nothing => Answer::Quiet,
    }
}

/// Why an update did not go ahead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The server could not be asked.
    Look(String),
    /// The download broke or was refused.
    Download(String),
    /// A person cancelled it.
    Cancelled,
    /// The file is longer or shorter than the server said.
    Size,
    /// Its bytes are not the ones the server said.
    Sum,
    /// The file could not be written.
    File(String),
    /// Android reads no package in it, or did not describe the one installed.
    Unreadable,
    /// The package is not one to install over this one.
    Refused(Refusal),
    /// Android did not open its installer.
    Installer,
}

/// Which check a downloaded package did not pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// It is another application.
    Package,
    /// It is not the version offered.
    Version,
    /// It is not newer than the one installed, as Android counts.
    Code,
    /// It is signed with another key.
    Certificate,
    /// Android did not say which key signed it, or the one installed.
    Unsigned,
}

impl Failure {
    /// What to tell a person, in `lang`.
    #[must_use]
    pub fn text(&self, i18n: &I18n, lang: Lang) -> String {
        let (key, reason) = match self {
            Failure::Look(reason) => ("android.update.why.look", reason.as_str()),
            Failure::Download(reason) => ("android.update.why.download", reason.as_str()),
            Failure::File(reason) => ("android.update.why.file", reason.as_str()),
            Failure::Cancelled => ("android.update.why.cancelled", ""),
            Failure::Size => ("android.update.why.size", ""),
            Failure::Sum => ("android.update.why.sum", ""),
            Failure::Unreadable => ("android.update.why.unreadable", ""),
            Failure::Installer => ("android.update.why.installer", ""),
            Failure::Refused(Refusal::Package) => ("android.update.why.package", ""),
            Failure::Refused(Refusal::Version) => ("android.update.why.version", ""),
            Failure::Refused(Refusal::Code) => ("android.update.why.code", ""),
            Failure::Refused(Refusal::Certificate) => ("android.update.why.certificate", ""),
            Failure::Refused(Refusal::Unsigned) => ("android.update.why.unsigned", ""),
        };
        i18n.t(lang, key).replace("{reason}", reason)
    }
}

/// A package on its way: it goes to a file of its own, which takes the
/// package's name only once its size and SHA-256 are the ones expected, and
/// is removed otherwise.
struct Receiving<P> {
    file: File,
    part: PathBuf,
    path: PathBuf,
    size: u64,
    sha256: String,
    hash: Sha256,
    written: u64,
    cancel: Cancel,
    /// Why a write was refused, which the client's error says less well.
    failed: Option<Failure>,
    progress: P,
    told: Option<Instant>,
}

impl<P: FnMut(u64, u64)> Receiving<P> {
    fn create(
        path: PathBuf,
        expected: &OfferFile,
        cancel: Cancel,
        progress: P,
    ) -> std::io::Result<Receiving<P>> {
        // One that was cancelled may still be ending: never the same file.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        if let Some(directory) = path.parent() {
            fs::create_dir_all(directory)?;
        }
        let part = path.with_extension(format!("{}.part", NEXT.fetch_add(1, Ordering::Relaxed)));
        Ok(Receiving {
            file: File::create(&part)?,
            part,
            path,
            size: expected.size,
            sha256: expected.sha256.clone(),
            hash: Sha256::new(),
            written: 0,
            cancel,
            failed: None,
            progress,
            told: None,
        })
    }

    fn take(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        if self.cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        let written = self.written + bytes.len() as u64;
        if written > self.size {
            return Err(Failure::Size);
        }
        self.file
            .write_all(bytes)
            .map_err(|error| Failure::File(error.to_string()))?;
        self.hash.update(bytes);
        self.written = written;
        if self
            .told
            .is_none_or(|told| told.elapsed() >= PROGRESS_EVERY)
        {
            self.told = Some(Instant::now());
            (self.progress)(written, self.size);
        }
        Ok(())
    }

    fn finish(self) -> Result<PathBuf, Failure> {
        if self.cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        if self.written != self.size {
            return Err(Failure::Size);
        }
        if hex(&self.hash.clone().finalize()) != self.sha256 {
            return Err(Failure::Sum);
        }
        self.file
            .sync_all()
            .and_then(|()| fs::rename(&self.part, &self.path))
            .map_err(|error| Failure::File(error.to_string()))?;
        Ok(self.path.clone())
    }
}

impl<P: FnMut(u64, u64)> Write for Receiving<P> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        match self.take(bytes) {
            Ok(()) => Ok(bytes.len()),
            Err(failure) => {
                self.failed = Some(failure);
                Err(std::io::Error::other("the download stopped"))
            }
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl<P> Drop for Receiving<P> {
    /// After [`Receiving::finish`] renamed it there is nothing to remove.
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.part);
    }
}

/// Downloads `found` into `directory`, telling `progress` how many bytes of
/// how many arrived, at most four times a second. Returns the package, whose
/// size and SHA-256 are the ones the server said.
///
/// # Errors
///
/// Why there is no package. No file of the download is left behind.
pub async fn fetch(
    client: &Client,
    found: &Found,
    directory: &Path,
    cancel: &Cancel,
    progress: impl FnMut(u64, u64) + Send,
) -> Result<PathBuf, Failure> {
    let address = path_on_server(&found.file)
        .ok_or_else(|| Failure::Download("the server gave no address of its own".into()))?;
    let path = directory.join(format!("paapeos-android-{}.apk", found.offer.version));
    let mut out = Receiving::create(path, &found.file, cancel.clone(), progress)
        .map_err(|error| Failure::File(error.to_string()))?;
    let result = tokio::select! {
        result = client.download(address, &mut out) => result,
        () = cancel.wait() => return Err(Failure::Cancelled),
    };
    match result {
        Ok(_) => out.finish(),
        Err(error) => Err(out
            .failed
            .take()
            .unwrap_or_else(|| Failure::Download(error.to_string()))),
    }
}

/// `bytes` in lower-case hexadecimal.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What Android says about a package, installed or in a file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Package {
    /// The application's id.
    pub name: String,
    /// Its version, as people read it.
    pub version_name: String,
    /// The number Android compares versions by.
    pub version_code: i64,
    /// The SHA-256 of each certificate that signs it, in order. Empty when
    /// Android did not say.
    pub certificates: Vec<String>,
}

/// Whether the package `inspected` may go over `own`, the one installed, as
/// the version of `offer`.
///
/// # Errors
///
/// The first check it did not pass.
pub fn admit(own: &Package, inspected: &Package, offer: &Offer) -> Result<(), Refusal> {
    if inspected.name != own.name {
        Err(Refusal::Package)
    } else if inspected.version_name != offer.version.to_string() {
        Err(Refusal::Version)
    } else if inspected.version_code <= own.version_code {
        Err(Refusal::Code)
    } else if inspected.certificates.is_empty() || own.certificates.is_empty() {
        Err(Refusal::Unsigned)
    } else if inspected.certificates != own.certificates {
        Err(Refusal::Certificate)
    } else {
        Ok(())
    }
}

/// What a page about updates sends back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub enum Message {
    /// Download the version offered and install it.
    #[serde(rename = "update_start")]
    Start,
    /// Not now.
    #[serde(rename = "update_later")]
    Later,
    /// Not this version, ever.
    #[serde(rename = "update_silence")]
    Silence,
    /// Stop the download.
    #[serde(rename = "update_cancel")]
    Cancel,
    /// Do again what failed.
    #[serde(rename = "update_retry")]
    Retry,
    /// Look for a newer version now.
    #[serde(rename = "update_look")]
    Look,
}

/// The message about updates a page sent, or `None` for anything else.
#[must_use]
pub fn read_message(text: &str) -> Option<Message> {
    serde_json::from_str(text).ok()
}

#[cfg(test)]
mod tests;
