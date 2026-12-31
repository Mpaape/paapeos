//! Files (ADR 36): each person's folders and the folders shared with them.
//!
//! A **source** is a service with the capability `files`: a folder of a
//! machine, a share of a storage box. It belongs to one person
//! ([`Holder::Person`]) or is shared with a list of people
//! ([`Holder::Shared`]), as the owner declares in its options; the use case
//! shows a source only to a caller who reads as one of them
//! ([`Asker::owner`](crate::people::Asker::owner) with
//! [`Own::Files`](crate::people::Own::Files)), whatever their role.
//!
//! The port, [`FileLibrary`], only reads: what an entry is, one page of a
//! folder, one piece of a file. What changes a source is another port,
//! [`FileEditor`], which a source has only when the operator said who may
//! write (ADR 93). Every path they receive is a [`RelPath`], checked when it
//! was made. Nothing here names a product, a protocol or
//! the path syntax of a system.

mod order;
mod path;
mod sniff;
mod write;

pub use order::{Only, SortBy, View};
pub use path::{check_name, PathError, RelPath, DEPTH_MAX, NAME_MAX, PATH_MAX};
pub use sniff::{
    content_disposition, display_name, sent_kind, sniff, Inline, MediaKind, Served, DOWNLOAD_TYPE,
    INLINE, SNIFF_LEN,
};
pub use write::{
    check_new_name, is_own, numbered, CopyProgress, FileEditor, FileRight, IfExists, Placed,
    Recent, RecentAct, Recents, Trash, Trashed, Upload, Uploads, WriteError, WriteResult, Writing,
    ACTION_PART_MAX, COPY_ENTRIES, NUMBERS_MAX, OWN_FOLDER, PART_MAX, PIECE_MAX, RECENT_DEFAULT,
    RECENT_MAX, TRASH_DAYS, UPLOADS_PER_PERSON, UPLOAD_DAYS, UPLOAD_MAX, WRITES_MAX,
    WRITES_PER_PERSON,
};

use crate::ports::ProviderResult;
use crate::Section;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The most entries of a folder one page shows.
pub const PAGE_MAX: usize = 200;
/// The entries of a page when the caller does not say.
pub const PAGE_DEFAULT: usize = 100;
/// The most entries an adapter reads of one folder; a longer folder is
/// listed up to here and says it was cut.
pub const LIST_MAX: usize = 10_000;
/// The largest piece of a file one read returns, in bytes.
pub const CHUNK_MAX: usize = 256 * 1024;
/// The most files a server reads at the same time, searches included.
pub const READS_MAX: usize = 8;
/// The most of those one person holds at a time.
pub const READS_PER_PERSON: usize = 3;
/// How long a read may go without a piece asked for before it gives its
/// place up, in seconds: a download nobody takes any more.
pub const READ_IDLE_SECONDS: u64 = 60;
/// How deep a search goes below a root.
pub const SEARCH_DEPTH: usize = 8;
/// The most entries a search looks at, over every root.
pub const SEARCH_VISIT: usize = 20_000;
/// The most results a search returns.
pub const SEARCH_MAX: usize = 100;
/// How long a search may walk, in seconds.
pub const SEARCH_SECONDS: u64 = 10;
/// The longest search text, in bytes.
pub const QUERY_MAX: usize = 200;
/// The most bytes of a text file MCP returns.
pub const MCP_TEXT_MAX: usize = 64 * 1024;
/// The most files one download archive may hold.
pub const ARCHIVE_FILES_MAX: usize = 10_000;
/// The most bytes of the files of one download archive (4 GiB).
pub const ARCHIVE_BYTES_MAX: u64 = 4 * 1024 * 1024 * 1024;

/// What an entry of a folder is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EntryKind {
    /// A folder.
    Folder,
    /// A file.
    File,
    /// A kind this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

/// One entry of a folder: a folder or a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Entry {
    /// Its name: the last component of `path`; empty for a root.
    pub name: String,
    /// Where it is, from its source's root.
    pub path: RelPath,
    /// Folder or file.
    pub kind: EntryKind,
    /// What it looks like it is, by its name: for an icon. How a file is
    /// served is read from its bytes when it is opened.
    pub media: MediaKind,
    /// A file's size, in bytes.
    pub size: Option<u64>,
    /// When it last changed (RFC 3339, UTC), when the source says.
    pub modified: Option<String>,
}

