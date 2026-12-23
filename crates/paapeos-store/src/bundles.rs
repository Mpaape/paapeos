//! Where the pool's input bundles are kept: a directory beside the state
//! file, or memory.
//!
//! On disk, the bundle of digest `sha256:<hex>` is `sha256-<hex>.tar` once
//! it is complete, and `sha256-<hex>.part` while its pieces arrive; when it
//! was last used is the file's modification time. A name comes only from a
//! [`Digest`], which is 64 hexadecimal digits.

use paapeos_core::pool::{BundleError, BundleInfo, BundleStore, Digest};
use paapeos_core::ports::{ProviderError, ProviderResult};
use sha2::Digest as _;
use sha2::Sha256;
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Largest bundle kept in memory: 64 MiB.
const MEMORY_BUNDLE_BYTES: u64 = 64 << 20;
/// Most bytes of bundles kept in memory: 256 MiB.
const MEMORY_TOTAL_BYTES: u64 = 256 << 20;

fn store(error: impl std::fmt::Display) -> BundleError {
    BundleError::Store(error.to_string())
}

fn unreadable(error: impl std::fmt::Display) -> ProviderError {
    ProviderError::Unreachable(format!("bundle store: {error}"))
}

fn missing() -> ProviderError {
    ProviderError::NotFound("no such bundle".into())
}

fn hex(digest: &[u8]) -> String {
    use std::fmt::Write as _;
    digest.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// What of a piece at `offset` a file of `have` bytes does not have yet.
pub(crate) fn missing_part(offset: u64, have: u64, bytes: &[u8]) -> &[u8] {
    usize::try_from(have.saturating_sub(offset))
        .ok()
        .and_then(|known| bytes.get(known..))
        .unwrap_or_default()
}

/// Bundles in a directory.
#[derive(Debug, Clone)]
pub struct DirBundles {
    root: PathBuf,
    /// One piece is checked against the file's size and written at a time,
    /// and none while a bundle is checked against its digest.
    writing: Arc<Mutex<()>>,
}

impl DirBundles {
    /// Bundles under `root`, created when first written.
    #[must_use]
    pub fn new(root: PathBuf) -> DirBundles {
        DirBundles {
            root,
            writing: Arc::default(),
        }
    }

    fn complete(&self, digest: &Digest) -> PathBuf {
        self.root
            .join(format!("sha256-{}.tar", digest.sha256_hex()))
    }

    fn part(&self, digest: &Digest) -> PathBuf {
        self.root
            .join(format!("sha256-{}.part", digest.sha256_hex()))
    }

    fn append_now(&self, digest: &Digest, offset: u64, bytes: &[u8]) -> Result<u64, BundleError> {
        let _writing = self.writing.lock().map_err(store)?;
        if self.complete(digest).exists() {
            return Err(BundleError::Complete);
        }
        std::fs::create_dir_all(&self.root).map_err(store)?;
        let path = self.part(digest);
        let have = match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => meta.len(),
            Ok(_) => return Err(BundleError::Store("not a regular file".into())),
            Err(_) => 0,
        };
        let end = offset.saturating_add(bytes.len() as u64);
        if end <= have && !bytes.is_empty() {
            // A piece sent again after its answer was lost.
            return Ok(have);
        }
        if offset > have && !bytes.is_empty() {
            return Err(BundleError::Gap { offset, have });
        }
        // A write cut short (a full disk, a crash) leaves part of a piece:
        // the piece sent again goes on from there.
        let bytes = missing_part(offset, have, bytes);
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(store)?;
        file.write_all(bytes).map_err(store)?;
        Ok(have + bytes.len() as u64)
    }

    fn finish_now(&self, digest: &Digest) -> Result<BundleInfo, BundleError> {
        let _writing = self.writing.lock().map_err(store)?;
        if let Some(info) = self.stat_now(digest).map_err(store)? {
            if info.complete {
                return Ok(info);
            }
        }
        let path = self.part(digest);
        let mut file = std::fs::File::open(&path).map_err(store)?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let read = file.read(&mut buffer).map_err(store)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        drop(file);
        if digest.verify_sha256(&hex(&hasher.finalize())).is_err() {
            let _ = std::fs::remove_file(&path);
            return Err(BundleError::Mismatch);
        }
        std::fs::rename(&path, self.complete(digest)).map_err(store)?;
        self.stat_now(digest)
            .map_err(store)?
            .ok_or_else(|| store("the bundle is gone"))
    }

    fn stat_now(&self, digest: &Digest) -> ProviderResult<Option<BundleInfo>> {
        for (path, complete) in [(self.complete(digest), true), (self.part(digest), false)] {
            let meta = match std::fs::symlink_metadata(path) {
                Ok(meta) if meta.is_file() => meta,
                Ok(_) => return Err(unreadable("not a regular file")),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(unreadable(error)),
            };
            let used_unix = meta
                .modified()
                .map_err(unreadable)?
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_secs());
            return Ok(Some(BundleInfo {
                digest: digest.clone(),
                bytes: meta.len(),
                complete,
                used_unix,
            }));
        }
        Ok(None)
    }

    fn read_now(&self, digest: &Digest, offset: u64, max: usize) -> ProviderResult<Vec<u8>> {
        let mut file = match std::fs::File::open(self.complete(digest)) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(missing()),
            Err(error) => return Err(unreadable(error)),
        };
        file.seek(SeekFrom::Start(offset)).map_err(unreadable)?;
        let mut out = Vec::with_capacity(max.min(1 << 20));
        file.take(max as u64)
            .read_to_end(&mut out)
            .map_err(unreadable)?;
        Ok(out)
    }

    fn touch_now(&self, digest: &Digest, used_unix: u64) -> ProviderResult<()> {
        let at = UNIX_EPOCH + Duration::from_secs(used_unix);
        for path in [self.complete(digest), self.part(digest)] {
            match std::fs::OpenOptions::new().append(true).open(path) {
                Ok(file) => return file.set_modified(at).map_err(unreadable),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(unreadable(error)),
            }
        }
        Ok(())
    }

    fn delete_now(&self, digest: &Digest) -> ProviderResult<bool> {
        let mut found = false;
        for path in [self.complete(digest), self.part(digest)] {
            match std::fs::remove_file(path) {
                Ok(()) => found = true,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(unreadable(error)),
            }
        }
        Ok(found)
    }

    fn list_now(&self) -> ProviderResult<Vec<BundleInfo>> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(unreadable(error)),
        };
        let mut digests = std::collections::BTreeSet::new();
        for entry in entries {
            let name = entry.map_err(unreadable)?.file_name();
            let digest = name
                .to_str()
                .and_then(|name| name.strip_prefix("sha256-"))
                .and_then(|name| {
                    name.strip_suffix(".tar")
                        .or_else(|| name.strip_suffix(".part"))
                })
                .and_then(|hex| format!("sha256:{hex}").parse::<Digest>().ok());
            digests.extend(digest);
        }
        let mut all = Vec::new();
        for digest in digests {
            all.extend(self.stat_now(&digest)?);
        }
        Ok(all)
    }

    /// Runs `work` off the threads that answer requests.
    async fn blocking<T: Send + 'static, E: Send + 'static>(
        &self,
        work: impl FnOnce(DirBundles) -> Result<T, E> + Send + 'static,
        failed: impl FnOnce(tokio::task::JoinError) -> E,
    ) -> Result<T, E> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || work(this))
            .await
            .map_err(failed)?
    }
}

