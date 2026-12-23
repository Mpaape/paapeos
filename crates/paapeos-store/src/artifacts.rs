//! Where the pool's artifacts are kept (ADR 29): a directory beside the
//! state file, or memory.
//!
//! On disk, the files of attempt `generation` of task `task` are under
//! `<root>/<task>/<generation>/files/<name>`, and a file's SHA-256, once it
//! is complete, under `.../sums/<name>`. Names reach this module only after
//! [`valid_artifact_name`] passed, and are checked again here.

use crate::bundles::missing_part;
use paapeos_core::pool::{
    valid_artifact_name, valid_sha256, ArtifactError, ArtifactInfo, ArtifactStore, AttemptKey,
    TaskId,
};
use paapeos_core::ports::{ProviderError, ProviderResult};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn store(error: impl std::fmt::Display) -> ArtifactError {
    ArtifactError::Store(error.to_string())
}

fn unreadable(error: impl std::fmt::Display) -> ProviderError {
    ProviderError::Unreachable(format!("artifact store: {error}"))
}

fn checked(name: &str) -> Result<(), ArtifactError> {
    if valid_artifact_name(name) {
        Ok(())
    } else {
        Err(ArtifactError::Store("not a valid artifact name".into()))
    }
}

fn hex(digest: &[u8]) -> String {
    use std::fmt::Write as _;
    digest.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// Artifacts in a directory.
#[derive(Debug, Clone)]
pub struct DirArtifacts {
    root: PathBuf,
    /// One piece is checked against the file's size and written at a time,
    /// and none while a file is checked against its sum.
    writing: Arc<Mutex<()>>,
}

impl DirArtifacts {
    /// Artifacts under `root`, created when first written.
    #[must_use]
    pub fn new(root: PathBuf) -> DirArtifacts {
        DirArtifacts {
            root,
            writing: Arc::default(),
        }
    }

    fn attempt(&self, key: AttemptKey) -> PathBuf {
        self.root
            .join(key.task.0.to_string())
            .join(key.generation.to_string())
    }

    fn file(&self, key: AttemptKey, name: &str) -> PathBuf {
        self.attempt(key).join("files").join(name)
    }

    fn sum(&self, key: AttemptKey, name: &str) -> PathBuf {
        self.attempt(key).join("sums").join(name)
    }

    fn append_now(
        &self,
        key: AttemptKey,
        name: &str,
        offset: u64,
        bytes: &[u8],
    ) -> Result<u64, ArtifactError> {
        checked(name)?;
        let _writing = self.writing.lock().map_err(store)?;
        if self.sum(key, name).exists() {
            return Err(ArtifactError::Complete);
        }
        let path = self.file(key, name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(store)?;
        }
        let have = match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => meta.len(),
            Ok(_) => return Err(ArtifactError::Store("not a regular file".into())),
            Err(_) => 0,
        };
        let end = offset.saturating_add(bytes.len() as u64);
        if end <= have {
            // A piece sent again after its answer was lost.
            return Ok(have);
        }
        if offset > have {
            return Err(ArtifactError::Gap { offset, have });
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(store)?;
        // A write cut short (a full disk, a crash) leaves part of a piece:
        // the piece sent again goes on from there.
        file.write_all(missing_part(offset, have, bytes))
            .map_err(store)?;
        Ok(end)
    }

    fn finish_now(
        &self,
        key: AttemptKey,
        name: &str,
        sha256: &str,
    ) -> Result<ArtifactInfo, ArtifactError> {
        checked(name)?;
        if !valid_sha256(sha256) {
            return Err(ArtifactError::Mismatch);
        }
        let _writing = self.writing.lock().map_err(store)?;
        let path = self.file(key, name);
        let sum = self.sum(key, name);
        if let Ok(kept) = std::fs::read_to_string(&sum) {
            return if kept.trim() == sha256 {
                Ok(ArtifactInfo {
                    generation: key.generation,
                    name: name.to_string(),
                    bytes: std::fs::metadata(&path).map_err(store)?.len(),
                    sha256: Some(sha256.to_string()),
                })
            } else {
                Err(ArtifactError::Mismatch)
            };
        }
        let mut file = match std::fs::File::open(&path) {
            Ok(file) => file,
            // An empty file never had a piece.
            Err(_) if sha256 == hex(&Sha256::digest([])) => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(store)?;
                }
                std::fs::write(&path, []).map_err(store)?;
                std::fs::File::open(&path).map_err(store)?
            }
            Err(error) => return Err(store(error)),
        };
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 64 * 1024];
        let mut bytes = 0u64;
        loop {
            let read = file.read(&mut buffer).map_err(store)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            bytes += read as u64;
        }
        if hex(&hasher.finalize()) != sha256 {
            let _ = std::fs::remove_file(&path);
            return Err(ArtifactError::Mismatch);
        }
        if let Some(parent) = sum.parent() {
            std::fs::create_dir_all(parent).map_err(store)?;
        }
        std::fs::write(&sum, sha256).map_err(store)?;
        Ok(ArtifactInfo {
            generation: key.generation,
            name: name.to_string(),
            bytes,
            sha256: Some(sha256.to_string()),
        })
    }

    fn list_now(&self, task: TaskId) -> ProviderResult<Vec<ArtifactInfo>> {
        let dir = self.root.join(task.0.to_string());
        let Ok(generations) = std::fs::read_dir(&dir) else {
            return Ok(Vec::new());
        };
        let mut numbers: Vec<u32> = generations
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .collect();
        numbers.sort_unstable();
        let mut all = Vec::new();
        for generation in numbers {
            let key = AttemptKey { task, generation };
            let files = self.attempt(key).join("files");
            let mut found = Vec::new();
            walk(&files, &files, &mut found).map_err(unreadable)?;
            found.sort();
            for (name, bytes) in found {
                let sha256 = std::fs::read_to_string(self.sum(key, &name))
                    .ok()
                    .map(|sum| sum.trim().to_string())
                    .filter(|sum| valid_sha256(sum));
                all.push(ArtifactInfo {
                    generation,
                    name,
                    bytes,
                    sha256,
                });
            }
        }
        Ok(all)
    }

    fn read_now(
        &self,
        key: AttemptKey,
        name: &str,
        offset: u64,
        max: usize,
    ) -> ProviderResult<Vec<u8>> {
        if !valid_artifact_name(name) {
            return Err(ProviderError::NotFound("no such artifact".into()));
        }
        let path = self.file(key, name);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => {}
            _ => return Err(ProviderError::NotFound("no such artifact".into())),
        }
        let mut file = std::fs::File::open(&path).map_err(unreadable)?;
        file.seek(SeekFrom::Start(offset)).map_err(unreadable)?;
        let mut out = Vec::with_capacity(max.min(1 << 20));
        file.take(max as u64)
            .read_to_end(&mut out)
            .map_err(unreadable)?;
        Ok(out)
    }
}

