//! Files (ADR 36): each person's folders and the folders shared with them.
//! What changes them (ADR 93) is in the modules below: `write` (folders
//! and names), `trash`, `upload`, `copy`; `recent` keeps what a person last
//! did, and `thumbs` makes the small pictures.
//!
//! A source is shown only to the person it belongs to, or to one of the
//! people it is shared with, as [`Asker::owner`] with [`Own::Files`] names
//! them: a person of any role reads theirs, an operator reads nobody
//! else's, a program reads only with a grant of `files` from its person, a
//! machine and nobody read none. A source the caller may not read answers
//! exactly as one that does not exist.
//!
//! Every call to a source runs under the time limit. Reading content holds
//! one of [`READS_MAX`] permits for as long as the file is read. What is
//! read is not logged, audited nor published; what a person opened is kept
//! for them alone, among their recent files.

mod copy;
mod recent;
mod thumbs;
mod trash;
mod upload;
mod write;

pub use copy::CopyOrder;
pub use thumbs::Thumb;
pub use upload::Announced;

use crate::Service;
use paapeos_core::files::{
    self, sniff, Content, Entry, FileRoot, FileSearch, FileSource, FilesRefusal, FilesRefusalKind,
    FilesView, Folder, Found, Item, RelPath, View, ARCHIVE_BYTES_MAX, ARCHIVE_FILES_MAX, CHUNK_MAX,
    PAGE_DEFAULT, PAGE_MAX, READS_MAX, READS_PER_PERSON, READ_IDLE_SECONDS, SEARCH_DEPTH,
    SEARCH_MAX, SEARCH_SECONDS, SEARCH_VISIT, SNIFF_LEN,
};
use paapeos_core::people::{Asker, Own};
use paapeos_core::plain::plain;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::presentation::ui::{Screen, Target};
use paapeos_core::Section;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use write::{rights_of, Who};

/// What the files of a server share over every request.
#[derive(Debug)]
pub(crate) struct FilesPart {
    /// The places to read content and to search.
    reads: Places,
    /// The places to write: the parts of uploads, and copies.
    writes: Places,
    /// The small pictures made lately, and the places to make them.
    thumbs: thumbs::Thumbs,
    /// The uploads a part is being written of, by id.
    uploading: std::sync::Mutex<std::collections::HashSet<String>>,
    /// The copies that go on, by operation: whose, and how to stop one.
    copies: copy::Copies,
    /// One change of somebody's recent files at a time.
    recent: tokio::sync::Mutex<()>,
}

impl Default for FilesPart {
    fn default() -> FilesPart {
        FilesPart {
            reads: Places::new(READS_MAX, READS_PER_PERSON),
            writes: Places::new(files::WRITES_MAX, files::WRITES_PER_PERSON),
            thumbs: thumbs::Thumbs::default(),
            uploading: std::sync::Mutex::default(),
            copies: copy::Copies::default(),
            recent: tokio::sync::Mutex::default(),
        }
    }
}

/// The places to do something, shared by every request of a server: so many
/// in all, and so many for one person.
#[derive(Debug, Clone)]
struct Places {
    all: Arc<Semaphore>,
    each: usize,
    people: Arc<std::sync::Mutex<std::collections::HashMap<String, usize>>>,
}

/// One place, given back when dropped.
#[derive(Debug)]
pub(crate) struct Place {
    _all: OwnedSemaphorePermit,
    people: Arc<std::sync::Mutex<std::collections::HashMap<String, usize>>>,
    person: String,
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Ok(mut people) = self.people.lock() {
            if let Some(count) = people.get_mut(&self.person) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    people.remove(&self.person);
                }
            }
        }
    }
}

impl Places {
    fn new(all: usize, each: usize) -> Places {
        Places {
            all: Arc::new(Semaphore::new(all)),
            each,
            people: Arc::default(),
        }
    }

    /// A place for `person`, or `TooMany` when the server's are taken or
    /// that person holds all of theirs already.
    fn take(&self, person: &str) -> Result<Place, FilesRefusal> {
        let too_many = || {
            FilesRefusal::new(
                FilesRefusalKind::TooMany,
                "too many files are being read or written now; try again in a moment",
            )
        };
        let mut people = self.people.lock().map_err(|_| too_many())?;
        let held = people.get(person).copied().unwrap_or(0);
        if held >= self.each {
            return Err(too_many());
        }
        let all = self
            .all
            .clone()
            .try_acquire_owned()
            .map_err(|_| too_many())?;
        people.insert(person.to_string(), held + 1);
        Ok(Place {
            _all: all,
            people: self.people.clone(),
            person: person.to_string(),
        })
    }
}