#[paapeos_core::async_trait]
impl BundleStore for DirBundles {
    async fn append(&self, digest: &Digest, offset: u64, bytes: &[u8]) -> Result<u64, BundleError> {
        let (digest, bytes) = (digest.clone(), bytes.to_vec());
        self.blocking(move |this| this.append_now(&digest, offset, &bytes), store)
            .await
    }

    async fn finish(&self, digest: &Digest) -> Result<BundleInfo, BundleError> {
        let digest = digest.clone();
        self.blocking(move |this| this.finish_now(&digest), store)
            .await
    }

    async fn stat(&self, digest: &Digest) -> ProviderResult<Option<BundleInfo>> {
        let digest = digest.clone();
        self.blocking(move |this| this.stat_now(&digest), unreadable)
            .await
    }

    async fn read(&self, digest: &Digest, offset: u64, max: usize) -> ProviderResult<Vec<u8>> {
        let digest = digest.clone();
        self.blocking(move |this| this.read_now(&digest, offset, max), unreadable)
            .await
    }

    async fn touch(&self, digest: &Digest, used_unix: u64) -> ProviderResult<()> {
        let digest = digest.clone();
        self.blocking(move |this| this.touch_now(&digest, used_unix), unreadable)
            .await
    }

    async fn delete(&self, digest: &Digest) -> ProviderResult<bool> {
        let digest = digest.clone();
        self.blocking(move |this| this.delete_now(&digest), unreadable)
            .await
    }