impl Entry {
    /// A folder at `path`.
    #[must_use]
    pub fn folder(path: RelPath, modified: Option<String>) -> Entry {
        Entry {
            name: path.name().unwrap_or_default().to_string(),
            path,
            kind: EntryKind::Folder,
            media: MediaKind::Folder,
            size: None,
            modified,
        }
    }

    /// A file at `path` of `size` bytes.
    #[must_use]
    pub fn file(path: RelPath, size: u64, modified: Option<String>) -> Entry {
        let name = path.name().unwrap_or_default().to_string();
        Entry {
            media: MediaKind::guess(&name),
            name,
            path,
            kind: EntryKind::File,
            size: Some(size),
            modified,
        }
    }

    /// Whether it is a folder.
    #[must_use]
    pub fn is_folder(&self) -> bool {
        self.kind == EntryKind::Folder
    }
}

/// One page of a folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Listing {
    /// The entries of the page: folders first, then in the order asked for.
    pub entries: Vec<Entry>,
    /// How many entries the folder holds, as far as it was read.
    pub total: usize,
    /// Whether the folder holds more than [`LIST_MAX`] entries and was read
    /// only that far.
    pub truncated: bool,
    /// How many entries are there and not shown: a name no path may hold, a
    /// link that leads out of the source.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub left_out: usize,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(number: &usize) -> bool {
    *number == 0
}

impl Listing {
    /// The page from `offset` of at most `limit` entries of `entries`,
    /// sorted folders first, then by name (see [`SortBy::Name`]), so
    /// that pages are stable whatever order a source lists in. The folder
    /// paapeOS keeps for itself ([`OWN_FOLDER`]) is never among them.
    ///
    /// ```
    /// use paapeos_core::files::{Entry, Listing, RelPath};
    ///
    /// let file = |n: &str| Entry::file(RelPath::parse(n).unwrap(), 1, None);
    /// let entries = vec![file("b"), Entry::folder(RelPath::parse("z").unwrap(), None), file("A")];
    /// let page = Listing::page(entries, 1, 1, false);
    /// assert_eq!(page.entries[0].name, "A");
    /// assert_eq!(page.total, 3);
    /// ```
    #[must_use]
    pub fn page(entries: Vec<Entry>, offset: usize, limit: usize, truncated: bool) -> Listing {
        Listing::view(entries, &View::page(offset, limit.min(PAGE_MAX)), truncated)
    }
}

/// One piece of a file, with the file as it is now.
#[derive(Clone, PartialEq, Eq)]
pub struct Chunk {
    /// The bytes read; fewer than asked at the end of the file, none past
    /// it.
    pub bytes: Vec<u8>,
    /// The file's size now, in bytes.
    pub size: u64,
    /// When it last changed, when the source says.
    pub modified: Option<String>,
}

impl std::fmt::Debug for Chunk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Chunk")
            .field("bytes", &self.bytes.len())
            .field("size", &self.size)
            .field("modified", &self.modified)
            .finish()
    }
}

/// A source of files, read only. Every path is relative to its root and
/// was checked when it was made; an adapter never leaves the root, by `..`
/// or by a link.
#[crate::async_trait]
pub trait FileLibrary: Send + Sync {
    /// What the entry at `path` is; the root is a folder.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotFound`](crate::ports::ProviderError::NotFound)
    /// when there is none (or it would lead out of the root), else a
    /// [`ProviderError`](crate::ports::ProviderError) that names the adapter
    /// and what went wrong, never a path or a credential.
    async fn item(&self, path: &RelPath) -> ProviderResult<Entry>;

    /// What `view` asks for of the folder `path` (see [`Listing::view`]). An
    /// entry whose name is not a valid component ([`check_name`]), or that
    /// leads out of the root, is left out.
    ///
    /// # Errors
    ///
    /// As [`FileLibrary::item`]; `NotFound` too when `path` is a file.
    async fn view(&self, path: &RelPath, view: &View) -> ProviderResult<Listing>;

    /// All the folder `path` holds, by name, in one reading.
    ///
    /// # Errors
    ///
    /// As [`FileLibrary::view`].
    async fn whole(&self, path: &RelPath) -> ProviderResult<Listing> {
        self.view(path, &View::whole()).await
    }

    /// The page of the folder `path` from `offset`, at most `limit` entries
    /// (never more than [`PAGE_MAX`]), by name.
    ///
    /// # Errors
    ///
    /// As [`FileLibrary::view`].
    async fn list(&self, path: &RelPath, offset: usize, limit: usize) -> ProviderResult<Listing> {
        self.view(path, &View::page(offset, limit.min(PAGE_MAX)))
            .await
    }