/// A read's place, and when it was last used: a watch gives the place back
/// once the read goes [`READ_IDLE_SECONDS`] without a piece asked for.
#[derive(Debug)]
struct Held {
    place: std::sync::Mutex<Option<Place>>,
    last: std::sync::Mutex<tokio::time::Instant>,
}

impl Held {
    /// Holds `place`, and starts the watch, which ends with the read.
    fn new(place: Place) -> Arc<Held> {
        let held = Arc::new(Held {
            place: std::sync::Mutex::new(Some(place)),
            last: std::sync::Mutex::new(tokio::time::Instant::now()),
        });
        let watched = Arc::downgrade(&held);
        let idle = Duration::from_secs(READ_IDLE_SECONDS);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(idle / 4).await;
                let Some(held) = watched.upgrade() else {
                    return;
                };
                let last = *held.last.lock().unwrap_or_else(|e| e.into_inner());
                if last.elapsed() >= idle {
                    held.place.lock().unwrap_or_else(|e| e.into_inner()).take();
                    return;
                }
            }
        });
        held
    }

    /// Marks a piece asked for; `false` once the place was given up.
    fn touch(&self) -> bool {
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) = tokio::time::Instant::now();
        self.place
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }
}

/// What a source's failure says to the caller: never a path.
fn failed(error: &ProviderError) -> FilesRefusal {
    match error {
        ProviderError::NotFound(_) => FilesRefusal::not_found(),
        other => FilesRefusal::new(FilesRefusalKind::Failed, other.to_string()),
    }
}

/// `call` under `limit`.
async fn timed<T>(
    limit: Duration,
    call: impl std::future::Future<Output = ProviderResult<T>>,
) -> ProviderResult<T> {
    match tokio::time::timeout(limit, call).await {
        Ok(result) => result,
        Err(_) => Err(ProviderError::Timeout(
            "the source did not answer in time".into(),
        )),
    }
}

/// A path the caller sent, checked. What paapeOS keeps for itself in a
/// source is not theirs to reach.
fn path_of(text: &str) -> Result<RelPath, FilesRefusal> {
    let path = RelPath::parse(text)
        .map_err(|why| FilesRefusal::new(FilesRefusalKind::Invalid, why.to_string()))?;
    if path.components().any(files::is_own) {
        return Err(FilesRefusal::not_found());
    }
    Ok(path)
}

/// A file opened for the caller: what it is and how it is served, and the
/// pieces of it, one at a time. It holds a permit to read until dropped.
pub struct OpenFile {
    /// The file and how it is served.
    pub item: Item,
    /// Its size when it was opened.
    pub size: u64,
    source: FileSource,
    limit: Duration,
    held: Arc<Held>,
}

/// Some of the text of a file.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct FileText {
    /// The file.
    pub item: Item,
    /// The text.
    pub text: String,
    /// Whether the file goes on after it.
    pub cut: bool,
    /// Where it goes on, in bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<u64>,
}

/// One file of a download archive: where it is and what it is called in it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ArchiveFile {
    /// The source's id.
    pub service: String,
    /// Where it is, from its source's root.
    pub path: RelPath,
    /// Its name in the archive: its relative path, cleaned.
    pub name: String,
    /// Its size, when the source says.
    pub size: Option<u64>,
}

/// What one download archive holds, before it is sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArchivePlan {
    /// The files, in the order chosen or walked.
    pub files: Vec<ArchiveFile>,
    /// How many bytes of files they are, as far as the sources said.
    pub bytes: u64,
}

