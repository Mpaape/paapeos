//! Copying a file or a folder, within a source or to another, and moving to
//! another source (ADR 93). It goes on after the call that asked for it
//! returned, says how far it got, and can be stopped. The copy is written
//! under a name of paapeOS's own and gets its place only once whole; a move
//! sends the original to the trash only after that.

use super::write::{audited, incoming, invalid, new_id, refused, Filing, Finished, Who};
use super::{failed, path_of, timed, Place};
use crate::Service;
use paapeos_core::files::{
    CopyProgress, Entry, FileEditor, FileRight, FileSource, FilesRefusal, FilesRefusalKind,
    IfExists, Placed, RecentAct, RelPath, WriteError, CHUNK_MAX, COPY_ENTRIES, PAGE_MAX, PIECE_MAX,
};
use paapeos_core::model::time;
use paapeos_core::people::Asker;
use paapeos_core::ports::ProviderError;
use serde::Deserialize;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// What to copy or move, and where to.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopyOrder {
    /// The id of the source it is in.
    pub source: String,
    /// What to copy: a file, or a folder with all it holds.
    pub path: String,
    /// The id of the source it goes to; the same one when left out.
    #[serde(default)]
    pub to_source: Option<String>,
    /// The folder it goes into; the top one when empty.
    #[serde(default)]
    pub folder: String,
    /// What to do when the name is taken.
    #[serde(default)]
    pub if_exists: IfExists,
}

/// The copies that go on, by operation: whose each is, and what stops it.
#[derive(Debug, Default)]
pub(super) struct Copies(Mutex<HashMap<String, (String, Arc<AtomicBool>)>>);

impl Copies {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, (String, Arc<AtomicBool>)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A copy that was allowed and not begun.
pub(crate) struct Copy {
    filing: Filing,
    who: Who,
    from: FileSource,
    path: RelPath,
    entry: Entry,
    to: FileSource,
    editor: Arc<dyn FileEditor>,
    target: RelPath,
    how: IfExists,
    /// What changes the source it leaves, when it is a move.
    leaves: Option<Arc<dyn FileEditor>>,
    stop: Arc<AtomicBool>,
    _place: Place,
}

/// What a folder holds, from its top down: every folder before what is in
/// it.
struct Plan {
    entries: Vec<Entry>,
    left_out: usize,
}

impl Service {
    /// Checks that the caller may copy what `order` names, and where to;
    /// with `leaves`, move it there from another source.
    ///
    /// # Errors
    ///
    /// As [`Service::file_rename`], and `TooMany` while as many are written
    /// as may be.
    pub(crate) async fn file_copy(
        &self,
        asker: &Asker,
        order: &CopyOrder,
        leaves: bool,
    ) -> Finished<Copy> {
        let from = self.file_source(asker, &order.source)?;
        let to = order.to_source.as_deref().unwrap_or(&order.source);
        let (to, who, editor) = self.writable(asker, to, FileRight::Copy)?;
        self.may_replace(asker, &to, order.if_exists)?;
        let leaves = if leaves {
            self.writable(asker, &from.service, FileRight::Move)?;
            let (_, _, editor) = self.writable(asker, &from.service, FileRight::Trash)?;
            Some(editor)
        } else {
            None
        };
        let path = path_of(&order.path)?;
        let folder = path_of(&order.folder)?;
        let name = path
            .name()
            .ok_or_else(|| invalid("the top folder of a source is not copied as a whole"))?;
        let target = folder.join(name).map_err(|why| invalid(why.to_string()))?;
        let entry = timed(self.limit, from.library.item(&path))
            .await
            .map_err(|error| failed(&error))?;
        if !timed(self.limit, to.library.item(&folder))
            .await
            .map_err(|error| failed(&error))?
            .is_folder()
        {
            return Err(FilesRefusal::not_found());
        }
        if order.if_exists == IfExists::Refuse {
            // Before anything is copied; decided again when it is whole.
            match timed(self.limit, to.library.item(&target)).await {
                Err(ProviderError::NotFound(_)) => {}
                Ok(_) => return Err(refused(WriteError::Exists)),
                Err(error) => return Err(failed(&error)),
            }
        }
        Ok(Copy {
            filing: self.filing(),
            _place: self.files_part.writes.take(&who.person)?,
            who,
            from,
            path,
            entry,
            to,
            editor,
            target,
            how: order.if_exists,
            leaves,
            stop: Arc::default(),
        })
    }

