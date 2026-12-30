//! The trash of a source of files (ADR 93): what is thrown away goes to a
//! folder no listing shows, in the same source, with a note of what it was
//! beside it, and stays [`TRASH_DAYS`]. Nothing else is ever erased.

use super::write::{
    audited, id_of, incoming, invalid, new_id, own, refused, Filing, Finished, Who, INCOMING,
};
use super::{failed, path_of, timed};
use crate::Service;
use paapeos_core::files::{
    Entry, EntryKind, FileEditor, FileLibrary, FileRight, FileSource, FilesRefusal,
    FilesRefusalKind, IfExists, Placed, RecentAct, RelPath, Trash, Trashed, WriteError,
    WriteResult, PAGE_DEFAULT, PAGE_MAX, TRASH_DAYS, UPLOAD_DAYS,
};
use paapeos_core::model::{time, AuditOutcome};
use paapeos_core::people::Asker;
use paapeos_core::ports::ProviderError;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The seconds of a day.
pub(super) const DAY: u64 = 24 * 3600;
/// Where what is thrown away stays, in the folder paapeOS keeps for itself.
const TRASH: &str = "trash";
/// The note of what was thrown away, beside it.
const NOTE: &str = "note.json";
/// The folder of the thing itself, beside its note.
const THING: &str = "thing";
/// The longest note read back, in bytes.
const NOTE_MAX: usize = 16 * 1024;
/// How many notes are read at the same time.
const NOTES_AT_ONCE: usize = 8;
/// Who erases what is past its days, in the audit log.
pub(super) const ITSELF: &str = "paapeos";

/// Where the thing `id` of the trash is, which was called `name`.
pub(super) fn thing_of(id: &str, name: &str) -> Finished<RelPath> {
    own(&[TRASH, id, THING, name])
}

/// When `id` was made, in seconds since 1970.
fn made_at(id: &str) -> Option<u64> {
    let (seconds, _) = Uuid::try_parse(id).ok()?.get_timestamp()?.to_unix();
    Some(seconds)
}

/// The note of a thing in the trash.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Note {
    /// Where it was.
    path: RelPath,
    /// Whether it is a folder.
    folder: bool,
    size: Option<u64>,
    modified: Option<String>,
    by: String,
    #[serde(default)]
    program: Option<String>,
    /// When it was thrown away, in seconds since 1970.
    at: u64,
}

impl Note {
    fn told(self, id: String, service: &str) -> Trashed {
        let entry = if self.folder {
            Entry::folder(self.path, self.modified)
        } else {
            Entry::file(self.path, self.size.unwrap_or(0), self.modified)
        };
        Trashed {
            id,
            service: service.to_string(),
            entry,
            by: self.by,
            program: self.program,
            at: time::rfc3339(self.at),
            until: time::rfc3339(self.at.saturating_add(TRASH_DAYS * DAY)),
        }
    }
}

impl Filing {
    /// Puts what is at `path` in the trash of its source: first its note,
    /// then the thing, in one step.
    pub(super) async fn throw(
        &self,
        who: &Who,
        source: &FileSource,
        editor: &dyn FileEditor,
        path: &RelPath,
    ) -> Finished<Trashed> {
        let name = path
            .name()
            .ok_or_else(|| invalid("the top folder of a source cannot be thrown away"))?;
        let entry = timed(self.limit, source.library.item(path))
            .await
            .map_err(|error| failed(&error))?;
        let id = new_id();
        let note = Note {
            path: path.clone(),
            folder: entry.kind == EntryKind::Folder,
            size: entry.size,
            modified: entry.modified,
            by: who.person.clone(),
            program: who.program.clone(),
            at: time::now_unix(),
        };
        let bytes = serde_json::to_vec(&note)
            .map_err(|error| FilesRefusal::new(FilesRefusalKind::Failed, error.to_string()))?;
        let shell = own(&[TRASH, &id])?;
        let to = thing_of(&id, name)?;
        let mut put = self
            .put(source, editor, &id, bytes.clone(), path, &to)
            .await;
        if matches!(put, Err(WriteError::Full)) && self.use_spare(source, editor).await {
            // The way to make room must not need any.
            let _ = editor.erase(&shell).await;
            put = self.put(source, editor, &id, bytes, path, &to).await;
        }
        if let Err(error) = put {
            // Only the note was made, when the storage said no. When it did
            // not say, the thing may be in there: then nothing is erased
            // unless the thing is seen where it was.
            let said_no = match &error {
                WriteError::Source(ProviderError::NotFound(_)) => true,
                WriteError::Source(_) => self.moved(source, path, &to).await == Some(false),
                _ => true,
            };
            if said_no {
                let _ = editor.erase(&shell).await;
            }
            return Err(refused(error));
        }
        Ok(note.told(id, &source.service))
    }