/// A name inside an archive: the path's components, without anything that
/// could escape the folder an archive is unpacked into.
fn archive_name(path: &RelPath) -> String {
    path.components()
        .filter(|part| !part.is_empty() && *part != "." && *part != "..")
        .map(|part| {
            part.chars()
                .map(|c| {
                    if c == '/' || c == '\\' || c.is_control() {
                        '_'
                    } else {
                        c
                    }
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn add_archive_file(
    plan: &mut ArchivePlan,
    seen: &mut std::collections::BTreeSet<(String, String)>,
    service: &str,
    entry: &Entry,
) -> Result<(), FilesRefusal> {
    if !seen.insert((service.to_string(), entry.path.as_str().to_string())) {
        return Ok(());
    }
    if plan.files.len() >= ARCHIVE_FILES_MAX {
        return Err(FilesRefusal::new(
            FilesRefusalKind::Invalid,
            format!("an archive holds at most {ARCHIVE_FILES_MAX} files"),
        ));
    }
    plan.bytes = plan.bytes.saturating_add(entry.size.unwrap_or(0));
    if plan.bytes > ARCHIVE_BYTES_MAX {
        return Err(FilesRefusal::new(
            FilesRefusalKind::Invalid,
            format!("an archive holds at most {ARCHIVE_BYTES_MAX} bytes"),
        ));
    }
    plan.files.push(ArchiveFile {
        service: service.to_string(),
        path: entry.path.clone(),
        name: archive_name(&entry.path),
        size: entry.size,
    });
    Ok(())
}

impl std::fmt::Debug for OpenFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenFile")
            .field("item", &self.item)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl OpenFile {
    /// At most `length` bytes (never more than [`CHUNK_MAX`]) from
    /// `offset`. Empty past the end.
    ///
    /// # Errors
    ///
    /// [`FilesRefusalKind::Failed`] when the source fails, or the file
    /// changed size or date since it was opened (a half-written file is not served
    /// as if it were whole); `NotFound` when it is gone or now leads out of
    /// its root.
    pub async fn chunk(&self, offset: u64, length: usize) -> Result<Vec<u8>, FilesRefusal> {
        if !self.held.touch() {
            return Err(FilesRefusal::new(
                FilesRefusalKind::Failed,
                "the read stopped: nothing was asked of it for too long",
            ));
        }
        let chunk = timed(
            self.limit,
            self.source
                .library
                .read(&self.item.entry.path, offset, length.min(CHUNK_MAX)),
        )
        .await
        .map_err(|error| failed(&error))?;
        let rewritten = match (&chunk.modified, &self.item.entry.modified) {
            (Some(now), Some(then)) => now != then,
            _ => false,
        };
        if chunk.size != self.size || rewritten {
            return Err(FilesRefusal::new(
                FilesRefusalKind::Failed,
                "the file changed while it was read",
            ));
        }
        Ok(chunk.bytes)
    }
}

impl Service {
    /// A place to read for the caller's person.
    fn read_place(&self, asker: &Asker) -> Result<Place, FilesRefusal> {
        let person = asker
            .owner(Own::Files)
            .ok_or_else(FilesRefusal::not_found)?;
        self.files_part.reads.take(person)
    }

    /// The sources the caller reads: theirs first, then the shared ones.
    fn file_sources(&self, asker: &Asker) -> Vec<&FileSource> {
        let Some(person) = asker.owner(Own::Files) else {
            return Vec::new();
        };
        let mut sources: Vec<&FileSource> = self
            .providers
            .files
            .iter()
            .filter(|source| source.holder.admits(person))
            .collect();
        sources.sort_by_key(|source| source.holder.is_shared());
        sources
    }

    /// The ids of the sources the caller reads, without asking any of them.
    #[must_use]
    pub fn folders_of(&self, asker: &Asker) -> Vec<&str> {
        let sources = self.file_sources(asker).into_iter();
        sources.map(|source| source.service.as_str()).collect()
    }

    /// The caller's source `service`, or the same refusal as for one that
    /// does not exist.
    fn file_source(&self, asker: &Asker, service: &str) -> Result<FileSource, FilesRefusal> {
        self.file_sources(asker)
            .into_iter()
            .find(|source| source.service == service)
            .cloned()
            .ok_or_else(FilesRefusal::not_found)
    }

    /// The caller's roots, each asked now whether it answers.
    pub async fn files(&self, asker: &Asker) -> FilesView {
        let reads = self
            .file_sources(asker)
            .into_iter()
            .map(|source| async move {
                let top = match timed(self.limit, source.library.item(&RelPath::root())).await {
                    Ok(entry) => Section::Ready(entry),
                    Err(error) => Section::Failed(paapeos_core::section::Failure::from(&error)),
                };
                FileRoot {
                    service: source.service.clone(),
                    name: source.name.clone(),
                    shared: source.holder.is_shared(),
                    rights: rights_of(asker, source).into_iter().collect(),
                    top,
                }
            });
        FilesView {
            configured: !self.providers.files.is_empty(),
            person: asker.owner(Own::Files).map(str::to_string),
            roots: futures::future::join_all(reads).await,
        }
    }

    /// One page of the folder `path` of the caller's source `service`.
    ///
    /// # Errors
    ///
    /// `NotFound` when the source is not the caller's, or there is no such
    /// folder; `Invalid` for a path that is not one; `Failed` when the
    /// source did not answer, never an empty folder.
    pub async fn file_folder(
        &self,
        asker: &Asker,
        service: &str,
        path: &str,
        offset: usize,
        limit: Option<usize>,
    ) -> Result<Folder, FilesRefusal> {
        let view = View::page(offset, limit.unwrap_or(PAGE_DEFAULT));
        self.file_view(asker, service, path, view).await
    }

    /// What `view` asks for of the folder `path` of the caller's source
    /// `service`: its order and its filter are over the whole folder.
    ///
    /// # Errors
    ///
    /// As [`Service::file_folder`].
    pub async fn file_view(
        &self,
        asker: &Asker,
        service: &str,
        path: &str,
        mut view: View,
    ) -> Result<Folder, FilesRefusal> {
        let source = self.file_source(asker, service)?;
        let path = path_of(path)?;
        view.limit = view.limit.clamp(1, PAGE_MAX);
        let offset = view.offset;
        let listing = timed(self.limit, source.library.view(&path, &view))
            .await
            .map_err(|error| failed(&error))?;
        Ok(Folder {
            service: source.service,
            name: source.name,
            path,
            offset,
            listing,
        })
    }

    /// What the entry `path` of the caller's source is, and for a file how
    /// it is served, read from its first bytes.
    ///
    /// # Errors
    ///
    /// As [`Service::file_folder`].
    pub async fn file_item(
        &self,
        asker: &Asker,
        service: &str,
        path: &str,
    ) -> Result<Item, FilesRefusal> {
        let source = self.file_source(asker, service)?;
        let path = path_of(path)?;
        self.item_of(&source, &path).await
    }

    async fn item_of(&self, source: &FileSource, path: &RelPath) -> Result<Item, FilesRefusal> {
        let entry = timed(self.limit, source.library.item(path))
            .await
            .map_err(|error| failed(&error))?;
        let content = if entry.is_folder() {
            None
        } else {
            let head = timed(self.limit, source.library.read(path, 0, SNIFF_LEN))
                .await
                .map_err(|error| failed(&error))?;
            let whole = head.bytes.len() as u64 >= head.size;
            let served = sniff(&entry.name, &head.bytes, whole);
            Some(Content {
                content_type: served.content_type.to_string(),
                kind: served.kind,
                inline: served.inline,
            })
        };
        Ok(Item {
            service: source.service.clone(),
            source: source.name.clone(),
            entry,
            content,
        })
    }

    /// The files one download archive holds for `places`, each a source's id
    /// and a path, walking the folders among them a page at a time. The
    /// limits of an archive are checked here, before any byte is sent.
    ///
    /// # Errors
    ///
    /// As [`Service::file_item`]; `Invalid` when nothing was chosen, a
    /// folder is longer than paapeOS reads, or the archive would hold too
    /// many files or bytes.
    pub async fn file_archive(
        &self,
        asker: &Asker,
        places: &[(String, String)],
    ) -> Result<ArchivePlan, FilesRefusal> {
        if places.is_empty() {
            return Err(FilesRefusal::new(
                FilesRefusalKind::Invalid,
                "choose at least one file or folder",
            ));
        }
        let mut plan = ArchivePlan::default();
        let mut seen_files = std::collections::BTreeSet::new();
        let mut seen_folders = std::collections::BTreeSet::new();
        let mut queue = std::collections::VecDeque::new();
        for (service, text) in places {
            let source = self.file_source(asker, service)?;
            let path = path_of(text)?;
            let entry = timed(self.limit, source.library.item(&path))
                .await
                .map_err(|error| failed(&error))?;
            if entry.is_folder() {
                if seen_folders.insert((source.service.clone(), entry.path.as_str().to_string())) {
                    queue.push_back((source, entry.path));
                }
            } else {
                add_archive_file(&mut plan, &mut seen_files, &source.service, &entry)?;
            }
        }
        while let Some((source, folder)) = queue.pop_front() {
            let mut offset = 0;
            loop {
                let view = View::page(offset, PAGE_MAX);
                let listing = timed(self.limit, source.library.view(&folder, &view))
                    .await
                    .map_err(|error| failed(&error))?;
                if listing.truncated {
                    return Err(FilesRefusal::new(
                        FilesRefusalKind::Invalid,
                        "a folder of the archive is longer than paapeOS reads",
                    ));
                }
                let got = listing.entries.len();
                for entry in &listing.entries {
                    if entry.is_folder() {
                        if seen_folders
                            .insert((source.service.clone(), entry.path.as_str().to_string()))
                        {
                            queue.push_back((source.clone(), entry.path.clone()));
                        }
                    } else {
                        add_archive_file(&mut plan, &mut seen_files, &source.service, entry)?;
                    }
                }
                offset += got;
                if got == 0 || offset >= listing.total {
                    break;
                }
            }
        }
        // Of several sources, each has a folder of its own: two may hold the
        // same path, and an archive holds a name once.
        let first = plan.files.first().map(|file| file.service.clone());
        if plan
            .files
            .iter()
            .any(|file| Some(&file.service) != first.as_ref())
        {
            for file in &mut plan.files {
                file.name = format!("{}/{}", file.service, file.name);
            }
        }
        Ok(plan)
    }

    /// Opens the file `path` of the caller's source to be read a piece at a
    /// time, holding one of the server's [`READS_MAX`] permits.
    ///
    /// # Errors
    ///
    /// As [`Service::file_item`]; `NotFound` for a folder; `TooMany` when
    /// every permit is taken.
    pub async fn file_open(
        &self,
        asker: &Asker,
        service: &str,
        path: &str,
    ) -> Result<OpenFile, FilesRefusal> {
        let source = self.file_source(asker, service)?;
        let path = path_of(path)?;
        let place = self.read_place(asker)?;
        let item = self.item_of(&source, &path).await?;
        let Some(size) = item.entry.size.filter(|_| !item.entry.is_folder()) else {
            return Err(FilesRefusal::not_found());
        };
        if let Some(who) = Who::person(asker) {
            self.filing()
                .remember(&who, &source.service, &path, files::RecentAct::Opened)
                .await;
        }
        Ok(OpenFile {
            item,
            size,
            source,
            limit: self.limit,
            held: Held::new(place),
        })
    }

    /// The text of the file `path`, at most `max` bytes from `from`, for a
    /// reader that shows only text (MCP): refused for anything that is not
    /// plain text. A character cut at either end is left out.
    ///
    /// # Errors
    ///
    /// As [`Service::file_open`]; `Invalid` when the file is not text.
    pub async fn file_text(
        &self,
        asker: &Asker,
        service: &str,
        path: &str,
        from: u64,
        max: usize,
    ) -> Result<FileText, FilesRefusal> {
        let open = self.file_open(asker, service, path).await?;
        let is_text = open
            .item
            .content
            .as_ref()
            .is_some_and(|content| content.inline && content.kind == files::MediaKind::Text);
        if !is_text {
            return Err(FilesRefusal::new(
                FilesRefusalKind::Invalid,
                "only a text file can be read here; download it instead",
            ));
        }
        let mut bytes = Vec::new();
        let left = open.size.saturating_sub(from);
        let want = usize::try_from(left).unwrap_or(usize::MAX).min(max);
        while bytes.len() < want {
            let chunk = open
                .chunk(
                    from + bytes.len() as u64,
                    (want - bytes.len()).min(CHUNK_MAX),
                )
                .await?;
            if chunk.is_empty() {
                break;
            }
            bytes.extend(chunk);
        }
        bytes.truncate(want);
        // The end of a character whose start is before `from`.
        let inside = if from == 0 {
            0
        } else {
            let rest = bytes.iter().take(3);
            rest.take_while(|byte| **byte & 0xC0 == 0x80).count()
        };
        bytes.drain(..inside);
        // A cut may fall inside a character.
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(error) => {
                let valid = error.utf8_error().valid_up_to();
                let mut bytes = error.into_bytes();
                bytes.truncate(valid);
                String::from_utf8(bytes).unwrap_or_default()
            }
        };
        let end = from + (inside + text.len()) as u64;
        Ok(FileText {
            next: (end < open.size && !text.is_empty()).then_some(end),
            cut: end < open.size,
            item: open.item,
            text,
        })
    }

    /// What the caller's sources hold whose name contains `query` (case and
    /// accents ignored), walking each breadth first, at most [`SEARCH_DEPTH`] deep,
    /// [`SEARCH_VISIT`] entries and [`SEARCH_SECONDS`] seconds in all, and
    /// [`SEARCH_MAX`] results. Says when it stopped early.
    ///
    /// # Errors
    ///
    /// `Invalid` for an empty or too long search.
    pub async fn file_search(
        &self,
        asker: &Asker,
        query: &str,
    ) -> Result<FileSearch, FilesRefusal> {
        self.file_search_in(asker, query, None).await
    }

    /// [`Service::file_search`], only in the caller's source `source` when
    /// one is named.
    ///
    /// # Errors
    ///
    /// As [`Service::file_search`]; [`FilesRefusalKind::NotFound`] when
    /// `source` is not one of the caller's.
    pub async fn file_search_in(
        &self,
        asker: &Asker,
        query: &str,
        source: Option<&str>,
    ) -> Result<FileSearch, FilesRefusal> {
        let query =
            files::query(query).map_err(|why| FilesRefusal::new(FilesRefusalKind::Invalid, why))?;
        let one = source
            .map(|service| self.file_source(asker, service))
            .transpose()?;
        let sources = match &one {
            Some(one) => vec![one],
            None => self.file_sources(asker),
        };
        // A search reads folders for as long as it walks: it takes a place
        // as a download does. Nobody's files, no place.
        let _place = match asker.owner(Own::Files) {
            Some(_) => Some(self.read_place(asker)?),
            None => None,
        };
        let needle = plain(&query);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(SEARCH_SECONDS);
        let mut found = Vec::new();
        let mut failed_sources = Vec::new();
        let mut visited = 0usize;
        let mut complete = true;
        'sources: for source in sources {
            let mut queue = std::collections::VecDeque::from([RelPath::root()]);
            while let Some(folder) = queue.pop_front() {
                let left = deadline.saturating_duration_since(tokio::time::Instant::now());
                if left.is_zero() {
                    complete = false;
                    break 'sources;
                }
                let read = timed(left.min(self.limit), source.library.whole(&folder)).await;
                let held = match read {
                    Ok(held) => held,
                    Err(_) if folder.is_root() => {
                        failed_sources.push(source.service.clone());
                        complete = false;
                        break;
                    }
                    // Gone since, or a link that is not followed: there is
                    // nothing of the source in it.
                    Err(ProviderError::NotFound(_)) => continue,
                    // A folder that cannot be read is skipped.
                    Err(_) => {
                        complete = false;
                        continue;
                    }
                };
                complete &= !held.truncated;
                for entry in held.entries {
                    visited += 1;
                    if entry.is_folder() {
                        if entry.path.depth() < SEARCH_DEPTH {
                            queue.push_back(entry.path.clone());
                        } else {
                            complete = false;
                        }
                    }
                    if plain(&entry.name).contains(&needle) {
                        found.push(Found {
                            service: source.service.clone(),
                            entry,
                        });
                        if found.len() >= SEARCH_MAX {
                            complete = false;
                            break 'sources;
                        }
                    }
                    if visited >= SEARCH_VISIT {
                        complete = false;
                        break 'sources;
                    }
                }
            }
        }
        Ok(FileSearch {
            query,
            found,
            complete,
            failed: failed_sources,
        })
    }
}

impl Service {
    /// The reader's roots as a screen (`GET /api/v1/files/ui`), built for
    /// the asker of `tx`.
    pub async fn files_screen(&self, tx: &crate::screens::Texts<'_>) -> Screen {
        crate::screens::files::files(tx, &self.files(tx.asker).await)
    }

    /// The screen of a place of files (a folder or a file), built for the
    /// asker of `tx`; `None` for any other place. A file's place that is a
    /// folder shows the folder.
    ///
    /// # Errors
    ///
    /// As [`Service::file_folder`] and [`Service::file_item`].
    pub async fn files_place_screen(
        &self,
        tx: &crate::screens::Texts<'_>,
        target: &Target,
    ) -> Option<Result<Screen, FilesRefusal>> {
        Some(match target {
            Target::Folder {
                source,
                path,
                offset,
            } => self
                .file_folder(tx.asker, source, path.as_str(), offset.unwrap_or(0), None)
                .await
                .map(|folder| crate::screens::files::folder(tx, &folder)),
            Target::File { source, path } => {
                match self.file_item(tx.asker, source, path.as_str()).await {
                    Ok(item) if item.entry.is_folder() => self
                        .file_folder(tx.asker, source, path.as_str(), 0, None)
                        .await
                        .map(|folder| crate::screens::files::folder(tx, &folder)),
                    Ok(item) => Ok(crate::screens::files::file(tx, &item)),
                    Err(refused) => Err(refused),
                }
            }
            Target::FileSearch { q, source } => self
                .file_search_in(tx.asker, q, source.as_deref())
                .await
                .map(|found| crate::screens::files::search(tx, &found, source.as_deref())),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests;