    async fn list(&self) -> ProviderResult<Vec<BundleInfo>> {
        self.blocking(|this| this.list_now(), unreadable).await
    }
}

/// A bundle in memory.
#[derive(Debug, Default)]
struct MemoryBundle {
    data: Vec<u8>,
    complete: bool,
    used_unix: u64,
}

impl MemoryBundle {
    fn info(&self, digest: &Digest) -> BundleInfo {
        BundleInfo {
            digest: digest.clone(),
            bytes: self.data.len() as u64,
            complete: self.complete,
            used_unix: self.used_unix,
        }
    }
}

/// Bundles in memory, lost on restart: for a server without a state file,
/// and for tests. It keeps only small ones.
#[derive(Debug, Default)]
pub struct MemoryBundles {
    bundles: Mutex<BTreeMap<Digest, MemoryBundle>>,
}

#[paapeos_core::async_trait]
impl BundleStore for MemoryBundles {
    async fn append(&self, digest: &Digest, offset: u64, bytes: &[u8]) -> Result<u64, BundleError> {
        let mut bundles = self.bundles.lock().map_err(store)?;
        let total: u64 = bundles.values().map(|b| b.data.len() as u64).sum();
        let (have, complete) = bundles
            .get(digest)
            .map_or((0, false), |b| (b.data.len() as u64, b.complete));
        if complete {
            return Err(BundleError::Complete);
        }
        let end = offset.saturating_add(bytes.len() as u64);
        if !bytes.is_empty() {
            if end <= have {
                return Ok(have);
            }
            if offset > have {
                return Err(BundleError::Gap { offset, have });
            }
            if end > MEMORY_BUNDLE_BYTES {
                return Err(BundleError::TooLarge {
                    most: MEMORY_BUNDLE_BYTES,
                });
            }
            if total + (end - have) > MEMORY_TOTAL_BYTES {
                return Err(BundleError::TooLarge {
                    most: MEMORY_TOTAL_BYTES,
                });
            }
        }
        let bundle = bundles.entry(digest.clone()).or_default();
        bundle
            .data
            .extend_from_slice(missing_part(offset, have, bytes));
        bundle.used_unix = now();
        Ok(bundle.data.len() as u64)
    }

    async fn finish(&self, digest: &Digest) -> Result<BundleInfo, BundleError> {
        let mut bundles = self.bundles.lock().map_err(store)?;
        let Some(bundle) = bundles.get_mut(digest) else {
            return Err(store("nothing of this bundle arrived"));
        };
        if !bundle.complete {
            if digest
                .verify_sha256(&hex(&Sha256::digest(&bundle.data)))
                .is_err()
            {
                bundles.remove(digest);
                return Err(BundleError::Mismatch);
            }
            bundle.complete = true;
        }
        Ok(bundle.info(digest))
    }

    async fn stat(&self, digest: &Digest) -> ProviderResult<Option<BundleInfo>> {
        let bundles = self.bundles.lock().map_err(unreadable)?;
        Ok(bundles.get(digest).map(|bundle| bundle.info(digest)))
    }

    async fn read(&self, digest: &Digest, offset: u64, max: usize) -> ProviderResult<Vec<u8>> {
        let bundles = self.bundles.lock().map_err(unreadable)?;
        let Some(bundle) = bundles.get(digest).filter(|bundle| bundle.complete) else {
            return Err(missing());
        };
        let start = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(bundle.data.len());
        let end = start.saturating_add(max).min(bundle.data.len());
        Ok(bundle.data[start..end].to_vec())
    }

    async fn touch(&self, digest: &Digest, used_unix: u64) -> ProviderResult<()> {
        let mut bundles = self.bundles.lock().map_err(unreadable)?;
        if let Some(bundle) = bundles.get_mut(digest) {
            bundle.used_unix = used_unix;
        }
        Ok(())
    }

    async fn delete(&self, digest: &Digest) -> ProviderResult<bool> {
        let mut bundles = self.bundles.lock().map_err(unreadable)?;
        Ok(bundles.remove(digest).is_some())
    }

