//! Writing files (ADR 93): the second port of a source, [`FileEditor`], who
//! may use it ([`Writing`]) and the rules every write keeps.
//!
//! A source is read only until the operator writes who may change it
//! (`options.writers`), one [`FileRight`] at a time; a program needs it said
//! for it as well (`options.agents`). No method of the port replaces a file
//! that is there: a taken name is [`WriteError::Exists`], and only
//! [`FileEditor::erase`] removes anything, which the use case calls on what
//! it put aside itself ([`OWN_FOLDER`]), never on what a person points at.

use super::{Entry, PathError, RelPath, NAME_MAX};
use crate::ports::ProviderError;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The folder at a source's root where paapeOS keeps what is on its way in
/// and what was thrown away. No listing shows it and no path reaches it.
pub const OWN_FOLDER: &str = ".paapeos";
/// How long the trash keeps what was thrown away, in days.
pub const TRASH_DAYS: u64 = 30;
/// How long an upload nobody goes on with is kept, in days.
pub const UPLOAD_DAYS: u64 = 7;
/// The most bytes one call of the port writes or copies.
pub const PIECE_MAX: usize = 4 * 1024 * 1024;
/// The most bytes of an upload one request sends.
pub const PART_MAX: usize = 32 * 1024 * 1024;
/// The most bytes of an upload one action sends, as base64.
pub const ACTION_PART_MAX: usize = 512 * 1024;
/// The largest file an upload may announce, in bytes (1 TiB).
pub const UPLOAD_MAX: u64 = 1 << 40;
/// The most uploads one person has open at a time.
pub const UPLOADS_PER_PERSON: usize = 200;
/// The most files a server writes at the same time, copies included.
pub const WRITES_MAX: usize = 4;
/// The most of those one person holds at a time.
pub const WRITES_PER_PERSON: usize = 2;
/// The most entries one copy takes.
pub const COPY_ENTRIES: usize = 50_000;
/// The most numbers tried for a free name (`photo (2).jpg`).
pub const NUMBERS_MAX: u32 = 999;
/// The most entries of a person's recent files.
pub const RECENT_MAX: usize = 200;
/// The recent files shown when the caller does not say how many.
pub const RECENT_DEFAULT: usize = 50;

/// One thing a person may do to a source. Reading needs none: whoever a
/// source belongs to or is shared with reads it, its small pictures and its
/// trash.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FileRight {
    /// Making a folder.
    NewFolder,
    /// Another name in the same folder.
    Rename,
    /// To another folder, or out to another source.
    Move,
    /// A copy put in this source.
    Copy,
    /// A file sent to this source.
    Upload,
    /// To the trash.
    Trash,
    /// Back from the trash.
    Restore,
    /// Out of the trash for good.
    Erase,
    /// A right this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl FileRight {
    /// Every right the configuration may give.
    pub const ALL: [FileRight; 8] = [
        FileRight::NewFolder,
        FileRight::Rename,
        FileRight::Move,
        FileRight::Copy,
        FileRight::Upload,
        FileRight::Trash,
        FileRight::Restore,
        FileRight::Erase,
    ];

    /// The right as one word.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            FileRight::NewFolder => "new_folder",
            FileRight::Rename => "rename",
            FileRight::Move => "move",
            FileRight::Copy => "copy",
            FileRight::Upload => "upload",
            FileRight::Trash => "trash",
            FileRight::Restore => "restore",
            FileRight::Erase => "erase",
            FileRight::Unknown => "unknown",
        }
    }

    /// The rights a list of the configuration names; `all` is every one.
    ///
    /// ```
    /// use paapeos_core::files::FileRight;
    ///
    /// let few = FileRight::parse_all(&["upload".into(), "trash".into()]).unwrap();
    /// assert!(few.contains(&FileRight::Upload) && !few.contains(&FileRight::Erase));
    /// assert_eq!(FileRight::parse_all(&["all".into()]).unwrap().len(), 8);
    /// assert!(FileRight::parse_all(&["write".into()]).is_err());
    /// ```
    ///
    /// # Errors
    ///
    /// The word that is no right.
    pub fn parse_all(words: &[String]) -> Result<BTreeSet<FileRight>, String> {
        let mut rights = BTreeSet::new();
        for word in words {
            if word == "all" {
                rights.extend(FileRight::ALL);
                continue;
            }
            let right = FileRight::ALL
                .into_iter()
                .find(|right| right.slug() == word)
                .ok_or_else(|| word.clone())?;
            rights.insert(right);
        }
        Ok(rights)
    }
}

