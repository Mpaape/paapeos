//! Changing a source of files (ADR 93): folders, names, and the trash.
//!
//! Who may do what is decided here, from what the operator wrote for the
//! source and the person ([`rights_of`]); a program needs it written for it
//! too. A name that is taken is never replaced in silence, and what is
//! thrown away goes to the trash of its own source, a folder no listing
//! shows, where it stays [`TRASH_DAYS`].

use super::{failed, path_of, timed, FilesPart};
use crate::Service;
use paapeos_core::files::{
    check_new_name, numbered, Entry, EntryKind, FileEditor, FileLibrary, FileRight, FileSource,
    FilesRefusal, FilesRefusalKind, IfExists, Placed, RecentAct, RelPath, Trash, Trashed,
    WriteError, WriteResult, NUMBERS_MAX, OWN_FOLDER, PAGE_DEFAULT, PAGE_MAX, TRASH_DAYS,
    UPLOAD_DAYS,
};
use paapeos_core::model::{time, AuditEvent, AuditOutcome};
use paapeos_core::people::{Asker, Own};
use paapeos_core::ports::{AuditLog, ProviderError, StateStore};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// The seconds of a day.
const DAY: u64 = 24 * 3600;
/// Where what is thrown away stays, in [`OWN_FOLDER`].
const TRASH: &str = "trash";
/// Where what comes in is written until it is whole, in [`OWN_FOLDER`].
const INCOMING: &str = "incoming";
/// The note of what was thrown away, beside it.
const NOTE: &str = "note.json";
/// The folder of the thing itself, beside its note.
const THING: &str = "thing";
/// The longest note read back, in bytes.
const NOTE_MAX: usize = 16 * 1024;
/// How many notes are read at the same time.
const NOTES_AT_ONCE: usize = 8;
/// The calls a write makes, each of which has the time limit of one read.
const CALLS: u32 = 4;
/// Who erases what is past its days, in the audit log.
const ITSELF: &str = "paapeos";

/// The audit names of what changes files. The target is the source, never a
/// path: the log is read by operators, who read nobody's files (ADR 36).
pub(crate) mod audited {
    /// A folder made.
    pub const NEW_FOLDER: &str = "files.folder.create";
    /// Another name.
    pub const RENAME: &str = "files.rename";
    /// Another folder.
    pub const MOVE: &str = "files.move";
    /// A copy.
    pub const COPY: &str = "files.copy";
    /// A file sent.
    pub const UPLOAD: &str = "files.upload";
    /// To the trash.
    pub const TRASH: &str = "files.trash";
    /// Back from the trash.
    pub const RESTORE: &str = "files.restore";
    /// Out of the trash for good.
    pub const ERASE: &str = "files.erase";
    /// Out of the trash for good, its days being over.
    pub const EXPIRE: &str = "files.trash.expire";
}

/// What a use case of writing gave.
pub(crate) type Finished<T> = Result<T, FilesRefusal>;

/// What the caller may do to `source` besides reading it.
pub(super) fn rights_of(asker: &Asker, source: &FileSource) -> BTreeSet<FileRight> {
    match (&source.writing, asker.owner(Own::Files)) {
        (Some(writing), Some(person)) => writing.rights(person, !asker.is_person()),
        _ => BTreeSet::new(),
    }
}

/// Who writes: a person, or a program for one.
#[derive(Debug, Clone)]
pub(super) struct Who {
    /// The person, as others know them.
    pub(super) person: String,
    /// What their things are kept under.
    pub(super) key: String,
    /// The program, when it is one.
    pub(super) program: Option<String>,
}

impl Who {
    pub(super) fn of(asker: &Asker) -> Option<Who> {
        Some(Who {
            person: asker.owner(Own::Files)?.to_string(),
            key: asker.storage_owner(Own::Files)?,
            program: asker
                .principal()
                .filter(|_| !asker.is_person())
                .map(|who| who.name.clone()),
        })
    }

    /// The person themselves; `None` for a program of theirs.
    pub(super) fn person(asker: &Asker) -> Option<Who> {
        Who::of(asker).filter(|who| who.program.is_none())
    }

    /// Who the audit log names.
    fn actor(&self) -> &str {
        self.program.as_deref().unwrap_or(&self.person)
    }
}

pub(super) fn invalid(why: impl Into<String>) -> FilesRefusal {
    FilesRefusal::new(FilesRefusalKind::Invalid, why)
}

