//! Sending a file in parts (ADR 93). The parts are written in order under a
//! name of paapeOS's own; how far they got is kept in the server's state, so
//! an upload goes on after the connection, the device or the server
//! stopped. The file has its name only once all of it is there.

use super::write::{audited, id_of, incoming, invalid, new_id, refused, Filing, Finished, Who};
use super::{failed, path_of, timed, FilesPart};
use crate::Service;
use paapeos_core::files::{
    check_new_name, FileEditor, FileRight, FileSource, FilesRefusal, FilesRefusalKind, IfExists,
    Placed, RecentAct, RelPath, Upload, Uploads, WriteError, PART_MAX, PIECE_MAX,
    UPLOADS_PER_PERSON, UPLOAD_DAYS, UPLOAD_MAX,
};
use paapeos_core::model::time;
use paapeos_core::people::Asker;
use paapeos_core::ports::{Pieces, ProviderError, StateStore};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

/// Where the uploads are, by id.
const UPLOADS: &str = "files/uploads/";

/// An upload as it is kept.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Sent {
    service: String,
    /// The key of whose it is.
    owner: String,
    path: RelPath,
    size: u64,
    /// When the file last changed where it comes from.
    modified: Option<u64>,
    how: IfExists,
    received: u64,
    /// When a part last came, in seconds since 1970.
    touched: u64,
}

impl Sent {
    fn until(&self) -> u64 {
        self.touched.saturating_add(UPLOAD_DAYS * 24 * 3600)
    }

    fn told(&self, id: &str) -> Upload {
        Upload {
            id: id.to_string(),
            service: self.service.clone(),
            path: self.path.clone(),
            size: self.size,
            received: self.received,
            modified: self.modified.map(time::rfc3339),
            part_max: PART_MAX,
            until: time::rfc3339(self.until()),
        }
    }
}

/// What a person says of a file before they send it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Announced {
    /// The id of the source.
    pub source: String,
    /// Where the file will be; its folder is there already.
    pub path: String,
    /// How many bytes it has.
    pub size: u64,
    /// When it last changed (RFC 3339), kept when given.
    #[serde(default)]
    pub modified: Option<String>,
    /// What to do when the name is taken.
    #[serde(default)]
    pub if_exists: IfExists,
}

/// The one part of an upload that is being written.
struct Turn {
    part: Arc<FilesPart>,
    id: String,
}

impl Turn {
    fn take(part: &Arc<FilesPart>, id: &str) -> Finished<Turn> {
        let mut busy = part.uploading.lock().unwrap_or_else(|e| e.into_inner());
        if !busy.insert(id.to_string()) {
            return Err(FilesRefusal::new(
                FilesRefusalKind::OutOfStep,
                "a part of this upload is being written now; ask how far it got, then go on",
            ));
        }
        Ok(Turn {
            part: part.clone(),
            id: id.to_string(),
        })
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.part
            .uploading
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
    }
}

impl Filing {
    fn uploads(&self) -> Finished<&dyn StateStore> {
        self.store.as_deref().ok_or_else(|| {
            FilesRefusal::new(
                FilesRefusalKind::Failed,
                "this server keeps no state, which uploads need",
            )
        })
    }

    async fn sent(&self, id: &str) -> Finished<Option<Sent>> {
        let bytes = self
            .uploads()?
            .get(&format!("{UPLOADS}{id}"))
            .await
            .map_err(|error| failed(&error))?;
        Ok(bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok()))
    }

    async fn keep(&self, id: &str, sent: &Sent) -> Finished<()> {
        let bytes = serde_json::to_vec(sent)
            .map_err(|error| FilesRefusal::new(FilesRefusalKind::Failed, error.to_string()))?;
        self.uploads()?
            .put(&format!("{UPLOADS}{id}"), bytes)
            .await
            .map_err(|error| failed(&error))
    }

    async fn forget(&self, id: &str) -> Finished<()> {
        self.uploads()?
            .delete(&format!("{UPLOADS}{id}"))
            .await
            .map_err(|error| failed(&error))
    }

    /// Every upload that did not end, the oldest first.
    async fn waiting(&self) -> Finished<Vec<(String, Sent)>> {
        let keys = self
            .uploads()?
            .keys(UPLOADS)
            .await
            .map_err(|error| failed(&error))?;
        let mut waiting = Vec::new();
        for key in keys {
            let Some(id) = key.strip_prefix(UPLOADS) else {
                continue;
            };
            if let Some(sent) = self.sent(id).await? {
                waiting.push((id.to_string(), sent));
            }
        }
        Ok(waiting)
    }

    /// Forgets the uploads to `service` whose days ended; answers the ids of
    /// the others.
    pub(super) async fn end_old_uploads(
        &self,
        service: &str,
        now: u64,
    ) -> Finished<HashSet<String>> {
        let mut waited = HashSet::new();
        if self.store.is_none() {
            return Ok(waited);
        }
        for (id, sent) in self.waiting().await? {
            if sent.service != service {
                continue;
            }
            if sent.until() < now {
                self.forget(&id).await?;
            } else {
                waited.insert(id);
            }
        }
        Ok(waited)
    }
}