/// Why a write did not happen. None of them left a part of it under the name
/// it was for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    /// Something is there already under that name.
    Exists,
    /// The storage refused: the account or the system paapeOS uses there may
    /// not write.
    Denied,
    /// The storage has no room left.
    Full,
    /// The storage refuses the name.
    Name,
    /// The file is open somewhere else.
    Busy,
    /// A link stands in the way: what it leads to is not touched through it.
    Link,
    /// The two places are on different disks of the storage.
    OtherDisk,
    /// Any other failure, [`ProviderError::NotFound`] included.
    Source(ProviderError),
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            WriteError::Exists => "there is something with that name already",
            WriteError::Denied => {
                "the storage refused to write: the account paapeOS uses there may only read"
            }
            WriteError::Full => "the storage is full",
            WriteError::Name => "the storage refuses that name",
            WriteError::Busy => "the file is open in another program; try again when it is closed",
            WriteError::Link => {
                "a link is in the way, and nothing is changed through one: change it on the storage itself"
            }
            WriteError::OtherDisk => {
                "the two folders are on different disks of the storage: copy it instead"
            }
            WriteError::Source(error) => return write!(f, "{error}"),
        })
    }
}

impl std::error::Error for WriteError {}

impl From<ProviderError> for WriteError {
    fn from(error: ProviderError) -> WriteError {
        WriteError::Source(error)
    }
}

/// What every write answers.
pub type WriteResult<T> = Result<T, WriteError>;

/// What changes a source. Every path is relative to the root of the source
/// its [`FileLibrary`](super::FileLibrary) reads, and an adapter never
/// leaves the root nor writes through a link that would. Nothing here
/// replaces anything: a name that is taken is [`WriteError::Exists`],
/// decided by the storage in one step with the write.
#[crate::async_trait]
pub trait FileEditor: Send + Sync {
    /// Makes the folder `path`, whose parent exists.
    ///
    /// # Errors
    ///
    /// [`WriteError::Exists`] when anything has that name.
    async fn make_folder(&self, path: &RelPath) -> WriteResult<()>;

    /// Makes the empty file `path`, whose parent exists.
    ///
    /// # Errors
    ///
    /// As [`FileEditor::make_folder`].
    async fn make_file(&self, path: &RelPath) -> WriteResult<()>;

    /// Writes `bytes` (at most [`PIECE_MAX`]) at `offset` of the file `path`,
    /// which [`FileEditor::make_file`] made. When it returns, the storage has
    /// them all; writing the same piece again changes nothing.
    ///
    /// # Errors
    ///
    /// Any [`WriteError`]; part of the piece may have been written.
    async fn write(&self, path: &RelPath, offset: u64, bytes: Vec<u8>) -> WriteResult<()>;

    /// Copies `length` bytes (at most [`PIECE_MAX`]) from `offset` of the
    /// file `from` to the same place of the file `to`, which
    /// [`FileEditor::make_file`] made. The storage copies them itself when it
    /// can.
    ///
    /// # Errors
    ///
    /// As [`FileEditor::write`]; also when `from` ends before.
    async fn copy(&self, from: &RelPath, to: &RelPath, offset: u64, length: u64)
        -> WriteResult<()>;

    /// Ends the writing of the file `path`: what was written is on the disk,
    /// and it last changed at `modified` (seconds since 1970) when given.
    ///
    /// # Errors
    ///
    /// Any [`WriteError`].
    async fn seal(&self, path: &RelPath, modified: Option<u64>) -> WriteResult<()>;

