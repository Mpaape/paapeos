//! A file the shell offers to download. The engines do not all save what a
//! program answers them, and what the proxy forwards is bounded, so a client
//! downloads the file itself, with its own credential, straight to the disk:
//! the desktop to the person's folder of downloads, the phone to a folder it
//! shares.
//!
//! The server names the file, so its name is cleaned before it becomes one.

use paapeos_client::{Client, ClientError, Url};
use paapeos_core::presentation::i18n::{I18n, Lang};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The longest name a file gets, in bytes: under every system's bound, with
/// room for a number.
const NAME_MAX: usize = 180;
/// The name of a file that has none.
const NAMELESS: &str = "paapeos-download";
/// What a download leaves free on the disk.
const SPARE: u64 = 64 * 1024 * 1024;
/// How often progress is told, and a cancelled download noticed.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// Whether `path`, a path and query of the server, is one of its downloads:
/// the content of a file asked with `download=1` (without it the same address
/// shows the file), a file a task left, a program kept for the house's
/// devices, the house's certificate, the drawing of its topology. No engine
/// says beforehand that an answer is an attachment, so they are named here.
///
/// # Examples
///
/// ```
/// use paapeos_desktop::download::is_download;
///
/// assert!(is_download("/api/v1/files/home/content?path=a.pdf&download=1"));
/// assert!(!is_download("/api/v1/files/home/content?path=a.pdf"));
/// ```
#[must_use]
pub fn is_download(path: &str) -> bool {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let asked = |name: &str| {
        query
            .split('&')
            .any(|pair| matches!(pair.split_once('='), Some((n, "1" | "true")) if n == name))
    };
    let Some(rest) = path.strip_prefix("/api/v1/") else {
        return match path {
            "/trust/house.crt" | "/trust/house.mobileconfig" => true,
            "/infra/topology" => asked("svg"),
            _ => false,
        };
    };
    let parts: Vec<&str> = rest.split('/').collect();
    if parts.iter().any(|part| part.is_empty()) {
        return false;
    }
    match parts[..] {
        ["files", _, "content"] => asked("download"),
        ["files", "archive"]
        | ["tasks", _, "artifacts", _, _, ..]
        | ["updates", "programs", _, "files", _] => true,
        _ => false,
    }
}

/// `text` without its percent-encoding.
fn decoded(text: &str) -> String {
    let query = text
        .replace('+', "%2B")
        .replace('&', "%26")
        .replace('#', "%23");
    Url::parse(&format!("http://localhost/?={query}"))
        .ok()
        .and_then(|url| Some(url.query_pairs().next()?.1.into_owned()))
        .unwrap_or_default()
}

/// The name of the file at `path`, a download of the server, as its address
/// tells it: what is shown until the server says more.
#[must_use]
pub fn name_in(path: &str) -> String {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let named = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("path="))
        .map(|value| decoded(&value.replace('+', " ")));
    clean_name(&named.unwrap_or_else(|| decoded(path.rsplit('/').next().unwrap_or_default())))
}

/// The name in a `Content-Disposition` (RFC 6266), as it was sent.
fn name_said(disposition: &str) -> Option<String> {
    // Only ASCII changes its case, so the places stay the same.
    let lowered = disposition.to_ascii_lowercase();
    if let Some(at) = lowered.find("filename*=utf-8''") {
        let value = &disposition[at + "filename*=utf-8''".len()..];
        return Some(decoded(value.split(';').next().unwrap_or_default().trim()));
    }
    let value = &disposition[lowered.find("filename=")? + "filename=".len()..];
    Some(match value.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next().unwrap_or_default().to_string(),
        None => value
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_string(),
    })
}

/// `name` as the plain name of a file on any system: the last part of a
/// path, without what a system refuses, hides or reads as something else,
/// and not too long. Never empty.
///
/// # Examples
///
/// ```
/// use paapeos_desktop::download::clean_name;
///
/// assert_eq!(clean_name("../../.ssh/config"), "config");
/// assert_eq!(clean_name("what?.txt"), "what_.txt");
/// ```
#[must_use]
pub fn clean_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let plain: String = last
        .chars()
        // Marks that turn the text around would show another extension.
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
        })
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c => c,
        })
        .collect();
    let plain = plain
        .trim()
        .trim_start_matches(['.', ' '])
        .trim_end_matches(['.', ' ']);
    if plain.is_empty() {
        return NAMELESS.to_string();
    }
    let (stem, extension) = split(plain);
    // Windows takes these for devices, whatever follows the first point.
    let device = stem.split('.').next().unwrap_or_default().trim_end();
    let device = device.to_ascii_uppercase();
    let reserved = matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (device.starts_with("COM") || device.starts_with("LPT"))
            && device.chars().count() == 4
            && !device.ends_with(|c: char| c.is_ascii_alphabetic());
    let mut stem = if reserved {
        format!("_{stem}")
    } else {
        stem.to_string()
    };
    while stem.len() + extension.len() > NAME_MAX {
        stem.pop();
    }
    format!("{stem}{extension}")
}

