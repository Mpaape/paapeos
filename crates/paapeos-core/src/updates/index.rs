//! The index (ADR 59): one JSON file, on any static host, that says which
//! apps and programs exist, at which version and with which files.
//!
//! The format is described in `docs/reference/update-index.md`. Everything
//! here is pure: nothing reads a network or a file. [`Index::from_json`]
//! reads an index strictly (every list and text is bounded, and a refusal
//! is an [`IndexError`] that names the field and the rule); a key it does
//! not know is ignored, so an older reader keeps reading a newer index of
//! the same format. [`Index::successor`] says whether a newer read may
//! replace an older one.

use crate::apps::{is_web_url, Translations, Version};
use crate::sections::{check_text, is_slug, SectionRule};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt;
use std::net::IpAddr;

/// The index format this build reads.
pub const FORMAT: u32 = 1;
/// The id of the project's own index, which no other index may take.
pub const PROJECT: &str = "paapeos";
/// What stands for the index of an app a person installed by hand
/// (`app:apps/hand/<id>`), which no index may take for its id either.
pub const BY_HAND: &str = "hand";
/// The largest index read, in bytes.
pub const INDEX_MAX_BYTES: usize = 1024 * 1024;
/// Most entries in an index.
pub const ENTRIES_MAX: usize = 512;
/// Most files of an entry.
pub const FILES_MAX: usize = 32;
/// The platforms programs and apps are published for. A file of an app is
/// `any`. A name outside this list is read and never chosen, so that a
/// platform added later does not make an older reader refuse the index.
pub const PLATFORMS: [&str; 10] = [
    "any",
    "linux-x86_64",
    "linux-aarch64",
    "macos-x86_64",
    "macos-aarch64",
    "windows-x86_64",
    "android-arm64",
    "android-x86_64",
    // An application for Android TV, whatever the processor.
    "android-tv",
    // What a television's package is made from, on a computer.
    "television",
];

/// The longest name, in characters.
const NAME_MAX: usize = 120;
/// The longest description, in characters.
const DESCRIPTION_MAX: usize = 500;
/// The longest platform name, in bytes.
const PLATFORM_MAX: usize = 32;
/// The longest release tag, in characters.
const RELEASE_MAX: usize = 64;
/// The longest address, in bytes.
const ADDRESS_MAX: usize = 2048;

/// One index: who publishes it and what it lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Index {
    /// The format, [`FORMAT`].
    pub format: u32,
    /// The index's own id, a slug; [`PROJECT`] is the project's.
    pub id: String,
    /// Its name in English.
    pub name: String,
    /// Its name in other languages.
    #[serde(default, skip_serializing_if = "untranslated")]
    pub names: Translations,
    /// The release that published it (`v0.14.0`), when one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    /// What it lists, one entry per key.
    pub entries: Vec<Entry>,
}

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    /// A program a person installs on a device or a machine.
    Program,
    /// An app of the server: its file is its manifest.
    App,
    /// A kind this build does not know; [`Index::validate`] refuses it.
    #[serde(other)]
    Unknown,
}

/// One app or program of an index, at its newest version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Entry {
    /// Its key, a slug, unique in the index; an app's is its app id.
    pub key: String,
    /// What it is.
    pub kind: EntryKind,
    /// Its name in English.
    pub name: String,
    /// Its name in other languages.
    #[serde(default, skip_serializing_if = "untranslated")]
    pub names: Translations,
    /// What it is, in English.
    #[serde(default)]
    pub description: String,
    /// The description in other languages.
    #[serde(default, skip_serializing_if = "untranslated")]
    pub descriptions: Translations,
    /// Its own version, which is not the server's.
    pub version: Version,
    /// The server versions it works with.
    pub server: ServerRange,
    /// A page about this version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// Its files, one per platform.
    pub files: Vec<IndexFile>,
}

/// The server versions an entry works with: from `min` on, and, when
/// `before` is given, only below it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServerRange {
    /// The oldest version it works with.
    pub min: Version,
    /// The first version it no longer works with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Version>,
}

/// Whether a server is inside the range of an entry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// It works with this server.
    #[default]
    Fits,
    /// The server is older than the oldest it works with.
    ServerTooOld,
    /// The server is at or past the first it no longer works with.
    ServerTooNew,
}

/// One file of an entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IndexFile {
    /// What it runs on, one of [`PLATFORMS`].
    pub platform: String,
    /// Where it is: an `https` address, or a path relative to the index.
    pub url: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its SHA-256, 64 lower-case hexadecimal digits.
    pub sha256: String,
}