    /// At most `length` bytes (never more than [`CHUNK_MAX`]) of the file
    /// `path` from `offset`, resolving `path` again: a link swapped since
    /// the last piece is caught here.
    ///
    /// # Errors
    ///
    /// As [`FileLibrary::item`]; `NotFound` too when `path` is a folder.
    async fn read(&self, path: &RelPath, offset: u64, length: usize) -> ProviderResult<Chunk>;
}

/// Who reads a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holder {
    /// One person: their own folder (`options.person`).
    Person(String),
    /// Several people (`options.readers`): a shared folder.
    Shared(Vec<String>),
}

impl Holder {
    /// Whether `person` reads it.
    ///
    /// ```
    /// use paapeos_core::files::Holder;
    ///
    /// assert!(Holder::Person("ana".into()).admits("ana"));
    /// assert!(!Holder::Person("ana".into()).admits("bruno"));
    /// assert!(Holder::Shared(vec!["ana".into(), "bruno".into()]).admits("bruno"));
    /// ```
    #[must_use]
    pub fn admits(&self, person: &str) -> bool {
        !person.is_empty()
            && match self {
                Holder::Person(owner) => owner == person,
                Holder::Shared(readers) => readers.iter().any(|reader| reader == person),
            }
    }

    /// Whether it is shared.
    #[must_use]
    pub fn is_shared(&self) -> bool {
        matches!(self, Holder::Shared(_))
    }
}

/// A source and who reads it.
#[derive(Clone)]
pub struct FileSource {
    /// The service's id in `[[services]]`: it names the source in routes.
    pub service: String,
    /// The name people read.
    pub name: String,
    /// Who reads it.
    pub holder: Holder,
    /// The source.
    pub library: Arc<dyn FileLibrary>,
    /// What changes it and who may; `None` while it is read only.
    pub writing: Option<Writing>,
}

impl std::fmt::Debug for FileSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileSource")
            .field("service", &self.service)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// A search text, trimmed, or why it is refused: empty, longer than
/// [`QUERY_MAX`] bytes, or with control characters.
///
/// # Errors
///
/// A sentence that says what is wrong.
pub fn query(text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("the search is empty".into());
    }
    if text.len() > QUERY_MAX {
        return Err(format!("the search is longer than {QUERY_MAX} bytes"));
    }
    if text.chars().any(char::is_control) {
        return Err("the search has control characters".into());
    }
    Ok(text.to_string())
}

/// One root of the caller, in `GET /api/v1/files`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileRoot {
    /// The service's id: it names the source in routes.
    pub service: String,
    /// The name people read.
    pub name: String,
    /// Whether it is shared with others; the caller's own otherwise. Who
    /// else reads it is never said.
    pub shared: bool,
    /// What the caller may do here besides reading; nothing while the
    /// source is read only for them (ADR 93).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rights: Vec<FileRight>,
    /// The root as it answered now, or why it did not.
    pub top: Section<Entry>,
}

/// `GET /api/v1/files`: the caller's roots.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FilesView {
    /// Whether any source is configured on this server, someone's or the
    /// caller's. It says nothing of whose.
    pub configured: bool,
    /// The person the caller reads as; `None` for a caller who reads
    /// nobody's files.
    pub person: Option<String>,
    /// The caller's roots, theirs first, then the shared ones.
    pub roots: Vec<FileRoot>,
}

/// `GET /api/v1/files/{source}?path=`: one folder of one of the caller's
/// sources.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    /// The service's id.
    pub service: String,
    /// The source's name.
    pub name: String,
    /// The folder, from the source's root.
    pub path: RelPath,
    /// The first entry of the page, counted from 0.
    pub offset: usize,
    /// The page.
    pub listing: Listing,
}

impl Folder {
    /// The offset of the next page, when there is one.
    #[must_use]
    pub fn next(&self) -> Option<usize> {
        let end = self.offset + self.listing.entries.len();
        (end < self.listing.total).then_some(end)
    }
}

/// How an opened file is served, read from its first bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Content {
    /// The media type it is served as.
    pub content_type: String,
    /// What it is.
    pub kind: MediaKind,
    /// Whether a browser may show it; a download otherwise.
    pub inline: bool,
}

/// `GET /api/v1/files/{source}/item?path=`: one entry, and for a file how
/// it is served.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// The service's id.
    pub service: String,
    /// The source's name.
    pub source: String,
    /// The entry.
    pub entry: Entry,
    /// How a file is served; `None` for a folder.
    pub content: Option<Content>,
}

