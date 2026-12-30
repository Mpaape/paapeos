//! Changing a share (ADR 93), with the account the source reads with.
//!
//! A server may follow a link of its own disk without saying so (Samba
//! does): what is reached by one name lives under another. The server is
//! asked what it calls the place ([`smb2::SmbClient::resolve`]) before anything
//! is changed, and what was put somewhere is asked about again: a name that is
//! not the one asked for is a link, refused, and what was just made is taken
//! back. A folder is erased only entry by entry, each asked about
//! first, so that nothing a link leads to is ever erased through it.

use super::{lost, smb_error, Session, Smb, ADAPTER};
use async_trait::async_trait;
use paapeos_core::files::{FileEditor, RelPath, WriteError, WriteResult, LIST_MAX};
use paapeos_core::ports::ProviderError;
use smb2::types::status::NtStatus;
use smb2::{ErrorKind, FileTimes};
use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, UNIX_EPOCH};

/// The disk of the share is mounted read only
/// (`STATUS_MEDIA_WRITE_PROTECTED`, MS-ERREF).
const WRITE_PROTECTED: NtStatus = NtStatus(0xC000_00A2);

/// A failure of the library while something is changed, without a path or a
/// credential.
fn write_error(error: &smb2::Error) -> WriteError {
    match error.kind() {
        // A folder has the name a file was to have.
        ErrorKind::AlreadyExists | ErrorKind::IsADirectory => WriteError::Exists,
        ErrorKind::AccessDenied => WriteError::Denied,
        ErrorKind::DiskFull => WriteError::Full,
        ErrorKind::InvalidName => WriteError::Name,
        ErrorKind::SharingViolation => WriteError::Busy,
        ErrorKind::Unsupported => WriteError::Source(ProviderError::Unsupported(format!(
            "{ADAPTER}: the server does not offer what this needs"
        ))),
        _ if matches!(error, smb2::Error::Protocol { status, .. } if *status == WRITE_PROTECTED) => {
            WriteError::Denied
        }
        _ => WriteError::Source(smb_error(error)),
    }
}

/// Whether the place the server calls `stored` is the one asked for as
/// `asked`: a share keeps the case of a name and ignores it.
fn same_place(asked: &str, stored: &str) -> bool {
    asked == stored || asked.to_lowercase() == stored.to_lowercase()
}

/// What a place of the share turned out to be.
enum Real {
    Folder,
    File,
    Link,
}

