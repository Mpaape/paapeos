//! A folder of this machine, local or mounted, as a source of files
//! (ADR 36). What changes it, once the operator says who may, is in
//! `write.rs`.
//!
//! Every operation opens the root again and resolves its path beneath it
//! through a directory handle that cannot be left (`cap-std`): on Linux with
//! `openat2(RESOLVE_BENEATH)`, elsewhere by a checked walk of each
//! component. A `..` never reaches here ([`RelPath`] refuses it), and a
//! symbolic link that would lead out of the root is refused by the handle:
//! it is left out of listings and reads as "no such file". Each piece of a
//! file is resolved again, so a link swapped for one that leads out while a
//! file is downloaded fails that piece instead of reading outside.
//!
//! Errors name the adapter and what went wrong, never a path.

use async_trait::async_trait;
use cap_std::fs::{Dir, Metadata};
use paapeos_core::files::{
    check_name, Chunk, Entry, FileLibrary, Listing, RelPath, CHUNK_MAX, LIST_MAX,
};
use paapeos_core::model::time::rfc3339;
use paapeos_core::ports::{ProviderError, ProviderResult};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// What errors name.
const ADAPTER: &str = "folder";

/// The most threads one folder holds at a time. A call the caller gave up
/// on keeps its thread until the system answers (a network mount that
/// hangs); without a bound, such calls would take every thread of the
/// blocking pool, which the internal database uses too.
pub const THREADS_MAX: usize = 4;

/// A [`FileLibrary`] on a folder of this machine.
#[derive(Debug, Clone)]
pub struct Folder {
    root: PathBuf,
    /// One permit per thread this folder may hold, kept by the thread
    /// itself until its work returns.
    threads: Arc<Semaphore>,
    /// Run on the thread before the work, in tests: a system that hangs.
    #[cfg(test)]
    stall: Option<fn()>,
}

impl Folder {
    /// The folder at `root`, an absolute path. It is opened on every
    /// operation, so a disk mounted later is read once it is there.
    #[must_use]
    pub fn new(root: PathBuf) -> Folder {
        Folder {
            root,
            threads: Arc::new(Semaphore::new(THREADS_MAX)),
            #[cfg(test)]
            stall: None,
        }
    }

    /// The root, opened now.
    fn open_root(&self) -> ProviderResult<Dir> {
        Dir::open_ambient_dir(&self.root, cap_std::ambient_authority()).map_err(|_| {
            ProviderError::Unreachable(format!("{ADAPTER}: the folder cannot be opened"))
        })
    }

    /// Runs `work` on the root on a thread that may block.
    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce(Dir) -> ProviderResult<T> + Send + 'static,
    ) -> ProviderResult<T> {
        let folder = self.clone();
        // Waiting for a permit is cancelled with the caller; once taken, it
        // goes with the thread and is given back when the thread is done.
        let permit =
            self.threads.clone().acquire_owned().await.map_err(|_| {
                ProviderError::Unreachable(format!("{ADAPTER}: the folder is closed"))
            })?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            #[cfg(test)]
            if let Some(stall) = &folder.stall {
                stall();
            }
            work(folder.open_root()?)
        })
        .await
        .map_err(|_| ProviderError::Unreachable(format!("{ADAPTER}: the read was stopped")))?
    }
}

/// `path` as a path for the directory handle: `.` for the root. On Windows
/// a `:` is refused in any name: `D:x` would name a drive and `notes.txt:s`
/// (or `notes.txt::$DATA`) a stream of a file, and neither is a file of
/// the folder.
fn local(path: &RelPath) -> ProviderResult<&Path> {
    if path.is_root() {
        return Ok(Path::new("."));
    }
    if cfg!(windows) && path.as_str().contains(':') {
        return Err(ProviderError::NotFound(format!("{ADAPTER}: no such entry")));
    }
    Ok(Path::new(path.as_str()))
}

