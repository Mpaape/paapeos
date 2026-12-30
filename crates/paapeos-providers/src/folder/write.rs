//! Changing a folder of this machine (ADR 93). Every path is resolved
//! beneath the root, as for reading, and what is changed is a name in the
//! folder that was opened: a link that leads out is never followed.

use super::{io_error, local, Folder, ADAPTER};
use async_trait::async_trait;
use cap_std::fs::{Dir, OpenOptions};
use paapeos_core::files::{FileEditor, RelPath, WriteError, WriteResult};
use paapeos_core::ports::ProviderError;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::time::{Duration, UNIX_EPOCH};

/// An error of the file system while something is changed in a folder that
/// was opened already, without the path.
fn write_error(error: &std::io::Error) -> WriteError {
    match error.kind() {
        ErrorKind::AlreadyExists | ErrorKind::DirectoryNotEmpty => WriteError::Exists,
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => WriteError::Denied,
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded | ErrorKind::FileTooLarge => {
            WriteError::Full
        }
        ErrorKind::InvalidFilename => WriteError::Name,
        ErrorKind::ResourceBusy | ErrorKind::ExecutableFileBusy => WriteError::Busy,
        ErrorKind::CrossesDevices => WriteError::OtherDisk,
        ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::IsADirectory => {
            WriteError::Source(io_error(error))
        }
        // Windows: another program has it open (ERROR_SHARING_VIOLATION).
        _ if cfg!(windows) && error.raw_os_error() == Some(32) => WriteError::Busy,
        _ => WriteError::Source(ProviderError::Unreachable(format!(
            "{ADAPTER}: the folder could not be written"
        ))),
    }
}

/// [`write_error`] of a new name in `folder`: Windows answers a name a
/// folder has as a permission it lacks.
fn new_name_error(folder: &Dir, name: &str, error: &std::io::Error) -> WriteError {
    match write_error(error) {
        WriteError::Denied if folder.symlink_metadata(name).is_ok() => WriteError::Exists,
        other => other,
    }
}

/// The folder `path` is in, opened beneath `root`, and its name there.
fn place<'a>(root: &Dir, path: &'a RelPath) -> WriteResult<(Dir, &'a str)> {
    let name = path.name().ok_or(WriteError::Denied)?;
    local(path)?;
    let parent = path.parent().unwrap_or_default();
    let folder = root
        .open_dir(local(&parent)?)
        .map_err(|error| io_error(&error))?;
    Ok((folder, name))
}

/// The file `path`, opened to write without cutting it.
fn open(root: &Dir, path: &RelPath) -> WriteResult<std::fs::File> {
    let (folder, name) = place(root, path)?;
    folder
        .open_with(name, OpenOptions::new().write(true))
        .map(cap_std::fs::File::into_std)
        .map_err(|error| write_error(&error))
}