    /// Gives what is at `from` the name `to`, in one step, a folder with all
    /// it holds. A link is moved itself, not what it leads to.
    ///
    /// # Errors
    ///
    /// [`WriteError::Exists`] when anything has the name `to`.
    async fn rename(&self, from: &RelPath, to: &RelPath) -> WriteResult<()>;

    /// Removes what is at `path` for good, a folder with all it holds, and
    /// never what a link in it leads to. It takes as long as the folder is
    /// large: the caller sets no time limit.
    ///
    /// # Errors
    ///
    /// Any [`WriteError`]; part of the folder may be gone.
    async fn erase(&self, path: &RelPath) -> WriteResult<()>;
}

/// The writing of a source: what does it, and who may.
#[derive(Clone)]
pub struct Writing {
    /// What changes the source.
    pub editor: Arc<dyn FileEditor>,
    /// What each person may do (`options.writers`).
    pub people: BTreeMap<String, BTreeSet<FileRight>>,
    /// What the programs of each person may do (`options.agents`), never
    /// more than the person.
    pub programs: BTreeMap<String, BTreeSet<FileRight>>,
}

impl std::fmt::Debug for Writing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Writing")
            .field("people", &self.people)
            .field("programs", &self.programs)
            .finish_non_exhaustive()
    }
}

impl Writing {
    /// What `person` may do here, or a program of theirs.
    #[must_use]
    pub fn rights(&self, person: &str, program: bool) -> BTreeSet<FileRight> {
        let own = self.people.get(person).cloned().unwrap_or_default();
        if !program {
            return own;
        }
        let said = self.programs.get(person).cloned().unwrap_or_default();
        own.intersection(&said).copied().collect()
    }
}

/// What to do when the name is taken.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IfExists {
    /// Nothing is done, and the answer says so.
    #[default]
    Refuse,
    /// The new one takes the next free name: `photo (2).jpg`.
    KeepBoth,
    /// What was there goes to the trash first.
    Replace,
}