/// `name` in two: its extension, with its point, when it has a short one, and
/// what comes before.
fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 && name.len() - at <= 16 => name.split_at(at),
        _ => (name, ""),
    }
}

/// Why a download did not end with a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The server refused it, or it broke.
    Download(String),
    /// The person cancelled it.
    Cancelled,
    /// The file is longer than the server said.
    Size,
    /// There is no room for it.
    Space,
    /// The file could not be written.
    File(String),
}

impl Failure {
    /// What to tell a person, in `lang`.
    #[must_use]
    pub fn text(&self, i18n: &I18n, lang: Lang) -> String {
        let (key, reason) = match self {
            Failure::Download(reason) => ("android.update.why.download", reason.as_str()),
            Failure::Cancelled => ("android.update.why.cancelled", ""),
            Failure::Size => ("android.update.why.size", ""),
            Failure::Space => ("desktop.download.space", ""),
            Failure::File(reason) => ("android.update.why.file", reason.as_str()),
        };
        i18n.t(lang, key).replace("{reason}", reason)
    }
}

impl From<ClientError> for Failure {
    fn from(error: ClientError) -> Failure {
        Failure::Download(error.to_string())
    }
}

fn unwritten(error: &std::io::Error) -> Failure {
    match error.kind() {
        ErrorKind::StorageFull => Failure::Space,
        _ => Failure::File(error.to_string()),
    }
}

/// A person's way to stop a download, shared with whoever does it.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// Stops it.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether it was stopped.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// Returns once it is stopped, also while the server sends nothing.
    pub async fn wait(&self) {
        while !self.is_cancelled() {
            tokio::time::sleep(PROGRESS_EVERY).await;
        }
    }
}

/// A file that was downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// Where it is.
    pub path: PathBuf,
    /// Its name there.
    pub name: String,
}

/// A file being written under a name of its own, removed unless it is
/// finished.
struct Partial {
    file: File,
    path: PathBuf,
}

impl Partial {
    fn create(directory: &Path) -> std::io::Result<Partial> {
        // Two downloads at once, of this run or of another, never share one.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(directory)?;
        loop {
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = directory.join(format!("paapeos-{}-{number}.part", std::process::id()));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => return Ok(Partial { file, path }),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// Gives the file the name `name` in `directory`, or the first one with a
    /// number that nothing has.
    fn finish(self, directory: &Path, name: &str) -> std::io::Result<Saved> {
        self.file.sync_all()?;
        let (stem, extension) = split(name);
        for number in 0..10_000 {
            let name = match number {
                0 => name.to_string(),
                number => format!("{stem} ({number}){extension}"),
            };
            let path = directory.join(&name);
            // Taken first, so that nothing is ever written over.
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
            if let Err(error) = fs::rename(&self.path, &path) {
                let _ = fs::remove_file(&path);
                return Err(error);
            }
            return Ok(Saved { path, name });
        }
        Err(ErrorKind::AlreadyExists.into())
    }
}

impl Drop for Partial {
    /// Once it was renamed there is nothing to remove.
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Downloads `path`, one of the server's downloads ([`is_download`]), into
/// `directory`, telling `progress` how many bytes arrived, and of how many
/// when the server said, at most four times a second. `space` is what is free
/// on the disk, when the system tells. Nothing that is there is written over.
///
/// # Errors
///
/// Why there is no file. Nothing of the download is left behind.
pub async fn fetch(
    client: &Client,
    path: &str,
    directory: &Path,
    space: Option<u64>,
    cancel: &Cancel,
    mut progress: impl FnMut(u64, Option<u64>) + Send,
) -> Result<Saved, Failure> {
    let work = async {
        let mut download = client.start_download(path).await?;
        let name = download
            .header("content-disposition")
            .and_then(name_said)
            .map_or_else(|| name_in(path), |name| clean_name(&name));
        let size = download.size();
        let room = space.map(|space| space.saturating_sub(SPARE));
        if size.zip(room).is_some_and(|(size, room)| size > room) {
            return Err(Failure::Space);
        }
        let mut partial = Partial::create(directory).map_err(|error| unwritten(&error))?;
        let mut written = 0u64;
        let mut told: Option<Instant> = None;
        while let Some(piece) = download.piece().await? {
            written += piece.len() as u64;
            if size.is_some_and(|size| written > size) {
                return Err(Failure::Size);
            }
            if room.is_some_and(|room| written > room) {
                return Err(Failure::Space);
            }
            partial
                .file
                .write_all(&piece)
                .map_err(|error| unwritten(&error))?;
            if told.is_none_or(|told| told.elapsed() >= PROGRESS_EVERY) {
                told = Some(Instant::now());
                progress(written, size);
            }
        }
        if cancel.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        partial
            .finish(directory, &name)
            .map_err(|error| unwritten(&error))
    };
    tokio::select! {
        result = work => result,
        () = cancel.wait() => Err(Failure::Cancelled),
    }
}

#[cfg(test)]
mod tests;