    async fn list(&self) -> ProviderResult<Vec<BundleInfo>> {
        let bundles = self.bundles.lock().map_err(unreadable)?;
        Ok(bundles
            .iter()
            .map(|(digest, bundle)| bundle.info(digest))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(content: &[u8]) -> Digest {
        format!("sha256:{}", hex(&Sha256::digest(content)))
            .parse()
            .unwrap()
    }

    async fn contract(store: &dyn BundleStore) {
        let content = b"hello, world";
        let name = digest(content);
        assert_eq!(store.stat(&name).await.unwrap(), None);
        assert_eq!(store.append(&name, 0, &content[..5]).await.unwrap(), 5);
        // A resend changes nothing; a gap is refused.
        assert_eq!(store.append(&name, 0, &content[..5]).await.unwrap(), 5);
        assert!(matches!(
            store.append(&name, 9, b"x").await,
            Err(BundleError::Gap { offset: 9, have: 5 })
        ));
        // A piece the store has only the beginning of goes on from there.
        assert_eq!(store.append(&name, 3, &content[3..7]).await.unwrap(), 7);
        // What is not complete is not read.
        assert!(!store.stat(&name).await.unwrap().unwrap().complete);
        assert!(store.read(&name, 0, 10).await.is_err());
        assert_eq!(store.append(&name, 7, &content[7..]).await.unwrap(), 12);
        let info = store.finish(&name).await.unwrap();
        assert_eq!((info.bytes, info.complete), (12, true));
        assert_eq!(store.finish(&name).await.unwrap(), info);
        assert!(matches!(
            store.append(&name, 12, b"more").await,
            Err(BundleError::Complete)
        ));
        assert_eq!(store.read(&name, 7, 100).await.unwrap(), b"world");
        assert_eq!(store.read(&name, 0, 5).await.unwrap(), b"hello");
        assert!(store.read(&name, 12, 5).await.unwrap().is_empty());
        store.touch(&name, 1_000_000).await.unwrap();
        assert_eq!(
            store.stat(&name).await.unwrap().unwrap().used_unix,
            1_000_000
        );
        // A wrong digest discards what arrived.
        let wrong = digest(b"something else");
        store.append(&wrong, 0, b"abc").await.unwrap();
        assert!(matches!(
            store.finish(&wrong).await,
            Err(BundleError::Mismatch)
        ));
        assert_eq!(store.stat(&wrong).await.unwrap(), None);
        // An empty bundle is fine, and one half sent is listed.
        let empty = digest(b"");
        store.append(&empty, 0, b"").await.unwrap();
        assert_eq!(store.finish(&empty).await.unwrap().bytes, 0);
        let half = digest(b"half");
        store.append(&half, 0, b"ha").await.unwrap();
        let listed: Vec<(Digest, bool)> = store
            .list()
            .await
            .unwrap()
            .into_iter()
            .map(|b| (b.digest, b.complete))
            .collect();
        let mut expected = vec![(name, true), (empty.clone(), true), (half.clone(), false)];
        expected.sort();
        assert_eq!(listed, expected);
        assert!(store.delete(&half).await.unwrap());
        assert!(!store.delete(&half).await.unwrap());
        assert!(store.delete(&empty).await.unwrap());
        store.touch(&empty, 5).await.unwrap();
        assert_eq!(store.stat(&empty).await.unwrap(), None);
    }

    #[tokio::test]
    async fn memory_bundles_keep_the_contract() {
        contract(&MemoryBundles::default()).await;
    }

    #[tokio::test]
    async fn memory_bundles_refuse_large_ones() {
        let store = MemoryBundles::default();
        let name = digest(b"large");
        let piece = vec![0u8; 1 << 20];
        for n in 0..MEMORY_BUNDLE_BYTES >> 20 {
            store.append(&name, n << 20, &piece).await.unwrap();
        }
        assert!(matches!(
            store.append(&name, MEMORY_BUNDLE_BYTES, &piece).await,
            Err(BundleError::TooLarge { .. })
        ));
    }

    /// The last piece sent again while its first copy is still checked.
    #[test]
    fn a_bundle_finished_twice_at_once_is_complete_for_both() {
        let root =
            std::env::temp_dir().join(format!("paapeos-bundles-twice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = DirBundles::new(root.clone());
        let content = vec![7u8; 4 << 20];
        let name = digest(&content);
        store.append_now(&name, 0, &content).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| assert!(store.finish_now(&name).unwrap().complete));
            }
        });
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_directory_of_bundles_keeps_the_contract_and_survives_a_reopen() {
        let root = std::env::temp_dir().join(format!("paapeos-bundles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        contract(&DirBundles::new(root.clone())).await;
        let again = DirBundles::new(root.clone());
        let kept = again.list().await.unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].bytes, kept[0].used_unix), (12, 1_000_000));
        assert_eq!(
            again.read(&kept[0].digest, 0, 100).await.unwrap(),
            b"hello, world"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