/// Every regular file under `dir`, by its name relative to `base`.
fn walk(base: &Path, dir: &Path, found: &mut Vec<(String, u64)>) -> std::io::Result<()> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries {
        let entry = entry?;
        let meta = std::fs::symlink_metadata(entry.path())?;
        if meta.is_dir() {
            walk(base, &entry.path(), found)?;
        } else if meta.is_file() {
            if let Some(name) = entry
                .path()
                .strip_prefix(base)
                .ok()
                .and_then(|relative| relative.to_str())
            {
                let name = name.replace('\\', "/");
                if valid_artifact_name(&name) {
                    found.push((name, meta.len()));
                }
            }
        }
    }
    Ok(())
}

#[paapeos_core::async_trait]
impl ArtifactStore for DirArtifacts {
    async fn append(
        &self,
        key: AttemptKey,
        name: &str,
        offset: u64,
        bytes: &[u8],
    ) -> Result<u64, ArtifactError> {
        let (this, name, bytes) = (self.clone(), name.to_string(), bytes.to_vec());
        tokio::task::spawn_blocking(move || this.append_now(key, &name, offset, &bytes))
            .await
            .map_err(store)?
    }

    async fn finish(
        &self,
        key: AttemptKey,
        name: &str,
        sha256: &str,
    ) -> Result<ArtifactInfo, ArtifactError> {
        let (this, name, sha256) = (self.clone(), name.to_string(), sha256.to_string());
        tokio::task::spawn_blocking(move || this.finish_now(key, &name, &sha256))
            .await
            .map_err(store)?
    }