/// What a write that did not happen says to the caller: never a path.
pub(super) fn refused(error: WriteError) -> FilesRefusal {
    let kind = match &error {
        WriteError::Exists => FilesRefusalKind::Exists,
        WriteError::Denied => FilesRefusalKind::StorageReadOnly,
        WriteError::Full => FilesRefusalKind::Full,
        WriteError::Name | WriteError::Link | WriteError::OtherDisk => FilesRefusalKind::Invalid,
        WriteError::Busy => FilesRefusalKind::Failed,
        WriteError::Source(error) => return failed(error),
    };
    FilesRefusal::new(kind, error.to_string())
}

/// The path of `names` in the folder paapeOS keeps for itself.
fn own(names: &[&str]) -> Finished<RelPath> {
    std::iter::once(&OWN_FOLDER)
        .chain(names)
        .try_fold(RelPath::root(), |path, name| path.join(name))
        .map_err(|why| invalid(why.to_string()))
}

/// Where what comes in under `id` is written until it is whole.
pub(super) fn incoming(id: &str) -> Finished<RelPath> {
    own(&[INCOMING, id])
}

/// A new id: the time it was made is in it, and ids sort by it.
pub(super) fn new_id() -> String {
    Uuid::now_v7().simple().to_string()
}

/// `text` as an id made by [`new_id`], or the same refusal as for one that
/// does not exist.
pub(super) fn id_of(text: &str) -> Finished<String> {
    Uuid::try_parse(text)
        .map(|id| id.simple().to_string())
        .map_err(|_| FilesRefusal::not_found())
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

/// What writing needs of a [`Service`], owned: a copy goes on after the call
/// that asked for it returned.
#[derive(Clone)]
pub(super) struct Filing {
    pub(super) limit: Duration,
    pub(super) store: Option<Arc<dyn StateStore>>,
    pub(super) audit: Option<Arc<dyn AuditLog>>,
    pub(super) part: Arc<FilesPart>,
}

impl Filing {
    /// `call` under the time limit of a write.
    pub(super) async fn timed<T>(
        &self,
        call: impl std::future::Future<Output = WriteResult<T>>,
    ) -> WriteResult<T> {
        tokio::time::timeout(self.limit * CALLS, call)
            .await
            .unwrap_or_else(|_| {
                Err(WriteError::Source(ProviderError::Timeout(
                    "the storage did not answer in time: look whether it was done before trying again"
                        .into(),
                )))
            })
    }

    /// Records how `action` on `service` ended, as `who` did it.
    pub(super) async fn record<T>(
        &self,
        who: &Who,
        action: &str,
        service: &str,
        done: &Finished<T>,
    ) {
        let outcome = match done {
            Ok(_) => AuditOutcome::Succeeded,
            Err(refusal) => match refusal.kind {
                FilesRefusalKind::Failed
                | FilesRefusalKind::StorageReadOnly
                | FilesRefusalKind::Full => AuditOutcome::Failed(refusal.message.clone()),
                _ => AuditOutcome::Refused(refusal.message.clone()),
            },
        };
        self.log(who.actor(), action, service, outcome).await;
    }

    async fn log(&self, actor: &str, action: &str, service: &str, outcome: AuditOutcome) {
        let Some(audit) = &self.audit else { return };
        let event = AuditEvent {
            at: time::rfc3339(time::now_unix()),
            actor: actor.to_string(),
            action: action.to_string(),
            target: service.to_string(),
            outcome,
            id: String::new(),
            via: None,
            reason: None,
            operation: None,
        };
        // The change was made: a log that cannot be written is said by the
        // log's own health, not by undoing it.
        if let Err(error) = audit.record(event).await {
            tracing::warn!(%error, action, service, "a change of files could not be audited");
        }
    }

    /// Makes the folder `path` and those above it that are not there.
    pub(super) async fn folders(&self, editor: &dyn FileEditor, path: &RelPath) -> WriteResult<()> {
        let mut at = RelPath::root();
        for name in path.components() {
            at = at.join(name).map_err(|_| {
                WriteError::Source(ProviderError::NotFound("no such folder".into()))
            })?;
            match self.timed(editor.make_folder(&at)).await {
                Ok(()) | Err(WriteError::Exists) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Makes the folder where what comes in is written.
    pub(super) async fn way_in(&self, editor: &dyn FileEditor) -> Finished<()> {
        self.folders(editor, &own(&[INCOMING])?)
            .await
            .map_err(refused)
    }

    /// Gives what is whole at `from` its place `to`; what a taken name does
    /// is `how`. Answers where it is, and the id in the trash of what was
    /// there before.
    pub(super) async fn land(
        &self,
        who: &Who,
        source: &FileSource,
        editor: &dyn FileEditor,
        from: &RelPath,
        to: RelPath,
        how: IfExists,
    ) -> Finished<(RelPath, Option<String>)> {
        match self.timed(editor.rename(from, &to)).await {
            Ok(()) => return Ok((to, None)),
            Err(WriteError::Exists) => {}
            Err(error) => return Err(refused(error)),
        }
        match how {
            IfExists::Refuse => Err(refused(WriteError::Exists)),
            IfExists::KeepBoth => {
                let (Some(name), Some(parent)) = (to.name(), to.parent()) else {
                    return Err(refused(WriteError::Exists));
                };
                for number in 2..=NUMBERS_MAX {
                    let free = parent
                        .join(&numbered(name, number))
                        .map_err(|why| invalid(why.to_string()))?;
                    match self.timed(editor.rename(from, &free)).await {
                        Ok(()) => return Ok((free, None)),
                        Err(WriteError::Exists) => {}
                        Err(error) => return Err(refused(error)),
                    }
                }
                Err(refused(WriteError::Exists))
            }
            IfExists::Replace => {
                let kept = self.throw(who, source, editor, &to).await?;
                match self.timed(editor.rename(from, &to)).await {
                    Ok(()) => Ok((to, Some(kept.id))),
                    Err(error) => {
                        // What was there goes back to its place.
                        if let Err(why) = self.bring_back(editor, &kept.id, &to).await {
                            tracing::warn!(error = %why.message, service = %source.service, "what was to be replaced stays in the trash");
                        }
                        Err(refused(error))
                    }
                }
            }
        }
    }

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
        let (shell, thing, written) = (
            own(&[TRASH, &id])?,
            own(&[TRASH, &id, THING])?,
            own(&[TRASH, &id, NOTE])?,
        );
        let to = own(&[TRASH, &id, THING, name])?;
        let put = async {
            self.folders(editor, &thing).await?;
            self.timed(editor.make_file(&written)).await?;
            self.timed(editor.write(&written, 0, bytes)).await?;
            self.timed(editor.rename(path, &to)).await
        }
        .await;
        if let Err(error) = put {
            // Only the note was made, when the storage said no. When it did
            // not say, the thing may be in there: then nothing is erased.
            let said_no = match &error {
                WriteError::Source(ProviderError::NotFound(_)) => true,
                WriteError::Source(_) => false,
                _ => true,
            };
            if said_no {
                let _ = editor.erase(&shell).await;
            }
            return Err(refused(error));
        }
        Ok(note.told(id, &source.service))
    }

    /// Takes the thing `id` of the trash back to `to`, whose name is free,
    /// and drops its note.
    async fn bring_back(&self, editor: &dyn FileEditor, id: &str, to: &RelPath) -> Finished<()> {
        let name = to.name().unwrap_or_default();
        self.timed(editor.rename(&own(&[TRASH, id, THING, name])?, to))
            .await
            .map_err(refused)?;
        self.drop_shell(editor, id).await;
        Ok(())
    }

    /// Removes the note and the empty folder of a thing that left the trash.
    async fn drop_shell(&self, editor: &dyn FileEditor, id: &str) {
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

    /// The ids in the folder `folder` of what paapeOS keeps: at most
    /// [`PAGE_MAX`] from `offset`, the oldest first, and how many there are.
    async fn ids(
        &self,
        library: &dyn FileLibrary,
        folder: &str,
        offset: usize,
        limit: usize,
    ) -> Result<(Vec<String>, usize), ProviderError> {
        let Ok(at) = own(&[folder]) else {
            return Ok((Vec::new(), 0));
        };
        match timed(self.limit, library.list(&at, offset, limit)).await {
            Ok(page) => {
                let ids = page.entries.into_iter().map(|entry| entry.name);
                Ok((ids.collect(), page.total))
            }
            // Nothing was kept there yet.
            Err(ProviderError::NotFound(_)) => Ok((Vec::new(), 0)),
            Err(error) => Err(error),
        }
    }
}

impl Service {
    pub(super) fn filing(&self) -> Filing {
        Filing {
            limit: self.limit,
            store: self.state_store.clone(),
            audit: self.audit_log.clone(),
            part: self.files_part.clone(),
        }
    }

    /// Whether any source is written by somebody; and, for a caller, whether
    /// they may do `right` anywhere.
    pub(crate) fn files_written(&self, asker: Option<(&Asker, Option<FileRight>)>) -> bool {
        self.providers.files.iter().any(|source| match asker {
            None => source.writing.is_some(),
            Some((asker, right)) => {
                let rights = rights_of(asker, source);
                right.map_or(!rights.is_empty(), |right| rights.contains(&right))
            }
        })
    }

    /// The caller's source `service`, who they are and what writes it, when
    /// they may do `right` to it.
    pub(super) fn writable(
        &self,
        asker: &Asker,
        service: &str,
        right: FileRight,
    ) -> Finished<(FileSource, Who, Arc<dyn FileEditor>)> {
        let source = self.file_source(asker, service)?;
        let who = Who::of(asker).ok_or_else(FilesRefusal::not_found)?;
        let read_only = |why: String| FilesRefusal::new(FilesRefusalKind::ReadOnly, why);
        let Some(writing) = source.writing.clone() else {
            return Err(read_only(format!(
                "{} is read only: nobody is in options.writers of this source",
                source.name
            )));
        };
        let (right_word, name) = (right.slug(), &source.name);
        if !writing.rights(&who.person, false).contains(&right) {
            return Err(read_only(format!(
                "you may not do this in {name}: options.writers of this source does not give {} \"{right_word}\"",
                who.person
            )));
        }
        if !rights_of(asker, &source).contains(&right) {
            return Err(read_only(format!(
                "a program of {} may not do this in {name}: options.agents of this source does not give it \"{right_word}\"",
                who.person
            )));
        }
        Ok((source, who, writing.editor))
    }

    /// What is at `path` of `source` after a write, told as it is now.
    pub(super) async fn placed(
        &self,
        source: &FileSource,
        path: &RelPath,
        replaced: Option<String>,
    ) -> Finished<Placed> {
        let entry = timed(self.limit, source.library.item(path))
            .await
            .map_err(|error| failed(&error))?;
        Ok(Placed {
            service: source.service.clone(),
            entry,
            replaced,
            left_out: 0,
        })
    }

    /// Makes the folder `path` in the caller's source, whose parent is there.
    ///
    /// # Errors
    ///
    /// `ReadOnly` when that is not theirs to do, `Exists` for a taken name,
    /// `StorageReadOnly` when the storage refuses; as
    /// [`Service::file_folder`] otherwise.
    pub async fn file_new_folder(
        &self,
        asker: &Asker,
        service: &str,
        path: &str,
    ) -> Finished<Placed> {
        let (source, who, editor) = self.writable(asker, service, FileRight::NewFolder)?;
        let filing = self.filing();
        let made = async {
            let path = path_of(path)?;
            check_new_name(path.name().unwrap_or_default()).map_err(invalid)?;
            filing
                .timed(editor.make_folder(&path))
                .await
                .map_err(refused)?;
            self.placed(&source, &path, None).await
        }
        .await;
        filing
            .record(&who, audited::NEW_FOLDER, &source.service, &made)
            .await;
        if let Ok(made) = &made {
            filing
                .remember(&who, service, &made.entry.path, RecentAct::Made)
                .await;
        }
        made
    }

    /// Gives what is at `path` of the caller's source another name in the
    /// same folder.
    ///
    /// # Errors
    ///
    /// As [`Service::file_new_folder`]; `Exists` only when `how` refuses.
    pub async fn file_rename(
        &self,
        asker: &Asker,
        service: &str,
        path: &str,
        name: &str,
        how: IfExists,
    ) -> Finished<Placed> {
        let (source, who, editor) = self.writable(asker, service, FileRight::Rename)?;
        let filing = self.filing();
        let done = async {
            let from = path_of(path)?;
            check_new_name(name).map_err(invalid)?;
            let (Some(old), Some(parent)) = (from.name(), from.parent()) else {
                return Err(invalid("the top folder of a source keeps its name"));
            };
            let to = parent.join(name).map_err(|why| invalid(why.to_string()))?;
            if to == from {
                return self.placed(&source, &from, None).await;
            }
            self.may_replace(asker, &source, how)?;
            if old.to_lowercase() == name.to_lowercase() {
                match filing.timed(editor.rename(&from, &to)).await {
                    Ok(()) => return self.placed(&source, &to, None).await,
                    Err(WriteError::Exists) => {}
                    Err(error) => return Err(refused(error)),
                }
                // On a storage that ignores case, the name is taken by the
                // thing itself, so it steps aside: into the trash, where it
                // is found again whatever happens now.
                let aside = filing.throw(&who, &source, &*editor, &from).await?;
                let thing = own(&[TRASH, &aside.id, THING, old])?;
                return match filing.land(&who, &source, &*editor, &thing, to, how).await {
                    Ok((at, replaced)) => {
                        filing.drop_shell(&*editor, &aside.id).await;
                        self.placed(&source, &at, replaced).await
                    }
                    Err(why) => {
                        filing.bring_back(&*editor, &aside.id, &from).await?;
                        Err(why)
                    }
                };
            }
            let (at, replaced) = filing.land(&who, &source, &*editor, &from, to, how).await?;
            self.placed(&source, &at, replaced).await
        }
        .await;
        filing
            .record(&who, audited::RENAME, &source.service, &done)
            .await;
        if let Ok(done) = &done {
            filing
                .remember(&who, service, &done.entry.path, RecentAct::Renamed)
                .await;
        }
        done
    }

    /// Replacing sends what is there to the trash, which is a right of its
    /// own.
    pub(super) fn may_replace(
        &self,
        asker: &Asker,
        source: &FileSource,
        how: IfExists,
    ) -> Finished<()> {
        if how == IfExists::Replace {
            self.writable(asker, &source.service, FileRight::Trash)?;
        }
        Ok(())
    }

    /// Moves what is at `path` of the caller's source into its folder
    /// `folder`. To another source, see [`Service::file_copy`].
    ///
    /// # Errors
    ///
    /// As [`Service::file_rename`].
    pub async fn file_move(
        &self,
        asker: &Asker,
        service: &str,
        path: &str,
        folder: &str,
        how: IfExists,
    ) -> Finished<Placed> {
        let (source, who, editor) = self.writable(asker, service, FileRight::Move)?;
        let filing = self.filing();
        let done = async {
            let from = path_of(path)?;
            let folder = path_of(folder)?;
            let Some(name) = from.name() else {
                return Err(invalid("the top folder of a source stays where it is"));
            };
            let to = folder.join(name).map_err(|why| invalid(why.to_string()))?;
            if to == from {
                return self.placed(&source, &from, None).await;
            }
            if holds(&from, &to) {
                return Err(invalid("a folder cannot go inside itself"));
            }
            if holds(&to, &from) && how == IfExists::Replace {
                return Err(invalid("a folder cannot be replaced by what is in it"));
            }
            self.may_replace(asker, &source, how)?;
            let (at, replaced) = filing.land(&who, &source, &*editor, &from, to, how).await?;
            self.placed(&source, &at, replaced).await
        }
        .await;
        filing
            .record(&who, audited::MOVE, &source.service, &done)
            .await;
        if let Ok(done) = &done {
            filing
                .remember(&who, service, &done.entry.path, RecentAct::Moved)
                .await;
        }
        done
    }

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
        let unavailable = |error: ProviderError| failed(&error);
        let (_, total) = filing
            .ids(library, TRASH, 0, 1)
            .await
            .map_err(unavailable)?;
        // The ids sort by when they were made: the last page is the newest.
        let end = total.saturating_sub(offset);
        let start = end.saturating_sub(limit);
        let mut ids = if end == 0 {
            Vec::new()
        } else {
            filing
                .ids(library, TRASH, start, end - start)
                .await
                .map_err(unavailable)?
                .0
        };
        ids.reverse();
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
            let thing = own(&[TRASH, &id, THING, name])?;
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
            let outcome = match expired {
                Ok(0) => None,
                Ok(_) => Some(AuditOutcome::Succeeded),
                // A storage that is off now is asked again at the next turn.
                Err(why) => {
                    tracing::warn!(service = %source.service, error = %why.message, "the trash of a source could not be emptied of what is past its days");
                    (why.kind != FilesRefusalKind::Failed)
                        .then_some(AuditOutcome::Failed(why.message))
                }
            };
            if let Some(outcome) = outcome {
                filing
                    .log(ITSELF, audited::EXPIRE, &source.service, outcome)
                    .await;
            }
            filing.drop_half(source, editor, now).await;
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
            None => self.every_id(source, TRASH).await?,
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

    /// Every id in a folder of what paapeOS keeps in `source`.
    async fn every_id(&self, source: &FileSource, folder: &str) -> Finished<Vec<String>> {
        let mut ids = Vec::new();
        loop {
            let (page, total) = self
                .ids(&*source.library, folder, ids.len(), PAGE_MAX)
                .await
                .map_err(|error| failed(&error))?;
            let ended = page.is_empty();
            ids.extend(page);
            if ended || ids.len() >= total {
                return Ok(ids);
            }
        }
    }

    /// Erases what came in to `source` and was left half way: an upload
    /// whose days ended, and what no upload knows of and is as old.
    async fn drop_half(&self, source: &FileSource, editor: &dyn FileEditor, now: u64) {
        let Ok(waited) = self.end_old_uploads(&source.service, now).await else {
            return;
        };
        let Ok(ids) = self.every_id(source, INCOMING).await else {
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

/// Whether `inner` is `outer` or in it.
fn holds(outer: &RelPath, inner: &RelPath) -> bool {
    let mut names = inner.components();
    outer.components().all(|name| names.next() == Some(name))
}

#[cfg(test)]
mod tests;