impl Smb {
    /// Runs `work` on the session once: an answer that was lost does not say
    /// whether the change was made.
    async fn once<T>(
        &self,
        work: impl for<'a> Fn(&'a mut Session) -> super::Work<'a, T>,
    ) -> WriteResult<T> {
        self.attempts(1, write_error, work).await
    }

    /// What the place `remote` of the share is, as the server names it. A
    /// link in the way shows by another name; Samba does not tell one at the
    /// very end of the path, whose entries then show it.
    async fn real(&self, remote: &str) -> WriteResult<Real> {
        let found = self
            .attempts(2, write_error, |session| {
                let remote = remote.to_string();
                Box::pin(async move { session.client.resolve(&mut session.tree, &remote).await })
            })
            .await?;
        Ok(
            if !same_place(remote, &found.path) || found.info.is_link() {
                Real::Link
            } else if found.info.is_directory {
                Real::Folder
            } else {
                Real::File
            },
        )
    }

    /// Refuses a place that is reached through a link. A server that does
    /// not say what it calls a place is asked, component by component, only
    /// whether it marks a link.
    async fn no_link(&self, path: &RelPath) -> WriteResult<()> {
        match self.real(&self.remote(path)).await {
            Ok(Real::Link) => Err(WriteError::Link),
            Ok(_) => Ok(()),
            Err(WriteError::Source(ProviderError::Unsupported(_))) => {
                self.stat(path).await.map(drop).map_err(WriteError::from)
            }
            Err(error) => Err(error),
        }
    }

    /// The parent of `path`, checked, and `path` on the share.
    async fn new_place(&self, path: &RelPath) -> WriteResult<String> {
        let parent = path.parent().ok_or(WriteError::Denied)?;
        self.no_link(&parent).await?;
        Ok(self.remote(path))
    }

    /// Whether what was just made at `remote` is somewhere else after all:
    /// its folder is a link, which only now shows.
    async fn went_elsewhere(&self, remote: &str) -> bool {
        matches!(self.real(remote).await, Ok(Real::Link))
    }

    async fn remove_folder(&self, remote: &str) -> WriteResult<()> {
        self.once(|session| {
            let remote = remote.to_string();
            Box::pin(async move {
                session
                    .client
                    .delete_directory(&session.tree, &remote)
                    .await
            })
        })
        .await
    }

    async fn remove_file(&self, remote: &str) -> WriteResult<()> {
        self.once(|session| {
            let remote = remote.to_string();
            Box::pin(async move { session.client.delete_file(&session.tree, &remote).await })
        })
        .await
    }

    async fn rename_once(&self, from: &str, to: &str) -> WriteResult<()> {
        self.once(|session| {
            let (from, to) = (from.to_string(), to.to_string());
            Box::pin(async move { session.client.rename(&session.tree, &from, &to).await })
        })
        .await
    }

    /// Writes `bytes` at `offset` of a file that is there.
    async fn put(&self, remote: String, offset: u64, bytes: Vec<u8>) -> WriteResult<()> {
        let writer = self
            .attempts(2, write_error, |session| {
                let remote = remote.clone();
                Box::pin(async move {
                    session
                        .client
                        .create_file_writer_at(&session.tree, &remote, offset)
                        .await
                })
            })
            .await?;
        let writing = async move {
            let mut writer = writer;
            writer.write_chunk(&bytes).await?;
            writer.finish().await.map(drop)
        };
        match tokio::time::timeout(self.settings.timeout, writing).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => {
                if lost(&error) {
                    *self.session.lock().await = None;
                }
                Err(write_error(&error))
            }
            Err(_) => {
                *self.session.lock().await = None;
                Err(
                    ProviderError::Timeout(format!("{ADAPTER}: the server did not answer in time"))
                        .into(),
                )
            }
        }
    }

    /// The names a folder holds, at most [`LIST_MAX`] of them, and whether
    /// the server marks each as a link.
    async fn names(&self, remote: &str) -> WriteResult<Vec<(String, bool)>> {
        self.attempts(2, write_error, |session| {
            let remote = remote.to_string();
            Box::pin(async move {
                let mut reader = session
                    .client
                    .open_directory_reader(&mut session.tree, &remote)
                    .await?;
                let mut names = Vec::new();
                while let Some(batch) = reader.next_batch().await? {
                    names.extend(
                        batch
                            .into_iter()
                            .filter(|item| item.name != "." && item.name != "..")
                            .map(|item| (item.is_link(), item.name))
                            .map(|(link, name)| (name, link)),
                    );
                    if names.len() >= LIST_MAX {
                        break;
                    }
                }
                let _ = reader.close().await;
                Ok(names)
            })
        })
        .await
    }

    /// Erases the place `remote` of the share, a folder entry by entry.
    fn erase_at<'a>(
        &'a self,
        remote: String,
        marked: bool,
    ) -> Pin<Box<dyn Future<Output = WriteResult<()>> + Send + 'a>> {
        Box::pin(async move {
            if marked {
                return self
                    .once(|session| {
                        let remote = remote.clone();
                        Box::pin(
                            async move { session.client.delete_link(&session.tree, &remote).await },
                        )
                    })
                    .await;
            }
            match self.real(&remote).await? {
                Real::Link => Err(WriteError::Link),
                Real::File => self.remove_file(&remote).await,
                Real::Folder => {
                    // Each round erases all it read, or stops with an error.
                    loop {
                        let names = self.names(&remote).await?;
                        if names.is_empty() {
                            break;
                        }
                        for (name, marked) in names {
                            if name.contains(['/', '\\']) {
                                return Err(WriteError::Name);
                            }
                            self.erase_at(format!("{remote}/{name}"), marked).await?;
                        }
                    }
                    self.remove_folder(&remote).await
                }
            }
        })
    }
}