/// What a server offers its devices for one program it keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Offer {
    /// The program's key.
    pub key: String,
    /// Its name in English.
    pub name: String,
    /// The id of the index it came from.
    pub index: String,
    /// The version kept.
    pub version: Version,
    /// A page about this version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// The files the server has.
    pub files: Vec<OfferFile>,
}

/// One file a server has for its devices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OfferFile {
    /// What it runs on.
    pub platform: String,
    /// The file's name.
    pub name: String,
    /// Its path on the server, from `/`.
    pub url: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its SHA-256, 64 lower-case hexadecimal digits.
    pub sha256: String,
}

/// The programs a server offers its devices.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Offers {
    /// One offer per program kept.
    pub programs: Vec<Offer>,
}

/// Why an index was refused: the field (`entries[3].files[0].sha256`) and
/// the rule it broke.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("index field {field} {rule}")]
pub struct IndexError {
    /// The field, as a path into the index; `index` for the whole.
    pub field: String,
    /// The rule it broke.
    pub rule: IndexRule,
}

impl IndexError {
    /// An error about `field`.
    #[must_use]
    pub fn new(field: impl Into<String>, rule: IndexRule) -> IndexError {
        IndexError {
            field: field.into(),
            rule,
        }
    }
}

/// The rule of an index that was broken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexRule {
    /// More than [`INDEX_MAX_BYTES`].
    TooLarge,
    /// Not JSON of the shape of an index; the parser's message.
    Syntax(String),
    /// A format this build does not read.
    Format(u32),
    /// Not from `min` to `max` characters.
    Length {
        /// At least.
        min: usize,
        /// At most.
        max: usize,
    },
    /// A control or hidden character.
    Control,
    /// Not a slug.
    Slug,
    /// Neither a program nor an app.
    Kind,
    /// Not a platform name.
    Platform,
    /// Not 64 lower-case hexadecimal digits.
    Sum,
    /// Zero.
    Zero,
    /// Not an `https` address without credentials.
    Address,
    /// Neither such an address nor a plain relative path.
    FileAddress,
    /// The same as an earlier one.
    Duplicate,
    /// An empty list where one item is needed.
    Empty,
    /// More than `max` items.
    TooMany {
        /// At most.
        max: usize,
    },
    /// An end that is not above the start.
    Range,
    /// A version below the one already published.
    Lowered {
        /// The entry's key.
        key: String,
        /// The version published before.
        was: String,
    },
    /// Other files under a version already published.
    Changed {
        /// The entry's key.
        key: String,
        /// The version.
        version: String,
    },
}

impl fmt::Display for IndexRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IndexRule::TooLarge => f.write_str("is larger than 1 MiB"),
            IndexRule::Syntax(message) => write!(f, "cannot be read: {message}"),
            IndexRule::Format(found) => {
                write!(f, "is {found}, and this build reads format {FORMAT}")
            }
            IndexRule::Length { min, max } => {
                write!(f, "must have from {min} to {max} characters")
            }
            IndexRule::Control => f.write_str("has a control or hidden character"),
            IndexRule::Slug => f.write_str(
                "must be a lowercase letter, then lowercase letters, digits and '-', 2 to 32 characters",
            ),
            IndexRule::Kind => f.write_str("must be program or app"),
            IndexRule::Platform => {
                f.write_str("must be a platform name such as linux-x86_64 or any")
            }
            IndexRule::Sum => f.write_str("must be 64 lower-case hexadecimal digits"),
            IndexRule::Zero => f.write_str("must be above zero"),
            IndexRule::Address => f.write_str(
                "must be an https address (http only to this computer) without credentials",
            ),
            IndexRule::FileAddress => f.write_str(
                "must be an https address (http only to this computer) without credentials, or a path of plain names relative to the index",
            ),
            IndexRule::Duplicate => f.write_str("repeats an earlier one"),
            IndexRule::Empty => f.write_str("needs at least one item"),
            IndexRule::TooMany { max } => write!(f, "has more than {max} items"),
            IndexRule::Range => f.write_str("must be above server.min"),
            IndexRule::Lowered { key, was } => {
                write!(f, "of {key} is lower than {was}, which was already published")
            }
            IndexRule::Changed { key, version } => write!(
                f,
                "of {key} are not the ones published as {version}: other files need a higher version"
            ),
        }
    }
}