/// The system's own rename that refuses a taken name; `None` when this
/// system, or the file system there, has none.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rename_in_one_step(from: (&Dir, &str), to: (&Dir, &str)) -> Option<std::io::Result<()>> {
    use rustix::fs::{renameat_with, RenameFlags};
    use rustix::io::Errno;
    match renameat_with(from.0, from.1, to.0, to.1, RenameFlags::NOREPLACE) {
        Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => None,
        done => Some(done.map_err(std::io::Error::from)),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn rename_in_one_step(_: (&Dir, &str), _: (&Dir, &str)) -> Option<std::io::Result<()>> {
    None
}

/// Renames without ever replacing. Where the system has no such rename, a
/// file gets its second name first, which a taken name refuses, and loses
/// the first one after; a folder is renamed when nothing has the name, and a
/// system never replaces a folder that holds something.
fn rename(from: (&Dir, &str), to: (&Dir, &str)) -> std::io::Result<()> {
    if let Some(done) = rename_in_one_step(from, to) {
        return done;
    }
    let is_folder = from.0.symlink_metadata(from.1)?.is_dir();
    if is_folder {
        return match to.0.symlink_metadata(to.1) {
            Ok(_) => Err(ErrorKind::AlreadyExists.into()),
            Err(error) if error.kind() == ErrorKind::NotFound => from.0.rename(from.1, to.0, to.1),
            Err(error) => Err(error),
        };
    }
    from.0.hard_link(from.1, to.0, to.1)?;
    from.0.remove_file(from.1).inspect_err(|_| {
        // Both names are the same file: the new one goes, nothing is lost.
        let _ = to.0.remove_file(to.1);
    })
}

impl Folder {
    /// Runs `work` on the root on a thread that may block.
    async fn change(
        &self,
        work: impl FnOnce(&Dir) -> WriteResult<()> + Send + 'static,
    ) -> WriteResult<()> {
        self.blocking(move |root| Ok(work(&root))).await?
    }
}

#[async_trait]
impl FileEditor for Folder {
    async fn make_folder(&self, path: &RelPath) -> WriteResult<()> {
        let path = path.clone();
        self.change(move |root| {
            let (folder, name) = place(root, &path)?;
            folder
                .create_dir(name)
                .map_err(|error| new_name_error(&folder, name, &error))
        })
        .await
    }

    async fn make_file(&self, path: &RelPath) -> WriteResult<()> {
        let path = path.clone();
        self.change(move |root| {
            let (folder, name) = place(root, &path)?;
            folder
                .open_with(name, OpenOptions::new().write(true).create_new(true))
                .map(drop)
                .map_err(|error| new_name_error(&folder, name, &error))
        })
        .await
    }

    async fn write(&self, path: &RelPath, offset: u64, bytes: Vec<u8>) -> WriteResult<()> {
        let path = path.clone();
        self.change(move |root| {
            let mut file = open(root, &path)?;
            file.seek(SeekFrom::Start(offset))
                .and_then(|_| file.write_all(&bytes))
                .and_then(|()| file.sync_data())
                .map_err(|error| write_error(&error))
        })
        .await
    }

    async fn copy(
        &self,
        from: &RelPath,
        to: &RelPath,
        offset: u64,
        length: u64,
    ) -> WriteResult<()> {
        let (from, to) = (from.clone(), to.clone());
        self.change(move |root| {
            let source = root.open(local(&from)?).map_err(|error| io_error(&error))?;
            let mut source = source.into_std();
            let mut target = open(root, &to)?;
            let copied = source
                .seek(SeekFrom::Start(offset))
                .and_then(|_| target.seek(SeekFrom::Start(offset)))
                .and_then(|_| std::io::copy(&mut source.take(length), &mut target))
                .map_err(|error| write_error(&error))?;
            if copied < length {
                return Err(WriteError::Source(ProviderError::Unreachable(format!(
                    "{ADAPTER}: the file ended while it was copied"
                ))));
            }
            Ok(())
        })
        .await
    }

    async fn seal(&self, path: &RelPath, modified: Option<u64>) -> WriteResult<()> {
        let path = path.clone();
        self.change(move |root| {
            let file = open(root, &path)?;
            let at = modified.and_then(|at| UNIX_EPOCH.checked_add(Duration::from_secs(at)));
            at.map_or(Ok(()), |at| file.set_modified(at))
                .and_then(|()| file.sync_all())
                .map_err(|error| write_error(&error))
        })
        .await
    }

    async fn rename(&self, from: &RelPath, to: &RelPath) -> WriteResult<()> {
        let (from, to) = (from.clone(), to.clone());
        self.change(move |root| {
            let (from_folder, from_name) = place(root, &from)?;
            let (to_folder, to_name) = place(root, &to)?;
            rename((&from_folder, from_name), (&to_folder, to_name))
                .map_err(|error| new_name_error(&to_folder, to_name, &error))
        })
        .await
    }

    async fn erase(&self, path: &RelPath) -> WriteResult<()> {
        let path = path.clone();
        self.change(move |root| {
            let (folder, name) = place(root, &path)?;
            let found = match folder.symlink_metadata(name) {
                Ok(found) => found,
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
                Err(error) => return Err(write_error(&error)),
            };
            if found.is_dir() {
                folder.remove_dir_all(name)
            } else {
                // A link to a folder is a folder of its own on Windows.
                folder.remove_file(name).or_else(|error| {
                    if cfg!(windows) && found.is_symlink() {
                        folder.remove_dir(name)
                    } else {
                        Err(error)
                    }
                })
            }
            .map_err(|error| write_error(&error))
        })
        .await
    }
}
