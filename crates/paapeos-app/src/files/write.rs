//! Changing a source of files (ADR 93): folders and names, and what every
//! change goes through.
//!
//! Who may do what is decided here, from what the operator wrote for the
//! source and the person ([`rights_of`]); a program needs it written for it
//! too. A name that is taken is never replaced in silence.

use super::trash::thing_of;
use super::{failed, path_of, timed, FilesPart};
use crate::Service;
use paapeos_core::files::{
    check_new_name, numbered, FileEditor, FileRight, FileSource, FilesRefusal, FilesRefusalKind,
    IfExists, Placed, RecentAct, RelPath, WriteError, WriteResult, NUMBERS_MAX, OWN_FOLDER,
};
use paapeos_core::model::{time, AuditEvent, AuditOutcome};
use paapeos_core::people::{Asker, Own};
use paapeos_core::ports::{AuditLog, ProviderError, StateStore};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// Where what comes in is written until it is whole, in [`OWN_FOLDER`].
pub(super) const INCOMING: &str = "incoming";
/// The calls a write makes, each of which has the time limit of one read.
const CALLS: u32 = 4;
/// What is kept so that a full storage can still be emptied, in
/// [`OWN_FOLDER`]: throwing away writes a note, which needs a little room.
const SPARE: &str = "spare";
/// How large it is, in bytes: the notes of some things thrown away.
const SPARE_BYTES: usize = 256 * 1024;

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
    pub(super) fn actor(&self) -> &str {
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
pub(super) fn own(names: &[&str]) -> Finished<RelPath> {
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

    pub(super) async fn log(
        &self,
        actor: &str,
        action: &str,
        service: &str,
        outcome: AuditOutcome,
    ) {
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
    pub(super) async fn way_in(
        &self,
        source: &FileSource,
        editor: &dyn FileEditor,
    ) -> Finished<()> {
        self.folders(editor, &own(&[INCOMING])?)
            .await
            .map_err(refused)?;
        self.keep_spare(source, editor).await;
        Ok(())
    }

    /// Sees that the source holds its [`SPARE`]. Without room for one, or
    /// the right to write it, there is none.
    pub(super) async fn keep_spare(&self, source: &FileSource, editor: &dyn FileEditor) {
        let (Ok(own_folder), Ok(spare)) = (own(&[]), own(&[SPARE])) else {
            return;
        };
        let there = match timed(self.limit, source.library.item(&spare)).await {
            Ok(entry) => entry.size,
            Err(ProviderError::NotFound(_)) => None,
            Err(_) => return,
        };
        if there == Some(SPARE_BYTES as u64) {
            return;
        }
        let made = async {
            if there.is_some() {
                editor.erase(&spare).await?;
            }
            self.folders(editor, &own_folder).await?;
            self.timed(editor.make_file(&spare)).await?;
            // Nothing a storage could make smaller, or it would hold no room.
            let bytes = (0..SPARE_BYTES / 16).flat_map(|_| Uuid::new_v4().into_bytes());
            self.timed(editor.write(&spare, 0, bytes.collect())).await
        }
        .await;
        if made.is_err() {
            let _ = editor.erase(&spare).await;
        }
    }

    /// Gives up the [`SPARE`] of a full storage: whether there is room now.
    pub(super) async fn use_spare(&self, source: &FileSource, editor: &dyn FileEditor) -> bool {
        let Ok(spare) = own(&[SPARE]) else {
            return false;
        };
        let there = timed(self.limit, source.library.item(&spare)).await;
        there.is_ok() && editor.erase(&spare).await.is_ok()
    }

    /// Renames `from` to `to`. When the answer was lost, looks whether it
    /// was done: what was moved is not told as having failed.
    pub(super) async fn rename(
        &self,
        source: &FileSource,
        editor: &dyn FileEditor,
        from: &RelPath,
        to: &RelPath,
    ) -> WriteResult<()> {
        let done = self.timed(editor.rename(from, to)).await;
        match &done {
            Err(WriteError::Source(ProviderError::NotFound(_))) => done,
            Err(WriteError::Source(_)) if self.moved(source, from, to).await == Some(true) => {
                Ok(())
            }
            _ => done,
        }
    }

    /// Whether what was at `from` is at `to` now; `None` when the storage
    /// does not say.
    pub(super) async fn moved(
        &self,
        source: &FileSource,
        from: &RelPath,
        to: &RelPath,
    ) -> Option<bool> {
        let there = |path: &RelPath| {
            let (library, path) = (source.library.clone(), path.clone());
            async move {
                match timed(self.limit, library.item(&path)).await {
                    Ok(_) => Some(true),
                    Err(ProviderError::NotFound(_)) => Some(false),
                    Err(_) => None,
                }
            }
        };
        match (there(from).await?, there(to).await?) {
            (false, true) => Some(true),
            (true, false) => Some(false),
            // Something new may have the old name, or both are gone.
            _ => None,
        }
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
        self.land_beside(who, source, editor, from, to, how, None)
            .await
    }

    /// [`Filing::land`], of a copy of `original`, which is in another source.
    /// Two sources may show the same folder of a storage: what is replaced
    /// is then the original itself, and nothing is done.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn land_beside(
        &self,
        who: &Who,
        source: &FileSource,
        editor: &dyn FileEditor,
        from: &RelPath,
        to: RelPath,
        how: IfExists,
        original: Option<(&FileSource, &RelPath)>,
    ) -> Finished<(RelPath, Option<String>)> {
        match self.rename(source, editor, from, &to).await {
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
                    match self.rename(source, editor, from, &free).await {
                        Ok(()) => return Ok((free, None)),
                        Err(WriteError::Exists) => {}
                        Err(error) => return Err(refused(error)),
                    }
                }
                Err(refused(WriteError::Exists))
            }
            IfExists::Replace => {
                let kept = self.throw(who, source, editor, &to).await?;
                let itself = match original {
                    Some((of, path)) => matches!(
                        timed(self.limit, of.library.item(path)).await,
                        Err(ProviderError::NotFound(_))
                    ),
                    None => false,
                };
                let why = if itself {
                    invalid("it is there already: both are the same folder of the storage")
                } else {
                    match self.rename(source, editor, from, &to).await {
                        Ok(()) => return Ok((to, Some(kept.id))),
                        Err(error) => refused(error),
                    }
                };
                // What was there goes back to its place.
                if let Err(why) = self.bring_back(source, editor, &kept.id, &to).await {
                    tracing::warn!(error = %why.message, service = %source.service, "what was to be replaced stays in the trash");
                }
                Err(why)
            }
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
                match filing.rename(&source, &*editor, &from, &to).await {
                    Ok(()) => return self.placed(&source, &to, None).await,
                    Err(WriteError::Exists) => {}
                    Err(error) => return Err(refused(error)),
                }
                // On a storage that ignores case, the name is taken by the
                // thing itself, so it steps aside: into the trash, where it
                // is found again whatever happens now.
                let aside = filing.throw(&who, &source, &*editor, &from).await?;
                let thing = thing_of(&aside.id, old)?;
                return match filing.land(&who, &source, &*editor, &thing, to, how).await {
                    Ok((at, replaced)) => {
                        filing.drop_shell(&*editor, &aside.id).await;
                        self.placed(&source, &at, replaced).await
                    }
                    Err(why) => {
                        filing
                            .bring_back(&source, &*editor, &aside.id, &from)
                            .await?;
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
    /// `folder`. To another source, it is a copy and then the trash.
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
}

/// Whether `inner` is `outer` or in it.
fn holds(outer: &RelPath, inner: &RelPath) -> bool {
    let mut names = inner.components();
    outer.components().all(|name| names.next() == Some(name))
}

#[cfg(test)]
mod tests;