    /// Stops the copy the caller started as `operation`: what it wrote is
    /// dropped, and the original stays.
    ///
    /// # Errors
    ///
    /// `NotFound` when no copy of theirs goes on under that id.
    pub(crate) fn file_copy_stop(&self, asker: &Asker, operation: &str) -> Finished<()> {
        let who = Who::of(asker).ok_or_else(FilesRefusal::not_found)?;
        match self.files_part.copies.lock().get(operation) {
            Some((owner, stop)) if *owner == who.key => {
                stop.store(true, Ordering::Relaxed);
                Ok(())
            }
            _ => Err(FilesRefusal::new(
                FilesRefusalKind::NotFound,
                "no copy of yours goes on under this operation",
            )),
        }
    }
}

impl Copy {
    /// Lets the caller stop it as `operation` while it goes on.
    pub(crate) fn known_as(&self, operation: &str) {
        self.filing.part.copies.lock().insert(
            operation.to_string(),
            (self.who.key.clone(), self.stop.clone()),
        );
    }

    /// Copies, telling `told` how far it got after each piece, and records
    /// how it ended.
    pub(crate) async fn run(
        self,
        operation: Option<&str>,
        told: impl Fn(CopyProgress) + Send + Sync,
    ) -> Finished<Placed> {
        let moves = self.leaves.is_some();
        let done = self.carry(&told).await;
        if let Some(operation) = operation {
            self.filing.part.copies.lock().remove(operation);
        }
        let (action, act) = if moves {
            (audited::MOVE, RecentAct::Moved)
        } else {
            (audited::COPY, RecentAct::Copied)
        };
        let target = if self.from.service == self.to.service {
            self.to.service.clone()
        } else {
            format!("{} to {}", self.from.service, self.to.service)
        };
        self.filing.record(&self.who, action, &target, &done).await;
        if let Ok(done) = &done {
            self.filing
                .remember(&self.who, &self.to.service, &done.entry.path, act)
                .await;
        }
        done
    }

    async fn carry(&self, told: &(impl Fn(CopyProgress) + Send + Sync)) -> Finished<Placed> {
        let plan = self.plan().await?;
        if self.leaves.is_some() && plan.left_out > 0 {
            return Err(invalid(format!(
                "{} entries of the folder cannot be read here, so it is not moved whole: move it on the storage itself",
                plan.left_out
            )));
        }
        self.filing.way_in(&*self.editor).await?;
        let staged = incoming(&new_id())?;
        let landed = async {
            self.write(&plan, &staged, told).await?;
            self.filing
                .land(
                    &self.who,
                    &self.to,
                    &*self.editor,
                    &staged,
                    self.target.clone(),
                    self.how,
                )
                .await
        }
        .await;
        let (at, replaced) = match landed {
            Ok(landed) => landed,
            Err(why) => {
                // A copy of ours, whatever is in it: the original stays.
                if let Err(error) = self.editor.erase(&staged).await {
                    tracing::warn!(%error, service = %self.to.service, "part of a copy that stopped stays until its days end");
                }
                return Err(why);
            }
        };
        if let Some(editor) = &self.leaves {
            self.filing
                .throw(&self.who, &self.from, &**editor, &self.path)
                .await
                .map_err(|why| {
                    FilesRefusal::new(
                        why.kind,
                        format!(
                            "it was copied, and the original stays where it was: {}",
                            why.message
                        ),
                    )
                })?;
        }
        let entry = timed(self.filing.limit, self.to.library.item(&at))
            .await
            .map_err(|error| failed(&error))?;
        Ok(Placed {
            service: self.to.service.clone(),
            entry,
            replaced,
            left_out: plan.left_out,
        })
    }