/// An error of the file system, without the path: missing, a link that
/// leads out (cap-std refuses it as a permission) and a permission refused
/// all read as "no such entry"; anything else as a failure to read.
fn io_error(error: &std::io::Error) -> ProviderError {
    match error.kind() {
        ErrorKind::NotFound
        | ErrorKind::PermissionDenied
        | ErrorKind::NotADirectory
        | ErrorKind::IsADirectory
        | ErrorKind::InvalidInput => ProviderError::NotFound(format!("{ADAPTER}: no such entry")),
        _ => ProviderError::Unreachable(format!("{ADAPTER}: the folder could not be read")),
    }
}

/// When `metadata` last changed, as RFC 3339.
fn modified(metadata: &Metadata) -> Option<String> {
    let at = metadata.modified().ok()?.into_std();
    let seconds = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(rfc3339(seconds))
}

/// The entry at `path` from what its metadata (a link followed) says.
fn entry_of(path: RelPath, metadata: &Metadata) -> Option<Entry> {
    if metadata.is_dir() {
        Some(Entry::folder(path, modified(metadata)))
    } else if metadata.is_file() {
        Some(Entry::file(path, metadata.len(), modified(metadata)))
    } else {
        // Devices, sockets and pipes are not files to read.
        None
    }
}

#[async_trait]
impl FileLibrary for Folder {
    async fn item(&self, path: &RelPath) -> ProviderResult<Entry> {
        let path = path.clone();
        self.blocking(move |root| {
            let metadata = root.metadata(local(&path)?).map_err(|e| io_error(&e))?;
            entry_of(path, &metadata)
                .ok_or_else(|| ProviderError::NotFound(format!("{ADAPTER}: no such entry")))
        })
        .await
    }

    async fn list(&self, path: &RelPath, offset: usize, limit: usize) -> ProviderResult<Listing> {
        let path = path.clone();
        self.blocking(move |root| {
            let folder = root.open_dir(local(&path)?).map_err(|e| io_error(&e))?;
            let read = folder.entries().map_err(|e| io_error(&e))?;
            let mut entries = Vec::new();
            let mut truncated = false;
            let mut left_out = 0;
            for item in read {
                let Ok(item) = item else { continue };
                if entries.len() >= LIST_MAX {
                    truncated = true;
                    break;
                }
                // A name that is not text, or not a valid component (a
                // backslash, a name Windows keeps), cannot be addressed.
                let name = item.file_name().into_string().ok().filter(|name| {
                    check_name(name).is_ok() && !(cfg!(windows) && name.contains(':'))
                });
                let Some((name, child)) =
                    name.and_then(|name| path.join(&name).ok().map(|child| (name, child)))
                else {
                    left_out += 1;
                    continue;
                };
                // Followed through the handle: a link that leads out of the
                // root fails here and is left out.
                let entry = folder.metadata(&name).ok();
                match entry.and_then(|metadata| entry_of(child, &metadata)) {
                    Some(entry) => entries.push(entry),
                    None => left_out += 1,
                }
            }
            Ok(Listing {
                left_out,
                ..Listing::page(entries, offset, limit, truncated)
            })
        })
        .await
    }

    async fn read(&self, path: &RelPath, offset: u64, length: usize) -> ProviderResult<Chunk> {
        let path = path.clone();
        let length = length.min(CHUNK_MAX);
        self.blocking(move |root| {
            let file = root.open(local(&path)?).map_err(|e| io_error(&e))?;
            let metadata = file.metadata().map_err(|e| io_error(&e))?;
            if !metadata.is_file() {
                return Err(ProviderError::NotFound(format!("{ADAPTER}: no such file")));
            }
            let size = metadata.len();
            let mut bytes = Vec::new();
            if offset < size {
                let mut file = file.into_std();
                file.seek(SeekFrom::Start(offset))
                    .map_err(|e| io_error(&e))?;
                let want = usize::try_from((size - offset).min(length as u64)).unwrap_or(length);
                bytes.reserve(want);
                file.take(want as u64)
                    .read_to_end(&mut bytes)
                    .map_err(|e| io_error(&e))?;
            }
            Ok(Chunk {
                bytes,
                size,
                modified: modified(&metadata),
            })
        })
        .await
    }
}

mod write;

#[cfg(test)]
mod tests;