/// Whether the file of `sent` is under its name: one of its size, from the
/// time it was sent with.
async fn ended_already(limit: Duration, source: &FileSource, sent: &Sent) -> Finished<bool> {
    match timed(limit, source.library.item(&sent.path)).await {
        Ok(entry) => {
            let modified = entry.modified.as_deref().and_then(time::unix);
            Ok(entry.size == Some(sent.size) && modified.is_some() && modified == sent.modified)
        }
        Err(ProviderError::NotFound(_)) => Ok(false),
        Err(error) => Err(failed(&error)),
    }
}

/// Writes what `from` gives after `sent.received`, a piece at a time,
/// keeping how far it got after each.
async fn receive(
    filing: &Filing,
    editor: &dyn FileEditor,
    id: &str,
    sent: &mut Sent,
    from: &mut dyn Pieces,
) -> Finished<()> {
    let to = incoming(id)?;
    let mut held: Vec<u8> = Vec::new();
    let mut part = 0usize;
    let mut ended = None;
    while ended.is_none() {
        match from.next().await {
            Ok(Some(piece)) => {
                part += piece.len();
                if part > PART_MAX {
                    ended = Some(Err(invalid(format!(
                        "a part has at most {PART_MAX} bytes: send the rest in another"
                    ))));
                } else if sent.received + (held.len() + piece.len()) as u64 > sent.size {
                    ended = Some(Err(invalid("the file is longer than the upload announced")));
                } else {
                    held.extend(piece);
                }
            }
            Ok(None) => ended = Some(Ok(())),
            Err(_) => {
                ended = Some(Err(FilesRefusal::new(
                    FilesRefusalKind::OutOfStep,
                    "the part ended early: ask how far the upload got, then go on",
                )));
            }
        }
        // What came before the part went wrong is good, and is kept.
        while held.len() >= PIECE_MAX || (ended.is_some() && !held.is_empty()) {
            let rest = held.split_off(held.len().min(PIECE_MAX));
            let piece = std::mem::replace(&mut held, rest);
            let length = piece.len() as u64;
            filing
                .timed(editor.write(&to, sent.received, piece))
                .await
                .map_err(refused)?;
            sent.received += length;
            sent.touched = time::now_unix();
            filing.keep(id, sent).await?;
        }
    }
    ended.unwrap_or(Ok(()))
}

impl Service {
    /// The caller's upload `id` to their source `service`, theirs alone.
    async fn upload_of(&self, who: &Who, service: &str, id: &str) -> Finished<(String, Sent)> {
        let id = id_of(id)?;
        let sent = self.filing().sent(&id).await?;
        sent.filter(|sent| sent.owner == who.key && sent.service == service)
            .map(|sent| (id, sent))
            .ok_or_else(|| {
                FilesRefusal::new(
                    FilesRefusalKind::NotFound,
                    "no such upload of yours: it ended, or waited too long",
                )
            })
    }