impl IfExists {
    /// Its words, in the order an action lists them.
    pub const WORDS: [&'static str; 3] = ["refuse", "keep_both", "replace"];
}

/// Whether `name` is the folder paapeOS keeps for itself, however it is
/// written: a storage may ignore case, and Windows the dots and spaces at
/// the end.
#[must_use]
pub fn is_own(name: &str) -> bool {
    name.trim_end_matches(['.', ' '])
        .eq_ignore_ascii_case(OWN_FOLDER)
}

/// Checks the name a person gives something new. Stricter than
/// [`check_name`](super::check_name), which says what may be read: a name
/// that some system of the network could not open is not made.
///
/// ```
/// use paapeos_core::files::check_new_name;
///
/// assert!(check_new_name("Notes 2026.txt").is_ok());
/// for bad in ["a:b", "what?", "line\nbreak", "ends ", "ends.", ".paapeos", "CON", ""] {
///     assert!(check_new_name(bad).is_err(), "{bad:?}");
/// }
/// ```
///
/// # Errors
///
/// A sentence that says what is wrong.
pub fn check_new_name(name: &str) -> Result<(), String> {
    super::check_name(name).map_err(|why| match why {
        PathError::Empty | PathError::Parent => "a name is needed".to_string(),
        other => other.to_string(),
    })?;
    if is_own(name) {
        return Err(format!("{OWN_FOLDER} is a name paapeOS keeps for itself"));
    }
    if name.chars().any(char::is_control) || name.contains(['<', '>', ':', '"', '|', '?', '*']) {
        return Err(
            "a name cannot hold < > : \" | ? * nor a line break: some systems could not open it"
                .into(),
        );
    }
    if name.ends_with(['.', ' ']) || name.starts_with(' ') {
        return Err("a name cannot start with a space, nor end with a space or a dot".into());
    }
    Ok(())
}

/// `name` with a number before its extension, as the second of a name:
/// `photo.jpg` and 2 give `photo (2).jpg`. A name that would be longer than
/// one may be ([`NAME_MAX`]) loses the end of what comes before the number.
///
/// ```
/// use paapeos_core::files::numbered;
///
/// assert_eq!(numbered("photo.jpg", 2), "photo (2).jpg");
/// assert_eq!(numbered(".profile", 3), ".profile (3)");
/// assert_eq!(numbered("Trip", 2), "Trip (2)");
/// let long = numbered(&format!("{}.txt", "\u{e1}".repeat(125)), 2);
/// assert!(long.len() <= 255 && long.ends_with("\u{e1} (2).txt"));
/// ```
#[must_use]
pub fn numbered(name: &str, number: u32) -> String {
    let path = std::path::Path::new(name);
    let (mut stem, end) = match (
        path.file_stem().and_then(|stem| stem.to_str()),
        path.extension().and_then(|extension| extension.to_str()),
    ) {
        (Some(stem), Some(extension)) => (stem, format!(" ({number}).{extension}")),
        _ => (name, format!(" ({number})")),
    };
    while stem.len() + end.len() > NAME_MAX {
        let Some((last, _)) = stem.char_indices().next_back() else {
            break;
        };
        stem = stem[..last].trim_end();
    }
    format!("{stem}{end}")
}

/// What a write did: where the thing is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placed {
    /// The service's id.
    pub service: String,
    /// The entry, under the name it has now.
    pub entry: Entry,
    /// What was there before, when it was sent to the trash to make room:
    /// its id there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced: Option<String>,
    /// How many entries of a folder that was copied are not in the copy: a
    /// name no path may hold, a link that leads out of the source.
    #[serde(default, skip_serializing_if = "super::is_zero")]
    pub left_out: usize,
}

/// One thing in the trash of a source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trashed {
    /// What names it here.
    pub id: String,
    /// The service's id of its source.
    pub service: String,
    /// What it is and where it was, before.
    pub entry: Entry,
    /// Who threw it away.
    pub by: String,
    /// The program that did it for them, when one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// When (RFC 3339, UTC).
    pub at: String,
    /// When it is erased for good (RFC 3339, UTC).
    pub until: String,
}

/// `GET /api/v1/files/{source}/trash`: one page of what a source's trash
/// holds, the newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trash {
    /// The page.
    pub trashed: Vec<Trashed>,
    /// How many things the trash holds.
    pub total: usize,
    /// The first of the page, counted from 0.
    pub offset: usize,
    /// How many of the page cannot be told what they were, their note being
    /// gone or changed. They are erased with the rest when their days end.
    #[serde(default)]
    pub unreadable: usize,
}

/// An upload on its way: `GET /api/v1/files/{source}/uploads/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Upload {
    /// What names it here.
    pub id: String,
    /// The service's id of the source it goes to.
    pub service: String,
    /// Where the file will be, once whole.
    pub path: RelPath,
    /// How many bytes it has.
    pub size: u64,
    /// How many of them are kept: the offset of the next part.
    pub received: u64,
    /// When the file last changed, as was said when it was opened: whoever
    /// goes on with it another day compares it, so that two files of one
    /// name are not put together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
    /// The most bytes one part has.
    pub part_max: usize,
    /// Until when it waits for its next part (RFC 3339, UTC).
    pub until: String,
}

/// `GET /api/v1/files/{source}/uploads`: the caller's uploads to a source
/// that did not end.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Uploads {
    /// The uploads, the oldest first.
    pub uploads: Vec<Upload>,
}

/// What a person last did with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RecentAct {
    /// Read it.
    Opened,
    /// Made the folder.
    Made,
    /// Gave it another name.
    Renamed,
    /// Moved it here.
    Moved,
    /// Copied it here.
    Copied,
    /// Sent it.
    Uploaded,
    /// Brought it back from the trash.
    Restored,
    /// An act this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