    async fn list(&self, task: TaskId) -> ProviderResult<Vec<ArtifactInfo>> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.list_now(task))
            .await
            .map_err(unreadable)?
    }

    async fn read(
        &self,
        key: AttemptKey,
        name: &str,
        offset: u64,
        max: usize,
    ) -> ProviderResult<Vec<u8>> {
        let (this, name) = (self.clone(), name.to_string());
        tokio::task::spawn_blocking(move || this.read_now(key, &name, offset, max))
            .await
            .map_err(unreadable)?
    }
}

/// A file in memory: task, generation, name.
type MemoryKey = (u64, u32, String);
/// A file in memory: its bytes, and its digest once complete.
type MemoryFile = (Vec<u8>, Option<String>);

/// Artifacts in memory, lost on restart: for a server without a state file,
/// and for tests.
#[derive(Debug, Default)]
pub struct MemoryArtifacts {
    files: Mutex<BTreeMap<MemoryKey, MemoryFile>>,
}

#[paapeos_core::async_trait]
impl ArtifactStore for MemoryArtifacts {
    async fn append(
        &self,
        key: AttemptKey,
        name: &str,
        offset: u64,
        bytes: &[u8],
    ) -> Result<u64, ArtifactError> {
        checked(name)?;
        let mut files = self.files.lock().map_err(store)?;
        let (data, sum) = files
            .entry((key.task.0, key.generation, name.to_string()))
            .or_default();
        if sum.is_some() {
            return Err(ArtifactError::Complete);
        }
        let have = data.len() as u64;
        let end = offset.saturating_add(bytes.len() as u64);
        if end <= have {
            return Ok(have);
        }
        if offset > have {
            return Err(ArtifactError::Gap { offset, have });
        }
        data.extend_from_slice(missing_part(offset, have, bytes));
        Ok(end)
    }

    async fn finish(
        &self,
        key: AttemptKey,
        name: &str,
        sha256: &str,
    ) -> Result<ArtifactInfo, ArtifactError> {
        checked(name)?;
        let mut files = self.files.lock().map_err(store)?;
        let entry = (key.task.0, key.generation, name.to_string());
        let (data, sum) = files.entry(entry.clone()).or_default();
        if let Some(kept) = sum {
            return if kept == sha256 {
                Ok(ArtifactInfo {
                    generation: key.generation,
                    name: name.to_string(),
                    bytes: data.len() as u64,
                    sha256: Some(kept.clone()),
                })
            } else {
                Err(ArtifactError::Mismatch)
            };
        }
        if hex(&Sha256::digest(data.as_slice())) != sha256 {
            files.remove(&entry);
            return Err(ArtifactError::Mismatch);
        }
        *sum = Some(sha256.to_string());
        Ok(ArtifactInfo {
            generation: key.generation,
            name: name.to_string(),
            bytes: data.len() as u64,
            sha256: Some(sha256.to_string()),
        })
    }

    async fn list(&self, task: TaskId) -> ProviderResult<Vec<ArtifactInfo>> {
        let files = self.files.lock().map_err(unreadable)?;
        Ok(files
            .iter()
            .filter(|((id, _, _), _)| *id == task.0)
            .map(|((_, generation, name), (data, sum))| ArtifactInfo {
                generation: *generation,
                name: name.clone(),
                bytes: data.len() as u64,
                sha256: sum.clone(),
            })
            .collect())
    }