    /// Writes the note `bytes` of the thing `id`, then moves it from `path`
    /// to its place `to` beside the note.
    async fn put(
        &self,
        source: &FileSource,
        editor: &dyn FileEditor,
        id: &str,
        bytes: Vec<u8>,
        path: &RelPath,
        to: &RelPath,
    ) -> WriteResult<()> {
        let at = |names: &[&str]| own(names).map_err(|_| WriteError::Name);
        let written = at(&[TRASH, id, NOTE])?;
        self.folders(editor, &at(&[TRASH, id, THING])?).await?;
        self.timed(editor.make_file(&written)).await?;
        self.timed(editor.write(&written, 0, bytes)).await?;
        self.rename(source, editor, path, to).await
    }

    /// Takes the thing `id` of the trash back to `to`, whose name is free,
    /// and drops its note.
    pub(super) async fn bring_back(
        &self,
        source: &FileSource,
        editor: &dyn FileEditor,
        id: &str,
        to: &RelPath,
    ) -> Finished<()> {
        let name = to.name().unwrap_or_default();
        self.rename(source, editor, &thing_of(id, name)?, to)
            .await
            .map_err(refused)?;
        self.drop_shell(editor, id).await;
        Ok(())
    }

    /// Removes the note and the empty folder of a thing that left the trash.
    pub(super) async fn drop_shell(&self, editor: &dyn FileEditor, id: &str) {
        let erased = match own(&[TRASH, id]) {
            Ok(shell) => editor.erase(&shell).await,
            Err(_) => return,
        };
        if let Err(error) = erased {
            tracing::warn!(%error, "the note of a thing that left the trash stays until its days end");
        }
    }

    /// The note of the thing `id` in the trash of `library`.
    async fn note(&self, library: &dyn FileLibrary, id: &str) -> Finished<Note> {
        let written = own(&[TRASH, id, NOTE])?;
        let chunk = timed(self.limit, library.read(&written, 0, NOTE_MAX))
            .await
            .map_err(|error| failed(&error))?;
        serde_json::from_slice::<Note>(&chunk.bytes)
            .ok()
            // The note is a file of the storage, which others may write.
            .filter(|note| {
                !note.path.is_root() && !note.path.components().any(paapeos_core::files::is_own)
            })
            .ok_or_else(|| {
                FilesRefusal::new(
                    FilesRefusalKind::Failed,
                    "the note of what this was cannot be read",
                )
            })
    }

    /// The ids in the folder `folder` of what paapeOS keeps, the oldest
    /// first.
    async fn ids(&self, library: &dyn FileLibrary, folder: &str) -> Finished<Vec<String>> {
        match timed(self.limit, library.whole(&own(&[folder])?)).await {
            Ok(held) => {
                let mut ids: Vec<String> =
                    held.entries.into_iter().map(|entry| entry.name).collect();
                // They sort by when they were made, letter by letter.
                ids.sort_unstable();
                Ok(ids)
            }
            // Nothing was kept there yet.
            Err(ProviderError::NotFound(_)) => Ok(Vec::new()),
            Err(error) => Err(failed(&error)),
        }
    }
}