#[async_trait]
impl FileEditor for Smb {
    async fn make_folder(&self, path: &RelPath) -> WriteResult<()> {
        let remote = self.new_place(path).await?;
        self.once(|session| {
            let remote = remote.clone();
            Box::pin(async move {
                session
                    .client
                    .create_directory(&session.tree, &remote)
                    .await
            })
        })
        .await?;
        if self.went_elsewhere(&remote).await {
            let _ = self.remove_folder(&remote).await;
            return Err(WriteError::Link);
        }
        Ok(())
    }

    async fn make_file(&self, path: &RelPath) -> WriteResult<()> {
        let remote = self.new_place(path).await?;
        self.once(|session| {
            let remote = remote.clone();
            Box::pin(async move {
                let writer = session
                    .client
                    .create_file_writer_exclusive(&session.tree, &remote)
                    .await?;
                writer.finish().await.map(drop)
            })
        })
        .await?;
        if self.went_elsewhere(&remote).await {
            let _ = self.remove_file(&remote).await;
            return Err(WriteError::Link);
        }
        Ok(())
    }

    async fn write(&self, path: &RelPath, offset: u64, bytes: Vec<u8>) -> WriteResult<()> {
        self.no_link(path).await?;
        self.put(self.remote(path), offset, bytes).await
    }

    async fn copy(
        &self,
        from: &RelPath,
        to: &RelPath,
        offset: u64,
        length: u64,
    ) -> WriteResult<()> {
        self.no_link(to).await?;
        let (from, to) = (self.remote(from), self.remote(to));
        let copied = self
            .attempts(2, write_error, |session| {
                let (from, to) = (from.clone(), to.clone());
                Box::pin(async move {
                    session
                        .client
                        .server_side_copy_file_range(
                            &session.tree,
                            &from,
                            offset,
                            &to,
                            offset,
                            length,
                        )
                        .await
                })
            })
            .await;
        let ended = || {
            WriteError::Source(ProviderError::Unreachable(format!(
                "{ADAPTER}: the file ended while it was copied"
            )))
        };
        match copied {
            Ok(copied) if copied == length => Ok(()),
            Ok(_) => Err(ended()),
            // A server that copies nothing by itself: through here.
            Err(WriteError::Source(ProviderError::Unsupported(_))) => {
                let bytes = self
                    .with_session(|session| {
                        let from = from.clone();
                        Box::pin(async move {
                            let reader = session
                                .client
                                .open_file_reader(&session.tree, &from)
                                .await?;
                            let bytes = reader.read_at(offset, length).await;
                            let _ = reader.close().await;
                            bytes
                        })
                    })
                    .await?;
                if (bytes.len() as u64) < length {
                    return Err(ended());
                }
                self.put(to, offset, bytes).await
            }
            Err(error) => Err(error),
        }
    }

    async fn seal(&self, path: &RelPath, modified: Option<u64>) -> WriteResult<()> {
        // Every piece was flushed to the disk when it was written.
        let Some(at) = modified.and_then(|at| UNIX_EPOCH.checked_add(Duration::from_secs(at)))
        else {
            return Ok(());
        };
        self.no_link(path).await?;
        let remote = self.remote(path);
        self.attempts(2, write_error, |session| {
            let remote = remote.clone();
            Box::pin(async move {
                session
                    .client
                    .set_times(&session.tree, &remote, FileTimes::new().set_modified(at))
                    .await
            })
        })
        .await
    }

    async fn rename(&self, from: &RelPath, to: &RelPath) -> WriteResult<()> {
        self.no_link(from).await?;
        let to = self.new_place(to).await?;
        let from = self.remote(from);
        self.rename_once(&from, &to).await?;
        if self.went_elsewhere(&to).await {
            // When it does not go back, where it is now is not known: that is
            // no refusal, which says that nothing was moved.
            return Err(match self.rename_once(&to, &from).await {
                Ok(()) => WriteError::Link,
                Err(_) => WriteError::Source(ProviderError::Unreachable(format!(
                    "{ADAPTER}: it was moved through a link of the storage and could not be taken back"
                ))),
            });
        }
        Ok(())
    }

    async fn erase(&self, path: &RelPath) -> WriteResult<()> {
        if path.is_root() {
            return Err(WriteError::Denied);
        }
        match self.erase_at(self.remote(path), false).await {
            Err(WriteError::Source(ProviderError::NotFound(_))) => Ok(()),
            done => done,
        }
    }
}