    async fn read(
        &self,
        key: AttemptKey,
        name: &str,
        offset: u64,
        max: usize,
    ) -> ProviderResult<Vec<u8>> {
        let files = self.files.lock().map_err(unreadable)?;
        let Some((data, _)) = files.get(&(key.task.0, key.generation, name.to_string())) else {
            return Err(ProviderError::NotFound("no such artifact".into()));
        };
        let start = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(data.len());
        let end = start.saturating_add(max).min(data.len());
        Ok(data[start..end].to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(generation: u32) -> AttemptKey {
        AttemptKey {
            task: TaskId(7),
            generation,
        }
    }

    async fn contract(store: &dyn ArtifactStore) {
        let content = b"hello, world";
        let sum = hex(&Sha256::digest(content));
        assert_eq!(
            store
                .append(key(1), "out/a.txt", 0, &content[..5])
                .await
                .unwrap(),
            5
        );
        // A resend changes nothing; a gap is refused.
        assert_eq!(
            store
                .append(key(1), "out/a.txt", 0, &content[..5])
                .await
                .unwrap(),
            5
        );
        assert!(matches!(
            store.append(key(1), "out/a.txt", 9, b"x").await,
            Err(ArtifactError::Gap { offset: 9, have: 5 })
        ));
        assert_eq!(
            store
                .append(key(1), "out/a.txt", 5, &content[5..])
                .await
                .unwrap(),
            12
        );
        // A piece the store has only the beginning of (a write cut short)
        // goes on from there.
        let cut = "out/cut.txt";
        store.append(key(1), cut, 0, &content[..3]).await.unwrap();
        let whole = store.append(key(1), cut, 0, &content[..7]).await;
        assert_eq!(whole.unwrap(), 7);
        let next = store.append(key(1), cut, 7, &content[7..]).await;
        assert_eq!(next.unwrap(), 12);
        assert_eq!(store.finish(key(1), cut, &sum).await.unwrap().bytes, 12);
        let info = store.finish(key(1), "out/a.txt", &sum).await.unwrap();
        assert_eq!((info.bytes, info.complete()), (12, true));
        assert_eq!(store.finish(key(1), "out/a.txt", &sum).await.unwrap(), info);
        assert!(matches!(
            store.append(key(1), "out/a.txt", 12, b"more").await,
            Err(ArtifactError::Complete)
        ));
        assert_eq!(
            store.read(key(1), "out/a.txt", 7, 100).await.unwrap(),
            b"world"
        );
        assert_eq!(
            store.read(key(1), "out/a.txt", 0, 5).await.unwrap(),
            b"hello"
        );
        // A wrong digest discards the file.
        store.append(key(2), "b.bin", 0, b"abc").await.unwrap();
        assert!(matches!(
            store.finish(key(2), "b.bin", &"0".repeat(64)).await,
            Err(ArtifactError::Mismatch)
        ));
        assert!(store.read(key(2), "b.bin", 0, 10).await.is_err());
        // An empty file is fine.
        let empty = hex(&Sha256::digest([]));
        assert_eq!(
            store.finish(key(2), "empty", &empty).await.unwrap().bytes,
            0
        );
        let all = store.list(TaskId(7)).await.unwrap();
        let names: Vec<(u32, &str)> = all
            .iter()
            .map(|a| (a.generation, a.name.as_str()))
            .collect();
        assert_eq!(names, [(1, "out/a.txt"), (1, "out/cut.txt"), (2, "empty")]);
        assert!(store.list(TaskId(8)).await.unwrap().is_empty());
        for bad in ["../x", "/etc/passwd", ".x"] {
            assert!(store.append(key(1), bad, 0, b"x").await.is_err());
            assert!(store.read(key(1), bad, 0, 1).await.is_err());
        }
    }

    #[tokio::test]
    async fn memory_keeps_the_contract() {
        contract(&MemoryArtifacts::default()).await;
    }

    #[tokio::test]
    async fn a_directory_keeps_the_contract_and_survives_a_reopen() {
        let root = std::env::temp_dir().join(format!("paapeos-artifacts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        contract(&DirArtifacts::new(root.clone())).await;
        let again = DirArtifacts::new(root.clone());
        assert_eq!(again.list(TaskId(7)).await.unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(&root);
    }
}