    /// Begins an upload: the file has `announced.size` bytes and will be at
    /// `announced.path`, whose folder is there. Nothing is under that name
    /// until the upload is finished.
    ///
    /// # Errors
    ///
    /// `ReadOnly` when sending is not theirs to do there, `Exists` when the
    /// name is taken and nothing else was asked for; as
    /// [`Service::file_folder`] otherwise.
    pub async fn file_upload_open(&self, asker: &Asker, announced: &Announced) -> Finished<Upload> {
        let (source, who, editor) = self.writable(asker, &announced.source, FileRight::Upload)?;
        self.may_replace(asker, &source, announced.if_exists)?;
        let path = path_of(&announced.path)?;
        check_new_name(path.name().unwrap_or_default()).map_err(invalid)?;
        if announced.size > UPLOAD_MAX {
            return Err(invalid(format!("a file has at most {UPLOAD_MAX} bytes")));
        }
        let modified =
            match &announced.modified {
                Some(text) => Some(time::unix(text).ok_or_else(|| {
                    invalid("modified is not a time such as 2027-01-01T00:00:00Z")
                })?),
                None => None,
            };
        let folder = path.parent().unwrap_or_default();
        if !timed(self.limit, source.library.item(&folder))
            .await
            .map_err(|error| failed(&error))?
            .is_folder()
        {
            return Err(FilesRefusal::not_found());
        }
        if announced.if_exists == IfExists::Refuse {
            match timed(self.limit, source.library.item(&path)).await {
                Err(ProviderError::NotFound(_)) => {}
                Ok(_) => return Err(refused(WriteError::Exists)),
                Err(error) => return Err(failed(&error)),
            }
        }
        let filing = self.filing();
        let waiting = filing.waiting().await?;
        let theirs = waiting.iter().filter(|(_, sent)| sent.owner == who.key);
        if theirs.count() >= UPLOADS_PER_PERSON {
            return Err(FilesRefusal::new(
                FilesRefusalKind::TooMany,
                "too many uploads are waiting: finish or cancel some first",
            ));
        }
        let id = new_id();
        filing.way_in(&source, &*editor).await?;
        filing
            .timed(editor.make_file(&incoming(&id)?))
            .await
            .map_err(refused)?;
        let sent = Sent {
            service: source.service,
            owner: who.key,
            path,
            size: announced.size,
            modified,
            how: announced.if_exists,
            received: 0,
            touched: time::now_unix(),
        };
        filing.keep(&id, &sent).await?;
        Ok(sent.told(&id))
    }

    /// Writes the part of the upload `id` that starts at `offset`, at most
    /// [`PART_MAX`] bytes: the offset is where the last part ended. Answers
    /// how far the upload got.
    ///
    /// # Errors
    ///
    /// `OutOfStep` for another offset, a part that ended early (what came of
    /// it is kept) or another part being written: ask
    /// [`Service::file_upload`] where to go on. `Full` when there is no room:
    /// the upload is dropped with what came of it.
    pub async fn file_upload_part(
        &self,
        asker: &Asker,
        service: &str,
        id: &str,
        offset: u64,
        from: &mut dyn Pieces,
    ) -> Finished<Upload> {
        let (source, who, editor) = self.writable(asker, service, FileRight::Upload)?;
        let _turn = Turn::take(&self.files_part, &id_of(id)?)?;
        let (id, mut sent) = self.upload_of(&who, &source.service, id).await?;
        if offset != sent.received {
            return Err(FilesRefusal::new(
                FilesRefusalKind::OutOfStep,
                format!("the next part starts at {}", sent.received),
            ));
        }
        let _place = self.files_part.writes.take(&who.person)?;
        let filing = self.filing();
        match receive(&filing, &*editor, &id, &mut sent, from).await {
            // What came of it is what keeps others from writing: it goes.
            Err(why) if why.kind == FilesRefusalKind::Full => {
                if let Ok(()) = editor.erase(&incoming(&id)?).await {
                    filing.forget(&id).await?;
                }
                Err(why)
            }
            Err(why) => Err(why),
            Ok(()) => Ok(sent.told(&id)),
        }
    }

    /// How far the caller's upload `id` got.
    ///
    /// # Errors
    ///
    /// `NotFound` for one that is not theirs, ended or waited too long.
    pub async fn file_upload(&self, asker: &Asker, service: &str, id: &str) -> Finished<Upload> {
        let source = self.file_source(asker, service)?;
        let who = Who::of(asker).ok_or_else(FilesRefusal::not_found)?;
        let (id, sent) = self.upload_of(&who, &source.service, id).await?;
        Ok(sent.told(&id))
    }