/// One result of a search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    /// The service's id of the source it is in.
    pub service: String,
    /// The entry.
    pub entry: Entry,
}

/// `GET /api/v1/files/search?q=`: what the caller's sources hold by that
/// name.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FileSearch {
    /// The text searched for.
    pub query: String,
    /// What matched, at most [`SEARCH_MAX`].
    pub found: Vec<Found>,
    /// Whether the search looked at everything it could; `false` when it
    /// stopped at a limit (depth, entries, results or time) or a source did
    /// not answer.
    pub complete: bool,
    /// The sources that did not answer, by service id.
    pub failed: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_sorted_and_cut() {
        let file = |n: &str| Entry::file(RelPath::parse(n).unwrap(), 1, None);
        let folder = |n: &str| Entry::folder(RelPath::parse(n).unwrap(), None);
        let all = vec![file("b"), folder("Z"), file("a"), folder("y"), file("B")];
        let page = Listing::page(all.clone(), 0, 10, false);
        let names: Vec<&str> = page.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["y", "Z", "a", "B", "b"]);
        let second = Listing::page(all, 2, 2, true);
        assert_eq!(second.entries.len(), 2);
        assert_eq!(second.total, 5);
        assert!(second.truncated);
        let big: Vec<Entry> = (0..300).map(|i| file(&format!("f{i}"))).collect();
        assert_eq!(Listing::page(big, 0, 1000, false).entries.len(), PAGE_MAX);
    }

    #[test]
    fn folders_say_where_the_next_page_starts() {
        let folder = Folder {
            service: "s".into(),
            name: "S".into(),
            path: RelPath::root(),
            offset: 0,
            listing: Listing {
                entries: vec![Entry::folder(RelPath::parse("a").unwrap(), None)],
                total: 2,
                truncated: false,
                left_out: 0,
            },
        };
        assert_eq!(folder.next(), Some(1));
        let last = Folder {
            offset: 1,
            ..folder
        };
        assert_eq!(last.next(), None);
    }

    #[test]
    fn a_chunk_prints_its_length_not_its_bytes() {
        let chunk = Chunk {
            bytes: vec![1, 2, 3],
            size: 3,
            modified: None,
        };
        assert!(format!("{chunk:?}").contains("bytes: 3"));
    }

    #[test]
    fn searches_are_checked_and_nobody_is_admitted() {
        assert_eq!(query("  report ").unwrap(), "report");
        assert!(query("").is_err());
        assert!(query("a\nb").is_err());
        assert!(!Holder::Shared(vec![]).admits("ana"));
        assert!(!Holder::Person(String::new()).admits(""));
    }
}

/// What kind of refusal a request for files met.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FilesRefusalKind {
    /// No such source, folder or file of the caller's. Someone else's reads
    /// the same as one that does not exist.
    NotFound,
    /// What was asked is not valid: a path, a search, a page.
    Invalid,
    /// Too many files are being read now.
    TooMany,
    /// The source did not answer, or failed.
    Failed,
    /// The source is read only for the caller, or that much is not theirs
    /// to do: the operator's configuration says who writes.
    ReadOnly,
    /// The storage itself refused to write: the account paapeOS uses there
    /// may only read.
    StorageReadOnly,
    /// Something is there already under that name.
    Exists,
    /// The part of an upload does not start where the last one ended, or
    /// another part is being written; the upload says where to go on.
    OutOfStep,
    /// The storage has no room left.
    Full,
    /// No small picture is made of such a file.
    NoPicture,
    /// A kind this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

/// Why a request for files was refused: `{"error": true, "kind", "message"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesRefusal {
    /// Always `true`, so a client tells a refusal from an answer.
    pub error: bool,
    /// What kind of refusal.
    pub kind: FilesRefusalKind,
    /// A sentence for people, which names no path of anyone else's.
    pub message: String,
}

impl FilesRefusal {
    /// A refusal of `kind`.
    #[must_use]
    pub fn new(kind: FilesRefusalKind, message: impl Into<String>) -> FilesRefusal {
        FilesRefusal {
            error: true,
            kind,
            message: message.into(),
        }
    }

    /// No such source, folder or file of the caller's.
    #[must_use]
    pub fn not_found() -> FilesRefusal {
        FilesRefusal::new(
            FilesRefusalKind::NotFound,
            "no such folder or file of yours",
        )
    }
}

impl std::fmt::Display for FilesRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for FilesRefusal {}