impl Service {
    /// Sends what is at `path` of the caller's source to its trash, where it
    /// stays [`TRASH_DAYS`].
    ///
    /// # Errors
    ///
    /// As [`Service::file_new_folder`].
    pub async fn file_trash(&self, asker: &Asker, service: &str, path: &str) -> Finished<Trashed> {
        let (source, who, editor) = self.writable(asker, service, FileRight::Trash)?;
        let filing = self.filing();
        let thrown = match path_of(path) {
            Ok(path) => filing.throw(&who, &source, &*editor, &path).await,
            Err(why) => Err(why),
        };
        filing
            .record(&who, audited::TRASH, &source.service, &thrown)
            .await;
        thrown
    }

    /// One page of the trash of the caller's source, the newest first.
    /// Whoever reads the source reads it.
    ///
    /// # Errors
    ///
    /// As [`Service::file_folder`].
    pub async fn file_trash_list(
        &self,
        asker: &Asker,
        service: &str,
        offset: usize,
        limit: Option<usize>,
    ) -> Finished<Trash> {
        let source = self.file_source(asker, service)?;
        let limit = limit.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX);
        let filing = self.filing();
        let library = &*source.library;
        let all = filing.ids(library, TRASH).await?;
        let total = all.len();
        let ids: Vec<String> = all.into_iter().rev().skip(offset).take(limit).collect();
        let of_page = ids.len();
        let mut trashed = Vec::with_capacity(of_page);
        for some in ids.chunks(NOTES_AT_ONCE) {
            let notes = some.iter().map(|id| filing.note(library, id));
            let notes = futures::future::join_all(notes).await;
            trashed.extend(some.iter().zip(notes).filter_map(|(id, note)| {
                let note = note.ok()?;
                Some(note.told(id.clone(), &source.service))
            }));
        }
        Ok(Trash {
            unreadable: of_page - trashed.len(),
            trashed,
            total,
            offset,
        })
    }

    /// Takes the thing `id` of the trash back to where it was, making the
    /// folders above it again when they are gone.
    ///
    /// # Errors
    ///
    /// As [`Service::file_rename`]; `NotFound` for an id the trash does not
    /// hold.
    pub async fn file_restore(
        &self,
        asker: &Asker,
        service: &str,
        id: &str,
        how: IfExists,
    ) -> Finished<Placed> {
        let (source, who, editor) = self.writable(asker, service, FileRight::Restore)?;
        let filing = self.filing();
        let done = async {
            let id = id_of(id)?;
            self.may_replace(asker, &source, how)?;
            let to = filing.note(&*source.library, &id).await?.path;
            let name = to.name().unwrap_or_default();
            let thing = thing_of(&id, name)?;
            // Before any folder is made for it.
            timed(self.limit, source.library.item(&thing))
                .await
                .map_err(|error| failed(&error))?;
            if let Some(parent) = to.parent() {
                filing.folders(&*editor, &parent).await.map_err(refused)?;
            }
            let (at, replaced) = filing
                .land(&who, &source, &*editor, &thing, to, how)
                .await?;
            filing.drop_shell(&*editor, &id).await;
            self.placed(&source, &at, replaced).await
        }
        .await;
        filing
            .record(&who, audited::RESTORE, &source.service, &done)
            .await;
        if let Ok(done) = &done {
            filing
                .remember(&who, service, &done.entry.path, RecentAct::Restored)
                .await;
        }
        done
    }

    /// Erases one thing of the trash of the caller's source for good, or all
    /// it holds when `id` is `None`: the only use case that erases what
    /// somebody asks to. The work goes on when nobody waits for it; it
    /// answers how many things were erased.
    ///
    /// # Errors
    ///
    /// As [`Service::file_restore`].
    pub(crate) fn file_erase(
        &self,
        asker: &Asker,
        service: &str,
        id: Option<&str>,
    ) -> Finished<impl std::future::Future<Output = Finished<usize>> + Send + 'static> {
        let (source, who, editor) = self.writable(asker, service, FileRight::Erase)?;
        let id = id.map(id_of).transpose()?;
        let filing = self.filing();
        Ok(async move {
            let done = filing.empty(&source, &*editor, id, None).await;
            // There may be room for it again: the storage may fill once more.
            filing.keep_spare(&source, &*editor).await;
            filing
                .record(&who, audited::ERASE, &source.service, &done)
                .await;
            done
        })
    }

    /// Erases, in every source somebody writes, what has been in the trash
    /// for [`TRASH_DAYS`], and what came in and was left half way for
    /// [`UPLOAD_DAYS`]. Called once in a while.
    pub async fn sweep_files(&self, now: u64) {
        let filing = self.filing();
        for source in &self.providers.files {
            let Some(writing) = &source.writing else {
                continue;
            };
            let editor = &*writing.editor;
            let old = now.saturating_sub(TRASH_DAYS * DAY);
            let expired = filing.empty(source, editor, None, Some(old)).await;
            match expired {
                Ok(0) => {}
                Ok(_) => {
                    let done = AuditOutcome::Succeeded;
                    filing
                        .log(ITSELF, audited::EXPIRE, &source.service, done)
                        .await;
                }
                // Tried again at every turn: said in the log, not each time
                // in the audit.
                Err(why) => {
                    tracing::warn!(service = %source.service, error = %why.message, "the trash of a source could not be emptied of what is past its days");
                }
            }
            filing.drop_half(source, editor, now).await;
            filing.keep_spare(source, editor).await;
        }
    }
}

