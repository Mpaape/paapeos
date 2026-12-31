//! The actions on a person's files (ADR 93). The use cases decide who may,
//! and audit; what takes long goes on in the operation.

use super::catalog::*;
use super::{done, json_of, operation_now, read, within, Ran, Refused};
use crate::files::{Announced, CopyOrder};
use crate::Service;
use base64::prelude::{Engine as _, BASE64_STANDARD};
use paapeos_core::api::actions::{ErrorBody, ErrorKind, OperationId, OperationState};
use paapeos_core::files::{
    CopyProgress, FilesRefusal, FilesRefusalKind, IfExists, ACTION_PART_MAX,
};
use paapeos_core::model::time;
use paapeos_core::people::Asker;
use paapeos_core::ports::{Pieces, ProviderResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::future::Future;
use std::time::Duration;

/// How long an answer waits for work that may take long: most of it ends
/// before, and is answered as done.
const WAIT: Duration = Duration::from_secs(2);

/// Why an action on files did not run, as an envelope.
pub(super) fn files_error(refusal: FilesRefusal) -> ErrorBody {
    use FilesRefusalKind as Kind;
    let (kind, needs) = match refusal.kind {
        Kind::NotFound => (ErrorKind::NotFound, None),
        Kind::Invalid | Kind::NoPicture => (ErrorKind::Invalid, None),
        Kind::TooMany => (ErrorKind::TooMany, None),
        Kind::ReadOnly => (ErrorKind::Forbidden, Some("options.writers")),
        Kind::Exists => (ErrorKind::Conflict, Some("if_exists")),
        Kind::OutOfStep => (ErrorKind::State, Some("offset")),
        Kind::Full => (ErrorKind::Failed, Some("room")),
        Kind::StorageReadOnly => (ErrorKind::Failed, Some("write_access")),
        _ => (ErrorKind::Failed, None),
    };
    let body = ErrorBody::new(kind, refusal.message);
    match needs {
        Some(needs) => body.needs(needs),
        None => body,
    }
}

fn refused(refusal: FilesRefusal) -> Refused {
    files_error(refusal).into()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct At {
    source: String,
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rename {
    source: String,
    path: String,
    name: String,
    #[serde(default)]
    if_exists: IfExists,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InTrash {
    source: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    if_exists: IfExists,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfUpload {
    source: String,
    upload: String,
    #[serde(default)]
    offset: u64,
    #[serde(default)]
    data: String,
    #[serde(default)]
    if_exists: Option<IfExists>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stop {
    operation: String,
}

/// The bytes of a part, given at once.
struct Given(Option<Vec<u8>>);

#[paapeos_core::async_trait]
impl Pieces for Given {
    async fn next(&mut self) -> ProviderResult<Option<Vec<u8>>> {
        Ok(self.0.take())
    }
}

impl Service {
    /// Acts on the caller's own files, or on the ones shared with them.
    pub(super) async fn run_files(
        &self,
        asker: &Asker,
        id: &str,
        arguments: Map<String, Value>,
    ) -> Result<Ran, Refused> {
        let result = match id {
            FILES_NEW_FOLDER => {
                let new: At = read(&arguments)?;
                json_of(
                    &self
                        .file_new_folder(asker, &new.source, &new.path)
                        .await
                        .map_err(refused)?,
                )
            }
            FILES_RENAME => {
                let new: Rename = read(&arguments)?;
                json_of(
                    &self
                        .file_rename(asker, &new.source, &new.path, &new.name, new.if_exists)
                        .await
                        .map_err(refused)?,
                )
            }
            FILES_MOVE | FILES_COPY => {
                let order: CopyOrder = read(&arguments)?;
                return self.run_files_copy(asker, id == FILES_MOVE, order).await;
            }
            FILES_COPY_STOP => {
                let stop: Stop = read(&arguments)?;
                self.file_copy_stop(asker, &stop.operation)
                    .map_err(refused)?;
                json!({ "stopping": stop.operation })
            }
            FILES_TRASH => {
                let gone: At = read(&arguments)?;
                json_of(
                    &self
                        .file_trash(asker, &gone.source, &gone.path)
                        .await
                        .map_err(refused)?,
                )
            }
            FILES_RESTORE => {
                let back: InTrash = read(&arguments)?;
                let id = back.id.unwrap_or_default();
                json_of(
                    &self
                        .file_restore(asker, &back.source, &id, back.if_exists)
                        .await
                        .map_err(refused)?,
                )
            }
            FILES_ERASE => {
                let gone: InTrash = read(&arguments)?;
                let erase = self
                    .file_erase(asker, &gone.source, gone.id.as_deref())
                    .map_err(refused)?;
                return Ok(self
                    .in_the_operation(async move {
                        erase.await.map(|erased| json!({ "erased": erased }))
                    })
                    .await);
            }
            FILES_UPLOAD_OPEN => {
                let announced: Announced = read(&arguments)?;
                json_of(
                    &self
                        .file_upload_open(asker, &announced)
                        .await
                        .map_err(refused)?,
                )
            }
            FILES_UPLOAD_PART => {
                let part: OfUpload = read(&arguments)?;
                let bytes = BASE64_STANDARD
                    .decode(part.data.as_bytes())
                    .ok()
                    .filter(|bytes| bytes.len() <= ACTION_PART_MAX)
                    .ok_or_else(|| {
                        ErrorBody::new(
                            ErrorKind::Invalid,
                            format!("data is not base64 of at most {ACTION_PART_MAX} bytes"),
                        )
                        .needs("data")
                    })?;
                let mut given = Given(Some(bytes));
                json_of(
                    &self
                        .file_upload_part(
                            asker,
                            &part.source,
                            &part.upload,
                            part.offset,
                            &mut given,
                        )
                        .await
                        .map_err(refused)?,
                )
            }
            FILES_UPLOAD_FINISH => {
                let end: OfUpload = read(&arguments)?;
                json_of(
                    &self
                        .file_upload_finish(asker, &end.source, &end.upload, end.if_exists)
                        .await
                        .map_err(refused)?,
                )
            }
            _ => {
                let end: OfUpload = read(&arguments)?;
                self.file_upload_cancel(asker, &end.source, &end.upload)
                    .await
                    .map_err(refused)?;
                json!({ "cancelled": end.upload })
            }
        };
        Ok(done(result))
    }

    /// Copies, or moves. Within one source a move is one step; any other is
    /// followed.
    async fn run_files_copy(
        &self,
        asker: &Asker,
        moves: bool,
        order: CopyOrder,
    ) -> Result<Ran, Refused> {
        let elsewhere = order
            .to_source
            .as_ref()
            .is_some_and(|to| *to != order.source);
        if moves && !elsewhere {
            let moved = self
                .file_move(
                    asker,
                    &order.source,
                    &order.path,
                    &order.folder,
                    order.if_exists,
                )
                .await
                .map_err(refused)?;
            return Ok(done(json_of(&moved)));
        }
        let copy = self
            .file_copy(asker, &order, moves)
            .await
            .map_err(refused)?;
        let operation = operation_now();
        if let Some(operation) = &operation {
            copy.known_as(operation);
        }
        let operations = self.operations.clone();
        Ok(self
            .in_the_operation(async move {
                let id = operation.clone().map(OperationId);
                let told = move |progress: CopyProgress| {
                    if let Some(id) = &id {
                        operations.set(
                            id,
                            OperationState::Running,
                            None,
                            Some(json_of(&progress)),
                            time::now_unix(),
                        );
                    }
                };
                copy.run(operation.as_deref(), told).await
            })
            .await)
    }

    /// Runs `work` to its end whether or not anybody waits, in the operation
    /// of this call: what it gives, or why it stopped, ends the operation. Of
    /// one that failed, the result says the kind and what it needs.
    /// Waits for it a little, so that what ends soon is answered as done.
    async fn in_the_operation<T: Serialize>(
        &self,
        work: impl Future<Output = Result<T, FilesRefusal>> + Send + 'static,
    ) -> Ran {
        let operations = self.operations.clone();
        let operation = operation_now();
        let context = crate::audit::current();
        let working = async move {
            let ended = work.await;
            let Some(operation) = operation_now() else {
                return;
            };
            let (state, detail, result) = match ended {
                Ok(value) => (OperationState::Succeeded, None, Some(json_of(&value))),
                Err(why) => {
                    // As the call itself would have been refused.
                    let why = files_error(why);
                    let kept = json!({ "kind": why.kind, "needs": why.needs });
                    (OperationState::Failed, Some(why.message), Some(kept))
                }
            };
            operations.set(
                &OperationId(operation),
                state,
                detail,
                result,
                time::now_unix(),
            );
        };
        let working = tokio::spawn(async move {
            let working = async move {
                match operation {
                    Some(operation) => within(&operation, working).await,
                    None => working.await,
                }
            };
            match context {
                Some(context) => crate::audit::within(context, working).await,
                None => working.await,
            }
        });
        let _ = tokio::time::timeout(WAIT, working).await;
        // An operation that ended already stays ended.
        Ran {
            state: OperationState::Running,
            detail: None,
            result: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::files::FileRight;

    #[test]
    fn every_action_on_files_but_stopping_needs_a_right_of_its_own() {
        let mut rights = std::collections::BTreeSet::new();
        for spec in native() {
            if !spec.id.starts_with("files_") {
                continue;
            }
            match file_right(&spec.id) {
                Some(right) => {
                    rights.insert(right);
                }
                None => assert_eq!(spec.id, FILES_COPY_STOP),
            }
        }
        assert_eq!(rights, FileRight::ALL.into_iter().collect());
    }
}