    /// The caller's uploads to a source that did not end, the oldest first.
    ///
    /// # Errors
    ///
    /// As [`Service::file_folder`].
    pub async fn file_uploads(&self, asker: &Asker, service: &str) -> Finished<Uploads> {
        let source = self.file_source(asker, service)?;
        let who = Who::of(asker).ok_or_else(FilesRefusal::not_found)?;
        let waiting = self.filing().waiting().await?;
        Ok(Uploads {
            uploads: waiting
                .into_iter()
                .filter(|(_, sent)| sent.owner == who.key && sent.service == source.service)
                .map(|(id, sent)| sent.told(&id))
                .collect(),
        })
    }

    /// Ends the upload `id`: all of it is there, and it gets its name.
    /// `how` says again what a taken name does; what was said at the start
    /// when `None`.
    ///
    /// # Errors
    ///
    /// `OutOfStep` when parts are missing; `Exists` when the name was taken
    /// meanwhile: the upload is kept, to be ended another way.
    pub async fn file_upload_finish(
        &self,
        asker: &Asker,
        service: &str,
        id: &str,
        how: Option<IfExists>,
    ) -> Finished<Placed> {
        let (source, who, editor) = self.writable(asker, service, FileRight::Upload)?;
        let filing = self.filing();
        let done = async {
            let _turn = Turn::take(&self.files_part, &id_of(id)?)?;
            let (id, sent) = self.upload_of(&who, &source.service, id).await?;
            if sent.received != sent.size {
                return Err(FilesRefusal::new(
                    FilesRefusalKind::OutOfStep,
                    format!("{} of {} bytes came", sent.received, sent.size),
                ));
            }
            let how = how.unwrap_or(sent.how);
            self.may_replace(asker, &source, how)?;
            let whole = incoming(&id)?;
            let there = async {
                filing.timed(editor.seal(&whole, sent.modified)).await?;
                let there = timed(self.limit, source.library.item(&whole)).await;
                there.map_err(WriteError::from)
            };
            let there = match there.await {
                Ok(there) => there,
                // It had its name already and nobody heard so, or it is gone.
                Err(WriteError::Source(ProviderError::NotFound(_))) => {
                    let ended = ended_already(self.limit, &source, &sent).await?;
                    filing.forget(&id).await?;
                    return match ended {
                        true => self.placed(&source, &sent.path, None).await,
                        false => Err(FilesRefusal::new(
                            FilesRefusalKind::NotFound,
                            "what was sent is not on the storage any more: send it again",
                        )),
                    };
                }
                Err(error) => return Err(refused(error)),
            };
            if there.size != Some(sent.size) {
                return Err(FilesRefusal::new(
                    FilesRefusalKind::Failed,
                    "the storage does not hold all that was sent: cancel it and send it again",
                ));
            }
            let (at, replaced) = filing
                .land(&who, &source, &*editor, &whole, sent.path, how)
                .await?;
            filing.forget(&id).await?;
            self.placed(&source, &at, replaced).await
        }
        .await;
        filing
            .record(&who, audited::UPLOAD, &source.service, &done)
            .await;
        if let Ok(done) = &done {
            filing
                .remember(&who, service, &done.entry.path, RecentAct::Uploaded)
                .await;
        }
        done
    }

    /// Drops the caller's upload `id` and what came of it.
    ///
    /// # Errors
    ///
    /// As [`Service::file_upload`].
    pub async fn file_upload_cancel(&self, asker: &Asker, service: &str, id: &str) -> Finished<()> {
        let (source, who, editor) = self.writable(asker, service, FileRight::Upload)?;
        let _turn = Turn::take(&self.files_part, &id_of(id)?)?;
        let (id, _) = self.upload_of(&who, &source.service, id).await?;
        match editor.erase(&incoming(&id)?).await {
            // Somebody emptied the folder it was in: there is nothing left of it.
            Ok(()) | Err(WriteError::Source(ProviderError::NotFound(_))) => {}
            Err(error) => return Err(refused(error)),
        }
        self.filing().forget(&id).await
    }
}