impl Filing {
    /// Erases the thing `one` of the trash of `source`, or all it holds;
    /// with `before`, only what was thrown away before then. Goes on past a
    /// thing that cannot be erased, and says so at the end.
    async fn empty(
        &self,
        source: &FileSource,
        editor: &dyn FileEditor,
        one: Option<String>,
        before: Option<u64>,
    ) -> Finished<usize> {
        let ids = match one {
            Some(id) => {
                let shell = own(&[TRASH, &id])?;
                timed(self.limit, source.library.item(&shell))
                    .await
                    .map_err(|error| failed(&error))?;
                vec![id]
            }
            None => self.ids(&*source.library, TRASH).await?,
        };
        let mut erased = 0;
        let mut stopped = None;
        for id in ids {
            // What is not an id of ours has no age, and is left alone.
            let Some(at) = made_at(&id) else { continue };
            if before.is_some_and(|before| at >= before) {
                continue;
            }
            // The thing first: while any of it is left, its note says what
            // it was.
            let gone = async {
                editor
                    .erase(&own(&[TRASH, &id, THING])?)
                    .await
                    .map_err(refused)?;
                editor.erase(&own(&[TRASH, &id])?).await.map_err(refused)
            }
            .await;
            match gone {
                Ok(()) => erased += 1,
                Err(why) => stopped = Some(why),
            }
        }
        stopped.map_or(Ok(erased), Err)
    }

    /// Erases what came in to `source` and was left half way: an upload
    /// whose days ended, and what no upload knows of and is as old.
    async fn drop_half(&self, source: &FileSource, editor: &dyn FileEditor, now: u64) {
        let Ok(waited) = self.end_old_uploads(&source.service, now).await else {
            return;
        };
        let Ok(ids) = self.ids(&*source.library, INCOMING).await else {
            return;
        };
        let old = now.saturating_sub(UPLOAD_DAYS * DAY);
        for id in ids {
            if waited.contains(&id) || made_at(&id).is_none_or(|at| at >= old) {
                continue;
            }
            let Ok(half) = incoming(&id) else { continue };
            if let Err(error) = editor.erase(&half).await {
                tracing::warn!(%error, service = %source.service, "what was left half way could not be erased");
            }
        }
    }
}