    /// Everything there is to copy, bounded.
    async fn plan(&self) -> Finished<Plan> {
        let mut plan = Plan {
            entries: vec![self.entry.clone()],
            left_out: 0,
        };
        let mut folders: VecDeque<RelPath> = self
            .entry
            .is_folder()
            .then(|| self.path.clone())
            .into_iter()
            .collect();
        while let Some(folder) = folders.pop_front() {
            let mut offset = 0;
            loop {
                self.go_on()?;
                let page = timed(
                    self.filing.limit,
                    self.from.library.list(&folder, offset, PAGE_MAX),
                )
                .await
                .map_err(|error| failed(&error))?;
                if page.truncated {
                    return Err(invalid(
                        "a folder in it holds more entries than are read here, so it is not copied in part: copy it on the storage itself",
                    ));
                }
                if offset == 0 {
                    plan.left_out += page.left_out;
                }
                offset += page.entries.len();
                let ended = page.entries.is_empty() || offset >= page.total;
                for entry in page.entries {
                    if entry.is_folder() {
                        folders.push_back(entry.path.clone());
                    }
                    plan.entries.push(entry);
                }
                if plan.entries.len() > COPY_ENTRIES {
                    return Err(invalid(format!(
                        "it holds more than {COPY_ENTRIES} entries: copy it a folder at a time"
                    )));
                }
                if ended {
                    break;
                }
            }
        }
        Ok(plan)
    }

    /// An error once somebody stopped it.
    fn go_on(&self) -> Finished<()> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(FilesRefusal::new(
                FilesRefusalKind::Failed,
                "it was stopped: nothing was copied, and the original stays",
            ));
        }
        Ok(())
    }

    async fn write(
        &self,
        plan: &Plan,
        staged: &RelPath,
        told: &(impl Fn(CopyProgress) + Send + Sync),
    ) -> Finished<()> {
        let files = plan.entries.iter().filter(|entry| !entry.is_folder());
        let mut progress = CopyProgress {
            files: files.clone().count() as u64,
            bytes: files.filter_map(|entry| entry.size).sum(),
            ..CopyProgress::default()
        };
        told(progress);
        let above = self.path.depth();
        for entry in &plan.entries {
            let to = entry
                .path
                .components()
                .skip(above)
                .try_fold(staged.clone(), |to, name| to.join(name))
                .map_err(|why| invalid(why.to_string()))?;
            if entry.is_folder() {
                self.go_on()?;
                self.filing
                    .timed(self.editor.make_folder(&to))
                    .await
                    .map_err(refused)?;
            } else {
                self.write_file(entry, &to, &mut progress, told).await?;
                progress.files_done += 1;
                told(progress);
            }
        }
        Ok(())
    }

    async fn write_file(
        &self,
        entry: &Entry,
        to: &RelPath,
        progress: &mut CopyProgress,
        told: &(impl Fn(CopyProgress) + Send + Sync),
    ) -> Finished<()> {
        let filing = &self.filing;
        let size = entry.size.unwrap_or(0);
        filing
            .timed(self.editor.make_file(to))
            .await
            .map_err(refused)?;
        let mut offset = 0;
        while offset < size {
            self.go_on()?;
            let length = (size - offset).min(PIECE_MAX as u64);
            if self.from.service == self.to.service {
                filing
                    .timed(self.editor.copy(&entry.path, to, offset, length))
                    .await
                    .map_err(refused)?;
            } else {
                let piece = self.read(entry, offset, length).await?;
                filing
                    .timed(self.editor.write(to, offset, piece))
                    .await
                    .map_err(refused)?;
            }
            offset += length;
            progress.bytes_done += length;
            told(*progress);
        }
        // What was copied is one file, not two halves of two.
        let now = timed(filing.limit, self.from.library.item(&entry.path))
            .await
            .map_err(|error| failed(&error))?;
        if now.size != entry.size || now.modified != entry.modified {
            return Err(changed());
        }
        let modified = entry.modified.as_deref().and_then(time::unix);
        filing
            .timed(self.editor.seal(to, modified))
            .await
            .map_err(refused)
    }

    /// `length` bytes of a file from `offset`, all of them.
    async fn read(&self, entry: &Entry, offset: u64, length: u64) -> Finished<Vec<u8>> {
        let length = usize::try_from(length).unwrap_or(PIECE_MAX);
        let mut piece = Vec::with_capacity(length);
        while piece.len() < length {
            let chunk = timed(
                self.filing.limit,
                self.from.library.read(
                    &entry.path,
                    offset + piece.len() as u64,
                    (length - piece.len()).min(CHUNK_MAX),
                ),
            )
            .await
            .map_err(|error| failed(&error))?;
            if chunk.bytes.is_empty() {
                return Err(changed());
            }
            piece.extend(chunk.bytes);
        }
        Ok(piece)
    }
}

fn changed() -> FilesRefusal {
    FilesRefusal::new(
        FilesRefusalKind::Failed,
        "a file changed while it was copied, so nothing was: try again",
    )
}
