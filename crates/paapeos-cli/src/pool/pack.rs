//! A directory packed as an input bundle. The same content gives the same
//! bytes, and so the same digest: entries go in the order of their names,
//! with one time, no owner, and a mode that only says whether a file can
//! be run. A link goes in as a link, never what it points to.

use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tar::{Builder, EntryType, Header};

/// The time of every entry: 1 January 1980, which every tool takes.
const MTIME: u64 = 315_532_800;

/// Writes what `directory` holds, not the directory itself, as a tar
/// archive into `into`.
///
/// # Errors
///
/// `directory` is not a directory that can be read, a file changes while it
/// is read, or something in it is neither a file, a directory nor a link.
pub(crate) fn pack<W: Write>(directory: &Path, into: W) -> io::Result<W> {
    if !std::fs::metadata(directory)?.is_dir() {
        return Err(io::Error::other("it is not a directory"));
    }
    let mut archive = Builder::new(into);
    add(&mut archive, directory, Path::new(""))?;
    archive.into_inner()
}

/// Adds what the directory `inside` of `root` holds, by name.
fn add<W: Write>(archive: &mut Builder<W>, root: &Path, inside: &Path) -> io::Result<()> {
    let directory = root.join(inside);
    let mut names = std::fs::read_dir(&directory)
        .map_err(|error| named(&directory, &error))?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort();
    for name in names {
        let relative = inside.join(&name);
        let path = root.join(&relative);
        let meta = std::fs::symlink_metadata(&path).map_err(|error| named(&path, &error))?;
        if meta.is_symlink() {
            let target = std::fs::read_link(&path).map_err(|error| named(&path, &error))?;
            let mut header = header(EntryType::Symlink, 0, 0o777);
            archive.append_link(&mut header, &relative, &target)?;
        } else if meta.is_dir() {
            let mut header = header(EntryType::Directory, 0, 0o755);
            archive.append_data(&mut header, &relative, io::empty())?;
            add(archive, root, &relative)?;
        } else if meta.is_file() {
            let file = File::open(&path).map_err(|error| named(&path, &error))?;
            let mut header = header(EntryType::Regular, meta.len(), mode(&meta));
            let mut content = file.take(meta.len());
            archive.append_data(&mut header, &relative, &mut content)?;
            if content.limit() != 0 {
                return Err(io::Error::other(format!(
                    "{} changed while it was read",
                    path.display()
                )));
            }
        } else {
            return Err(io::Error::other(format!(
                "{} is not a file, a directory or a link",
                path.display()
            )));
        }
    }
    Ok(())
}

fn named(path: &Path, error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

fn header(kind: EntryType, size: u64, mode: u32) -> Header {
    let mut header = Header::new_gnu();
    header.set_entry_type(kind);
    header.set_size(size);
    header.set_mode(mode);
    header.set_uid(0);
    header.set_gid(0);
    header.set_mtime(MTIME);
    header
}

#[cfg(unix)]
fn mode(meta: &Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    if meta.permissions().mode() & 0o111 == 0 {
        0o644
    } else {
        0o755
    }
}

/// A system without an executable bit.
#[cfg(not(unix))]
fn mode(_: &Metadata) -> u32 {
    0o644
}

/// A directory packed into a temporary file of its own, removed when
/// dropped.
#[derive(Debug)]
pub(crate) struct Packed {
    /// The archive, at its start.
    pub(crate) file: File,
    path: PathBuf,
}

impl Packed {
    /// Packs `directory` into a new file in the system's temporary
    /// directory, which only this user can read.
    ///
    /// # Errors
    ///
    /// As [`pack`], or the temporary file cannot be written.
    pub(crate) fn new(directory: &Path) -> io::Result<Packed> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "paapeos-input-{}-{}-{time}.tar",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut packed = Packed {
            file: options.open(&path)?,
            path,
        };
        pack(directory, io::BufWriter::new(&packed.file))?.flush()?;
        packed.file.rewind()?;
        Ok(packed)
    }
}

impl Drop for Packed {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of its own with `files` written in the order given.
    fn directory(temps: &tempfile::TempDir, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = temps
            .path()
            .join(format!("paapeos-cli-pack-{}-{name}", std::process::id()));
        for (path, content) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        root
    }

    fn bytes(directory: &Path) -> Vec<u8> {
        pack(directory, Vec::new()).unwrap()
    }

    #[test]
    fn the_same_content_packs_to_the_same_bytes() {
        let temps = tempfile::TempDir::with_prefix("paapeos-cli-pack-").unwrap();
        let long = format!("deep/{}.txt", "n".repeat(150));
        let files = [
            ("b.txt", "two"),
            ("a.txt", "one"),
            ("sub/c.txt", "three"),
            (long.as_str(), "far"),
        ];
        let first = directory(&temps, "first", &files);
        let mut reversed = files;
        reversed.reverse();
        let second = directory(&temps, "second", &reversed);
        // Another time on disk changes nothing.
        File::options()
            .write(true)
            .open(second.join("a.txt"))
            .unwrap()
            .set_modified(UNIX_EPOCH)
            .unwrap();
        assert_eq!(bytes(&first), bytes(&first));
        assert_eq!(bytes(&first), bytes(&second));

        let packed = bytes(&first);
        let mut archive = tar::Archive::new(packed.as_slice());
        let names: Vec<String> = archive
            .entries()
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                assert_eq!(entry.header().mtime().unwrap(), MTIME);
                entry
                    .path()
                    .unwrap()
                    .to_string_lossy()
                    .trim_end_matches('/')
                    .to_string()
            })
            .collect();
        assert_eq!(
            names,
            ["a.txt", "b.txt", "deep", long.as_str(), "sub", "sub/c.txt"]
        );

        std::fs::write(second.join("a.txt"), "uno").unwrap();
        assert_ne!(bytes(&first), bytes(&second));
        assert!(pack(&first.join("a.txt"), Vec::new()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_stays_a_link() {
        let temps = tempfile::TempDir::with_prefix("paapeos-cli-pack-").unwrap();
        let outside = directory(&temps, "outside", &[("secret.txt", "not to be sent")]);
        let root = directory(&temps, "linked", &[("a.txt", "one")]);
        std::os::unix::fs::symlink(&outside, root.join("out")).unwrap();
        let packed = bytes(&root);
        let mut archive = tar::Archive::new(packed.as_slice());
        let entries: Vec<(String, bool)> = archive
            .entries()
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (
                    entry.path().unwrap().to_string_lossy().into_owned(),
                    entry.header().entry_type().is_symlink(),
                )
            })
            .collect();
        assert_eq!(
            entries,
            [("a.txt".to_string(), false), ("out".to_string(), true)]
        );
    }

    #[test]
    fn the_temporary_file_is_removed() {
        let temps = tempfile::TempDir::with_prefix("paapeos-cli-pack-").unwrap();
        let root = directory(&temps, "temporary", &[("a.txt", "one")]);
        let mut packed = Packed::new(&root).unwrap();
        let path = packed.path.clone();
        let mut read = Vec::new();
        packed.file.read_to_end(&mut read).unwrap();
        assert_eq!(read, bytes(&root));
        drop(packed);
        assert!(!path.exists());
    }
}