/// One of a person's recent files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    /// The service's id of its source.
    pub service: String,
    /// The entry as it is now.
    pub entry: Entry,
    /// What was done with it.
    pub act: RecentAct,
    /// When (RFC 3339, UTC).
    pub at: String,
    /// The program that did it for the person, when one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}

/// `GET /api/v1/files/recent`: what the caller last did with their files
/// through paapeOS, the newest first. What somebody changes on the storage
/// itself is not here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recents {
    /// The files that are still where they were.
    pub recent: Vec<Recent>,
    /// The sources that did not answer, by service id: theirs are left out.
    pub failed: Vec<String>,
}

/// How far a copy, or a move to another source, got.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyProgress {
    /// The files copied whole.
    pub files_done: u64,
    /// The files there are.
    pub files: u64,
    /// The bytes copied.
    pub bytes_done: u64,
    /// The bytes there are.
    pub bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Listing;

    struct Nothing;

    #[crate::async_trait]
    impl FileEditor for Nothing {
        async fn make_folder(&self, _: &RelPath) -> WriteResult<()> {
            Err(WriteError::Denied)
        }
        async fn make_file(&self, _: &RelPath) -> WriteResult<()> {
            Err(WriteError::Denied)
        }
        async fn write(&self, _: &RelPath, _: u64, _: Vec<u8>) -> WriteResult<()> {
            Err(WriteError::Denied)
        }
        async fn copy(&self, _: &RelPath, _: &RelPath, _: u64, _: u64) -> WriteResult<()> {
            Err(WriteError::Denied)
        }
        async fn seal(&self, _: &RelPath, _: Option<u64>) -> WriteResult<()> {
            Err(WriteError::Denied)
        }
        async fn rename(&self, _: &RelPath, _: &RelPath) -> WriteResult<()> {
            Err(WriteError::Denied)
        }
        async fn erase(&self, _: &RelPath) -> WriteResult<()> {
            Err(WriteError::Denied)
        }
    }

    #[test]
    fn a_program_has_only_what_is_said_for_it_and_for_its_person() {
        let rights = |words: &[&str]| {
            FileRight::parse_all(&words.iter().map(ToString::to_string).collect::<Vec<_>>())
                .unwrap()
        };
        let writing = Writing {
            editor: Arc::new(Nothing),
            people: BTreeMap::from([
                ("ana".to_string(), rights(&["all"])),
                ("bruno".to_string(), rights(&["upload"])),
            ]),
            programs: BTreeMap::from([("bruno".to_string(), rights(&["upload", "erase"]))]),
        };
        assert_eq!(writing.rights("ana", false).len(), 8);
        assert!(writing.rights("ana", true).is_empty());
        assert_eq!(writing.rights("bruno", true), rights(&["upload"]));
        assert!(writing.rights("carla", false).is_empty());
    }

    #[test]
    fn the_folder_of_paapeos_is_in_no_listing_however_it_is_written() {
        let folder = |name: &str| Entry::folder(RelPath::parse(name).unwrap(), None);
        let entries = [
            ".paapeos",
            ".PaapeOS",
            "docs",
            "x/.paapeos",
            ".paapeos-notes",
        ]
        .map(folder)
        .to_vec();
        let page = Listing::page(entries, 0, 10, false);
        let names: Vec<&str> = page.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, [".paapeos-notes", "docs"]);
        assert_eq!(page.total, 2);
        assert!(is_own(".paapeos. ") && !is_own("paapeos"));
    }

    #[test]
    fn what_a_newer_server_sends_is_unknown_and_given_by_no_word() {
        let right: FileRight = serde_json::from_str("\"paint\"").unwrap();
        assert_eq!(right, FileRight::Unknown);
        assert!(FileRight::parse_all(&["unknown".into()]).is_err());
        for word in IfExists::WORDS {
            assert!(serde_json::from_str::<IfExists>(&format!("\"{word}\"")).is_ok());
        }
    }
}