/// Whether `address` is an `https` address, or an `http` one to a loopback
/// host, without credentials: what an index, a page or a file may be read
/// from.
///
/// # Examples
///
/// ```
/// use paapeos_core::updates::index::is_index_address;
///
/// assert!(is_index_address("https://example.org/index.json"));
/// assert!(is_index_address("http://127.0.0.1:8080/index.json"));
/// assert!(!is_index_address("http://192.0.2.10/index.json"));
/// assert!(!is_index_address("https://user:secret@example.org/index.json"));
/// assert!(!is_index_address("file:///etc/passwd"));
/// ```
#[must_use]
pub fn is_index_address(address: &str) -> bool {
    if !is_web_url(address) {
        return false;
    }
    let Some(rest) = address.strip_prefix("http://") else {
        return true;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let (host, port) = match authority.strip_prefix('[') {
        Some(bracketed) => match bracketed.split_once(']') {
            Some(parts) => parts,
            None => return false,
        },
        None => authority.split_at(authority.find(':').unwrap_or(authority.len())),
    };
    let port = port.is_empty()
        || port
            .strip_prefix(':')
            .is_some_and(|digits| digits.bytes().all(|b| b.is_ascii_digit()));
    port && (host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()))
}

/// Whether `path` is plain names joined by `/`: nothing that could leave the
/// directory of the index, or be read as a scheme, a query or an escape.
fn is_relative(path: &str) -> bool {
    path.len() <= ADDRESS_MAX
        && !path.contains("..")
        && path.split('/').all(|name| {
            !name.is_empty()
                && name != "."
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
        })
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn untranslated(translations: &Translations) -> bool {
    translations.es.is_none() && translations.pt.is_none()
}

fn refuse(holds: bool, field: impl FnOnce() -> String, rule: IndexRule) -> Result<(), IndexError> {
    if holds {
        Ok(())
    } else {
        Err(IndexError::new(field(), rule))
    }
}

fn text(field: &str, value: &str, min: usize, max: usize) -> Result<(), IndexError> {
    check_text(value, min, max).map_err(|rule| {
        IndexError::new(
            field,
            match rule {
                SectionRule::Control => IndexRule::Control,
                _ => IndexRule::Length { min, max },
            },
        )
    })
}

fn translations(
    field: &str,
    values: &Translations,
    min: usize,
    max: usize,
) -> Result<(), IndexError> {
    for (code, value) in [("es", &values.es), ("pt", &values.pt)] {
        if let Some(value) = value {
            text(&format!("{field}.{code}"), value, min, max)?;
        }
    }
    Ok(())
}

fn syntax(error: &serde_json::Error) -> IndexError {
    // The parser quotes what it read: outside text, so only its start.
    let message = error.to_string().chars().take(200).collect();
    IndexError::new("index", IndexRule::Syntax(message))
}

impl Index {
    /// Parses and validates an index.
    ///
    /// # Errors
    ///
    /// [`IndexError`] naming the first field that breaks a rule. A format
    /// this build does not read is refused before anything else is looked
    /// at.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::updates::index::Index;
    ///
    /// let index = Index::from_json(
    ///     br#"{"format":1,"id":"example","name":"Example","entries":[{
    ///         "key":"notes","kind":"program","name":"Notes","version":"1.2.0",
    ///         "server":{"min":"0.14.0"},"files":[{"platform":"any","url":"notes.zip",
    ///         "size":10,"sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"}]}]}"#,
    /// )?;
    /// assert_eq!(index.entry("notes").unwrap().version.to_string(), "1.2.0");
    ///
    /// let refused = Index::from_json(br#"{"format":2}"#).unwrap_err();
    /// assert_eq!(refused.field, "format");
    /// # Ok::<(), paapeos_core::updates::index::IndexError>(())
    /// ```
    pub fn from_json(bytes: &[u8]) -> Result<Index, IndexError> {
        #[derive(Deserialize)]
        struct Head {
            format: u32,
        }
        refuse(
            bytes.len() <= INDEX_MAX_BYTES,
            || "index".to_string(),
            IndexRule::TooLarge,
        )?;
        let head: Head = serde_json::from_slice(bytes).map_err(|e| syntax(&e))?;
        refuse(
            head.format == FORMAT,
            || "format".to_string(),
            IndexRule::Format(head.format),
        )?;
        let index: Index = serde_json::from_slice(bytes).map_err(|e| syntax(&e))?;
        index.validate()?;
        Ok(index)
    }

    /// Checks what serde cannot: the format, the limits, the texts, the
    /// sums, the addresses and that nothing repeats.
    ///
    /// # Errors
    ///
    /// The first rule broken.
    pub fn validate(&self) -> Result<(), IndexError> {
        refuse(
            self.format == FORMAT,
            || "format".to_string(),
            IndexRule::Format(self.format),
        )?;
        refuse(is_slug(&self.id), || "id".to_string(), IndexRule::Slug)?;
        text("name", &self.name, 1, NAME_MAX)?;
        translations("names", &self.names, 1, NAME_MAX)?;
        if let Some(release) = &self.release {
            text("release", release, 1, RELEASE_MAX)?;
        }
        refuse(
            self.entries.len() <= ENTRIES_MAX,
            || "entries".to_string(),
            IndexRule::TooMany { max: ENTRIES_MAX },
        )?;
        let mut keys = HashSet::new();
        for (position, entry) in self.entries.iter().enumerate() {
            let at = format!("entries[{position}]");
            entry.validate(&at)?;
            refuse(
                keys.insert(entry.key.as_str()),
                || format!("{at}.key"),
                IndexRule::Duplicate,
            )?;
        }
        Ok(())
    }

    /// The entry with this key.
    #[must_use]
    pub fn entry(&self, key: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.key == key)
    }

    /// Whether `next` may replace this index: no key goes to a lower
    /// version, and the same version keeps the same [files](Entry::digest).
    /// An entry may disappear, and a new one may appear.
    ///
    /// The publisher applies it to the index published before, and the
    /// server to the last one it accepted.
    ///
    /// # Errors
    ///
    /// The first entry of `next` that breaks a rule, with its key in the
    /// rule.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::updates::index::Index;
    ///
    /// let old = Index::from_json(
    ///     br#"{"format":1,"id":"example","name":"Example","entries":[{
    ///         "key":"notes","kind":"program","name":"Notes","version":"1.2.0",
    ///         "server":{"min":"0.14.0"},"files":[{"platform":"any","url":"notes.zip",
    ///         "size":10,"sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"}]}]}"#,
    /// )?;
    /// let mut next = old.clone();
    /// next.entries[0].files[0].size = 11;
    /// assert!(old.successor(&next).is_err(), "other files, the same version");
    /// next.entries[0].version = "1.2.1".parse().unwrap();
    /// assert!(old.successor(&next).is_ok());
    /// next.entries.clear();
    /// assert!(old.successor(&next).is_ok());
    /// # Ok::<(), paapeos_core::updates::index::IndexError>(())
    /// ```
    pub fn successor(&self, next: &Index) -> Result<(), IndexError> {
        for (position, entry) in next.entries.iter().enumerate() {
            let Some(old) = self.entry(&entry.key) else {
                continue;
            };
            refuse(
                entry.version >= old.version,
                || format!("entries[{position}].version"),
                IndexRule::Lowered {
                    key: entry.key.clone(),
                    was: old.version.to_string(),
                },
            )?;
            refuse(
                entry.version > old.version || entry.digest() == old.digest(),
                || format!("entries[{position}].files"),
                IndexRule::Changed {
                    key: entry.key.clone(),
                    version: entry.version.to_string(),
                },
            )?;
        }
        Ok(())
    }
}

impl Entry {
    fn validate(&self, at: &str) -> Result<(), IndexError> {
        refuse(is_slug(&self.key), || format!("{at}.key"), IndexRule::Slug)?;
        refuse(
            self.kind != EntryKind::Unknown,
            || format!("{at}.kind"),
            IndexRule::Kind,
        )?;
        text(&format!("{at}.name"), &self.name, 1, NAME_MAX)?;
        translations(&format!("{at}.names"), &self.names, 1, NAME_MAX)?;
        text(
            &format!("{at}.description"),
            &self.description,
            0,
            DESCRIPTION_MAX,
        )?;
        translations(
            &format!("{at}.descriptions"),
            &self.descriptions,
            0,
            DESCRIPTION_MAX,
        )?;
        refuse(
            self.server
                .before
                .as_ref()
                .is_none_or(|before| *before > self.server.min),
            || format!("{at}.server.before"),
            IndexRule::Range,
        )?;
        refuse(
            self.page.as_deref().is_none_or(is_index_address),
            || format!("{at}.page"),
            IndexRule::Address,
        )?;
        refuse(
            !self.files.is_empty(),
            || format!("{at}.files"),
            IndexRule::Empty,
        )?;
        refuse(
            self.files.len() <= FILES_MAX,
            || format!("{at}.files"),
            IndexRule::TooMany { max: FILES_MAX },
        )?;
        let mut platforms = HashSet::new();
        for (position, file) in self.files.iter().enumerate() {
            let at = format!("{at}.files[{position}]");
            let named = !file.platform.is_empty()
                && file.platform.len() <= PLATFORM_MAX
                && file.platform.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_')
                });
            refuse(named, || format!("{at}.platform"), IndexRule::Platform)?;
            refuse(
                platforms.insert(file.platform.as_str()),
                || format!("{at}.platform"),
                IndexRule::Duplicate,
            )?;
            // A scheme makes it an address; anything else is a path.
            let url = if file.url.contains("://") {
                is_index_address(&file.url)
            } else {
                is_relative(&file.url)
            };
            refuse(url, || format!("{at}.url"), IndexRule::FileAddress)?;
            refuse(file.size > 0, || format!("{at}.size"), IndexRule::Zero)?;
            refuse(
                is_sha256(&file.sha256),
                || format!("{at}.sha256"),
                IndexRule::Sum,
            )?;
        }
        Ok(())
    }

    /// Whether it works with a server of version `server`.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::updates::index::{Entry, Fit};
    ///
    /// let entry: Entry = serde_json::from_str(
    ///     r#"{"key":"notes","kind":"program","name":"Notes","version":"1.0.0",
    ///         "server":{"min":"0.14.0","before":"1.0.0"},"files":[]}"#,
    /// )?;
    /// assert_eq!(entry.fit(&"0.13.9".parse()?), Fit::ServerTooOld);
    /// assert_eq!(entry.fit(&"0.14.0".parse()?), Fit::Fits);
    /// assert_eq!(entry.fit(&"1.0.0".parse()?), Fit::ServerTooNew);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn fit(&self, server: &Version) -> Fit {
        self.server.fit(server)
    }

    /// Its file for `platform`: the one of exactly that platform, else the
    /// one of `any`.
    #[must_use]
    pub fn file(&self, platform: &str) -> Option<&IndexFile> {
        let of = |wanted: &str| self.files.iter().find(|file| file.platform == wanted);
        of(platform).or_else(|| of("any"))
    }

    /// The SHA-256 of what its files are: the sorted lines
    /// `platform size sha256`, each ended by a newline. Addresses are left
    /// out, so a file that moves stays the same file.
    #[must_use]
    pub fn digest(&self) -> String {
        let mut lines: Vec<String> = self
            .files
            .iter()
            .map(|file| format!("{} {} {}\n", file.platform, file.size, file.sha256))
            .collect();
        lines.sort();
        Sha256::digest(lines.concat().as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// This entry exactly, `<key>:<version>@sha256:<digest>`: what a run
    /// applies and what an installed item says it is. [`read_exact`] reads
    /// it back.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::updates::index::{read_exact, Entry};
    ///
    /// let entry: Entry = serde_json::from_str(
    ///     r#"{"key":"notes","kind":"app","name":"Notes","version":"1.0.0",
    ///         "server":{"min":"0.14.0"},"files":[]}"#,
    /// )?;
    /// let exact = entry.exact();
    /// assert!(exact.starts_with("notes:1.0.0@sha256:"));
    /// let (key, version, digest) = read_exact(&exact).unwrap();
    /// assert_eq!((key, version, digest), (entry.key.clone(), entry.version.clone(), entry.digest()));
    /// assert_eq!(read_exact("notes:1.0.0"), None);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    #[must_use]
    pub fn exact(&self) -> String {
        format!("{}:{}@sha256:{}", self.key, self.version, self.digest())
    }
}

/// The key, version and digest of an [`Entry::exact`] text; `None` for
/// anything else.
#[must_use]
pub fn read_exact(text: &str) -> Option<(String, Version, String)> {
    let (named, digest) = text.split_once("@sha256:")?;
    let (key, version) = named.split_once(':')?;
    if !is_slug(key) || !is_sha256(digest) {
        return None;
    }
    Some((key.to_string(), version.parse().ok()?, digest.to_string()))
}

impl ServerRange {
    /// Whether `server` is inside it.
    #[must_use]
    pub fn fit(&self, server: &Version) -> Fit {
        if *server < self.min {
            Fit::ServerTooOld
        } else if self.before.as_ref().is_some_and(|before| server >= before) {
            Fit::ServerTooNew
        } else {
            Fit::Fits
        }
    }
}

#[cfg(test)]
mod tests;
