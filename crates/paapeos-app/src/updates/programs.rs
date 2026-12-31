//! Programs the server keeps for the house's devices (ADR 59): an operator
//! chooses one of an index, its files are downloaded and checked once, and
//! every device of the house takes them from the server. From then on it is
//! an item of the engine, with its own version and its own decisions.
//!
//! The record in the state store is what counts. It is written last, in one
//! put, so that a server stopped at any moment still has the version its
//! record names; [`Programs::sweep`] removes what no record does.

use super::{actions, refused, unavailable, Looks, Offered, Updates};
use crate::screens::programs::{Place, Reader, CLIENTS};
use crate::screens::{updates as screen, Texts};
use paapeos_core::apps::Version;
use paapeos_core::model::{Principal, WorkloadRef};
use paapeos_core::ports::{ProviderError, ProviderResult, StateStore};
use paapeos_core::presentation::ui::{Block, Screen};
use paapeos_core::sections::is_slug;
use paapeos_core::updates::index::{Entry, EntryKind, Fit, Offer, OfferFile, Offers, PROJECT};
use paapeos_core::updates::view::{Refusal, RefusalKind};
use paapeos_core::updates::{
    FileAt, IndexFailure, IndexPlace, Indexes, Installed, InstalledItem, Inventory, ItemHealth,
    ItemKind, ItemRef, Traits, Updater,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Where what is kept is recorded, by the program's key.
const KEPT_PREFIX: &str = "updates.kept/";
/// How the directory of a version still being downloaded begins.
const INCOMING: &str = ".incoming-";
/// Who reports programs, in an [`ItemRef`].
pub(super) const SOURCE: &str = "programs";
/// Why nothing can be kept without a directory.
const NO_DIRECTORY: &str =
    "this server has nowhere to keep programs: set [state] path, and they are kept beside it";

/// One file of a kept version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptFile {
    /// What it runs on.
    pub platform: String,
    /// Its name, a plain one.
    pub name: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its SHA-256, 64 lower-case hexadecimal digits.
    pub sha256: String,
}

/// One version whose files are on the disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptVersion {
    /// The version.
    pub version: Version,
    /// The entry it was, [exactly](Entry::exact).
    pub exact: String,
    /// A page about it.
    #[serde(default)]
    pub page: Option<String>,
    /// Its files.
    pub files: Vec<KeptFile>,
}

/// One program the server keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// The id of the index it came from.
    pub index: String,
    /// The address that index was read from.
    pub address: String,
    /// Its key.
    pub key: String,
    /// Its name in English.
    pub name: String,
    /// The version offered.
    #[serde(flatten)]
    pub now: KeptVersion,
    /// The version offered before, whose files are still here.
    #[serde(default)]
    pub previous: Option<KeptVersion>,
}

impl Kept {
    fn item(&self) -> ItemRef {
        ItemRef::new(ItemKind::Program, SOURCE, &self.index, &self.key, None)
    }

    /// What is offered of it to who may act (`acts`), or may not.
    fn offer(&self, acts: bool) -> Offer {
        let page = self
            .now
            .page
            .clone()
            .filter(|page| !super::keeps_page(&self.index, &self.address, page, acts));
        Offer {
            key: self.key.clone(),
            name: self.name.clone(),
            index: self.index.clone(),
            version: self.now.version.clone(),
            page,
            files: self
                .now
                .files
                .iter()
                .map(|file| OfferFile {
                    platform: file.platform.clone(),
                    name: file.name.clone(),
                    url: format!(
                        "/api/v1/updates/programs/{}/files/{}",
                        self.key, file.platform
                    ),
                    size: file.size,
                    sha256: file.sha256.clone(),
                })
                .collect(),
        }
    }
}

fn disk(error: std::io::Error) -> Refusal {
    unavailable("the directory of programs", error)
}

fn not_kept(key: &str) -> Refusal {
    refused(
        RefusalKind::NotFound,
        format!("no program {key:?} is kept here"),
    )
}

fn not_taken(failure: IndexFailure) -> Refusal {
    let kind = match failure {
        IndexFailure::Unreachable(_) => RefusalKind::Unavailable,
        _ => RefusalKind::Invalid,
    };
    refused(kind, failure.to_string())
}

/// Makes `path`, for the server's account only.
async fn make_directory(path: &Path) -> Result<(), Refusal> {
    let mut builder = tokio::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(path).await.map_err(disk)
}

/// Removes the directory `path` and all it holds; one that is not there is
/// removed already.
async fn remove_directory(path: &Path) -> Result<(), Refusal> {
    match tokio::fs::remove_dir_all(path).await {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(disk(error)),
        _ => Ok(()),
    }
}

/// The names in the directory `path`; none when it is not there.
async fn names_in(path: &Path) -> Result<Vec<std::ffi::OsString>, Refusal> {
    let mut names = Vec::new();
    let mut entries = match tokio::fs::read_dir(path).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(names),
        Err(error) => return Err(disk(error)),
    };
    while let Some(entry) = entries.next_entry().await.map_err(disk)? {
        names.push(entry.file_name());
    }
    Ok(names)
}

/// `entry` as it will be recorded: each file under the last name of its
/// address, which must be a plain one, and no other file's.
fn version_of(entry: &Entry) -> Result<KeptVersion, Refusal> {
    let mut taken = BTreeSet::new();
    let mut files = Vec::with_capacity(entry.files.len());
    for file in &entry.files {
        let path = file.url.split(['?', '#']).next().unwrap_or_default();
        let name = path.rsplit('/').next().unwrap_or_default();
        // Two names that differ only in case are one file on some systems.
        if !WorkloadRef::is_part(name) || !taken.insert(name.to_ascii_lowercase()) {
            return Err(refused(
                RefusalKind::Invalid,
                format!(
                    "the file of {} for {} has no plain name of its own at the end of its address",
                    entry.key, file.platform
                ),
            ));
        }
        files.push(KeptFile {
            platform: file.platform.clone(),
            name: name.to_string(),
            size: file.size,
            sha256: file.sha256.clone(),
        });
    }
    Ok(KeptVersion {
        version: entry.version.clone(),
        exact: entry.exact(),
        page: entry.page.clone(),
        files,
    })
}

/// Whether `offered` is a program this server may keep, and if not why.
fn keepable(offered: &Offered) -> Result<(), Refusal> {
    let entry = &offered.entry;
    if entry.kind != EntryKind::Program {
        return Err(refused(
            RefusalKind::Invalid,
            format!("{} is an app, not a program", entry.key),
        ));
    }
    if offered.is_server() {
        return Err(refused(
            RefusalKind::Invalid,
            "that is this server itself, which is not kept for devices",
        ));
    }
    if offered.fit != Fit::Fits {
        return Err(refused(
            RefusalKind::Conflict,
            format!(
                "{} {} does not work with this version of paapeOS",
                entry.key, entry.version
            ),
        ));
    }
    Ok(())
}

/// The programs kept, over the state store and a directory beside it.
pub struct Programs {
    state: Arc<dyn StateStore>,
    looks: Looks,
    indexes: Option<Arc<dyn Indexes>>,
    directory: Option<PathBuf>,
    /// One change of the records and the files at a time.
    writing: tokio::sync::Mutex<()>,
    /// Whether the project's releases could not be reached for the client
    /// this server keeps by itself.
    away: AtomicBool,
    /// The downloads of each place that is not signed in, by the minute and
    /// by the hour.
    asked: [crate::Throttle; 2],
}

/// How often one place that is not signed in may download a client.
const DOWNLOADS: [crate::ActionLimit; 2] = [
    crate::ActionLimit {
        burst: 6,
        window: Duration::from_secs(60),
    },
    crate::ActionLimit {
        burst: 30,
        window: Duration::from_secs(3600),
    },
];

impl Programs {
    /// Over the records in `state`, what the `looks` found, the port that
    /// reads the files `indexes` list, and the `directory` they are kept in;
    /// without one, nothing can be kept.
    #[must_use]
    pub fn new(
        state: Arc<dyn StateStore>,
        looks: Looks,
        indexes: Option<Arc<dyn Indexes>>,
        directory: Option<PathBuf>,
    ) -> Programs {
        Programs {
            state,
            looks,
            indexes,
            directory,
            writing: tokio::sync::Mutex::new(()),
            away: AtomicBool::new(false),
            asked: Default::default(),
        }
    }

    /// Whether `place`, where nobody is signed in, may download a client
    /// once more: 6 times a minute and 30 an hour.
    #[must_use]
    pub fn may_download(&self, place: &str) -> bool {
        self.may_download_at(place, Instant::now())
    }

    pub(super) fn may_download_at(&self, place: &str, now: Instant) -> bool {
        self.asked
            .iter()
            .zip(DOWNLOADS)
            .all(|(asked, limit)| asked.admit(place, limit, now) == crate::Admission::Allowed)
    }

    /// Whether there is somewhere to keep programs.
    #[must_use]
    pub fn can_keep(&self) -> bool {
        self.directory.is_some()
    }

    fn directory(&self) -> Result<&Path, Refusal> {
        self.directory
            .as_deref()
            .ok_or_else(|| refused(RefusalKind::Conflict, NO_DIRECTORY))
    }

    // ---- the records ------------------------------------------------------

    /// The record of `key`; `None` for what is not kept, and for what is no
    /// key at all.
    async fn kept(&self, key: &str) -> Result<Option<Kept>, Refusal> {
        if !is_slug(key) {
            return Ok(None);
        }
        match self.state.get(&format!("{KEPT_PREFIX}{key}")).await {
            Ok(Some(bytes)) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| unavailable("the state store holds an unreadable record", e)),
            Ok(None) => Ok(None),
            Err(error) => Err(unavailable("the state store", error)),
        }
    }

    async fn every(&self) -> Result<Vec<Kept>, Refusal> {
        let keys = self
            .state
            .keys(KEPT_PREFIX)
            .await
            .map_err(|error| unavailable("the state store", error))?;
        let mut all = Vec::with_capacity(keys.len());
        for key in keys {
            all.extend(self.kept(&key[KEPT_PREFIX.len()..]).await?);
        }
        Ok(all)
    }

    async fn record(&self, kept: &Kept) -> Result<(), Refusal> {
        let bytes = serde_json::to_vec(kept).map_err(|e| unavailable("encoding", e))?;
        self.state
            .put(&format!("{KEPT_PREFIX}{}", kept.key), bytes)
            .await
            .map_err(|error| unavailable("the state store", error))
    }

    // ---- what devices read ------------------------------------------------

    /// What the house's devices are offered. A page on the host of an index
    /// that is not the project's is for who may act (`acts`) alone.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read.
    pub async fn offers(&self, acts: bool) -> Result<Offers, Refusal> {
        let kept = self.every().await?;
        Ok(Offers {
            programs: kept.iter().map(|kept| kept.offer(acts)).collect(),
        })
    }

    /// The offer of the program `key`, as [`offers`](Self::offers) gives it.
    ///
    /// # Errors
    ///
    /// `not_found` when it is not kept; `unavailable` when the state store
    /// cannot be read.
    pub async fn offer(&self, key: &str, acts: bool) -> Result<Offer, Refusal> {
        let kept = self.kept(key).await?.ok_or_else(|| not_kept(key))?;
        Ok(kept.offer(acts))
    }

    /// Where the file of `key` for `platform` is, and what it is. Both are
    /// looked up in the record: neither becomes part of a path.
    ///
    /// # Errors
    ///
    /// `not_found` when the program is not kept or has no such platform;
    /// `unavailable` when the state store cannot be read.
    pub async fn file(&self, key: &str, platform: &str) -> Result<(PathBuf, KeptFile), Refusal> {
        let kept = self.kept(key).await?.ok_or_else(|| not_kept(key))?;
        let file = kept
            .now
            .files
            .iter()
            .find(|file| file.platform == platform)
            .ok_or_else(|| {
                refused(
                    RefusalKind::NotFound,
                    format!("{key} has no file for {platform:?}"),
                )
            })?;
        let path = self.home(&kept.key)?.join(kept.now.version.to_string());
        Ok((path.join(&file.name), file.clone()))
    }

    // ---- the files --------------------------------------------------------

    /// Where the versions of `key`, a key an index gave, are.
    fn home(&self, key: &str) -> Result<PathBuf, Refusal> {
        Ok(self.directory()?.join(key))
    }

    /// Whether every file of `version` is there with its size.
    async fn present(&self, key: &str, version: &KeptVersion) -> bool {
        let Ok(home) = self.home(key) else {
            return false;
        };
        let place = home.join(version.version.to_string());
        for file in &version.files {
            match tokio::fs::symlink_metadata(place.join(&file.name)).await {
                Ok(found) if found.is_file() && found.len() == file.size => {}
                _ => return false,
            }
        }
        true
    }

    /// Downloads what `offered` lists, checks it, and offers it from then on
    /// instead of what `before` does. On any failure both the record and the
    /// files it names stay as they were.
    async fn fetch(&self, before: Option<Kept>, offered: &Offered) -> Result<Kept, Refusal> {
        let indexes = self
            .indexes
            .as_ref()
            .ok_or_else(|| refused(RefusalKind::Unavailable, "nothing here reads indexes"))?;
        let entry = &offered.entry;
        let now = version_of(entry)?;
        let home = self.home(&entry.key)?;
        let incoming = home.join(format!("{INCOMING}{}", now.version));
        let place = home.join(now.version.to_string());
        remove_directory(&incoming).await?;
        make_directory(&incoming).await?;
        let saved = async {
            for (file, kept) in entry.files.iter().zip(&now.files) {
                indexes
                    .save(&FileAt::from(file), &incoming.join(&kept.name))
                    .await
                    .map_err(not_taken)?;
            }
            // Only what no record names, or what is no longer whole, is
            // there: a version that is whole is not downloaded again.
            remove_directory(&place).await?;
            tokio::fs::rename(&incoming, &place).await.map_err(disk)
        }
        .await;
        if let Err(refusal) = saved {
            if let Err(error) = remove_directory(&incoming).await {
                tracing::warn!(%error, "[updates]: an unfinished download was not removed");
            }
            return Err(refusal);
        }
        let previous = before.and_then(|before| {
            if before.now.version.to_string() == now.version.to_string() {
                before.previous
            } else {
                Some(before.now)
            }
        });
        let kept = Kept {
            index: offered.index.clone(),
            address: offered.address.clone(),
            key: entry.key.clone(),
            name: entry.name.clone(),
            now,
            previous,
        };
        self.record(&kept).await?;
        self.tidy_or_warn(&kept).await;
        Ok(kept)
    }

    /// Removes from the directory of `kept` all but the two versions its
    /// record names.
    async fn tidy(&self, kept: &Kept) -> Result<(), Refusal> {
        let named: BTreeSet<String> = std::iter::once(&kept.now)
            .chain(&kept.previous)
            .map(|version| version.version.to_string())
            .collect();
        let home = self.home(&kept.key)?;
        for name in names_in(&home).await? {
            if !name.to_str().is_some_and(|name| named.contains(name)) {
                remove_directory(&home.join(name)).await?;
            }
        }
        Ok(())
    }

    /// What is left over does no harm, and the next start removes it.
    async fn tidy_or_warn(&self, kept: &Kept) {
        if let Err(error) = self.tidy(kept).await {
            tracing::warn!(key = kept.key, %error, "[updates]: old files of a program were not removed");
        }
    }

    /// Removes what a stopped server left: downloads it did not finish, and
    /// versions and programs no record names. To be called at start, before
    /// [`Updates::recover`].
    ///
    /// # Errors
    ///
    /// When the state store or the directory cannot be read; then nothing
    /// that may be named is removed.
    pub async fn sweep(&self) -> Result<(), Refusal> {
        let Some(directory) = &self.directory else {
            return Ok(());
        };
        let _one = self.writing.lock().await;
        let kept: BTreeMap<String, Kept> = self
            .every()
            .await?
            .into_iter()
            .map(|kept| (kept.key.clone(), kept))
            .collect();
        for name in names_in(directory).await? {
            match name.to_str().and_then(|name| kept.get(name)) {
                Some(kept) => self.tidy(kept).await?,
                None => remove_directory(&directory.join(name)).await?,
            }
        }
        Ok(())
    }

    // ---- changing ---------------------------------------------------------

    async fn keep(&self, index: &str, key: &str) -> Result<Kept, Refusal> {
        self.directory()?;
        let _one = self.writing.lock().await;
        let offered = self.looks.offered(index, key).await?;
        keepable(&offered)?;
        let before = self.kept(key).await?;
        if let Some(kept) = &before {
            let conflict = |message| Err(refused(RefusalKind::Conflict, message));
            if kept.index != offered.index || kept.address != offered.address {
                return conflict(format!(
                    "{key} is kept from the index {} at {}: forget that one first",
                    kept.index,
                    super::told_address(&kept.index, &kept.address, true)
                ));
            }
            // Without its files there is nothing to update: a run does not
            // start on what is not whole, so what is offered now is taken.
            if self.present(key, &kept.now).await {
                if kept.now.exact == offered.entry.exact() {
                    return Ok(kept.clone());
                }
                return conflict(format!(
                    "{key} is kept already, at {}: update its item {}",
                    kept.now.version,
                    kept.item()
                ));
            }
        }
        self.fetch(before, &offered).await
    }

    /// Keeps the project's own program `key` at this server's version, for
    /// the devices that have none yet, without anybody asking (ADR 86). What
    /// an operator chose stays as it is: another index's, or a newer one.
    /// Answers whether it was downloaded now.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: nowhere to keep it, the release cannot be reached or
    /// is not signed, or it has no such program at this version.
    pub async fn keep_own(&self, key: &str) -> Result<bool, Refusal> {
        self.directory()?;
        let version = self.looks.server().cloned().ok_or_else(|| {
            refused(
                RefusalKind::Conflict,
                "this server's version cannot be read",
            )
        })?;
        let _one = self.writing.lock().await;
        let before = self.kept(key).await?;
        if let Some(kept) = &before {
            let own = kept.index == PROJECT && kept.now.version <= version;
            if !own || (kept.now.version == version && self.present(key, &kept.now).await) {
                return Ok(false);
            }
        }
        let indexes = self
            .indexes
            .as_ref()
            .ok_or_else(|| refused(RefusalKind::Unavailable, "nothing here reads indexes"))?;
        let place = IndexPlace::Release {
            version: version.to_string(),
        };
        let read = match indexes.read(&place).await {
            // A mirror may hold the last index alone: the entry is taken
            // only at this very version.
            Err(IndexFailure::Unreachable(_)) => indexes.read(&IndexPlace::Project).await,
            read => read,
        };
        self.away.store(
            matches!(read, Err(IndexFailure::Unreachable(_))),
            Ordering::Relaxed,
        );
        let read = read.map_err(not_taken)?;
        let entry = read
            .index
            .entry(key)
            .filter(|entry| entry.version == version)
            .cloned()
            .ok_or_else(|| {
                refused(
                    RefusalKind::NotFound,
                    format!("the project's index has no {key} {version}"),
                )
            })?;
        let offered = Offered {
            fit: Fit::Fits,
            index: read.index.id,
            address: read.address,
            trust: read.trust,
            entry,
        };
        keepable(&offered)?;
        self.fetch(before, &offered).await.map(|_| true)
    }

    /// Whether the last try at [`keep_own`](Self::keep_own) found no way to
    /// the project's releases.
    #[must_use]
    pub fn releases_away(&self) -> bool {
        self.away.load(Ordering::Relaxed)
    }

    async fn forget(&self, key: &str) -> Result<(), Refusal> {
        let _one = self.writing.lock().await;
        let kept = self.kept(key).await?.ok_or_else(|| not_kept(key))?;
        self.state
            .delete(&format!("{KEPT_PREFIX}{}", kept.key))
            .await
            .map_err(|error| unavailable("the state store", error))?;
        let removed = match self.home(&kept.key) {
            Ok(home) => remove_directory(&home).await,
            Err(_) => Ok(()),
        };
        if let Err(error) = removed {
            tracing::warn!(key, %error, "[updates]: the files of a forgotten program are removed at the next start");
        }
        Ok(())
    }

    /// Makes `item` be `target`: the version before, still here, or the one
    /// its own index offers now.
    async fn change(&self, item: &ItemRef, target: &str) -> Result<(), Refusal> {
        let _one = self.writing.lock().await;
        let mut kept = self.of(item).await?;
        if kept.now.exact == target && self.present(&kept.key, &kept.now).await {
            return Ok(());
        }
        if let Some(previous) = kept.previous.take_if(|before| before.exact == target) {
            if self.present(&kept.key, &previous).await {
                kept.previous = Some(std::mem::replace(&mut kept.now, previous));
                return self.record(&kept).await;
            }
        }
        let conflict = |message: &str| refused(RefusalKind::Conflict, message);
        let offered = self.looks.offered(&kept.index, &kept.key).await?;
        if offered.address != kept.address {
            return Err(conflict("its index is now at another address"));
        }
        if offered.entry.exact() != target {
            return Err(conflict(
                "that version is not here, and the index no longer offers it: look again",
            ));
        }
        keepable(&offered)?;
        self.fetch(Some(kept), &offered).await.map(|_| ())
    }

    async fn of(&self, item: &ItemRef) -> Result<Kept, Refusal> {
        self.kept(&item.name)
            .await?
            .filter(|kept| kept.item() == *item)
            .ok_or_else(|| not_kept(&item.name))
    }

    async fn health(&self, kept: &Kept) -> ItemHealth {
        let present = self.present(&kept.key, &kept.now).await;
        ItemHealth {
            ready: u64::from(present),
            desired: 1,
            rolled_out: present,
            failing: !present,
            restarts: 0,
        }
    }
}

fn may_act(caller: Option<&Principal>) -> bool {
    caller.is_some_and(|caller| caller.role.may_act())
}

fn failed(refusal: Refusal) -> ProviderError {
    match refusal.kind {
        RefusalKind::Unavailable => ProviderError::Unreachable(refusal.message),
        RefusalKind::NotFound => ProviderError::NotFound(refusal.message),
        _ => ProviderError::Invalid(refusal.message),
    }
}

/// The programs kept, as items.
pub struct KeptPrograms(pub Arc<Programs>);

#[paapeos_core::async_trait]
impl Inventory for KeptPrograms {
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>> {
        let mut items = Vec::new();
        for kept in self.0.every().await.map_err(failed)? {
            items.push(InstalledItem {
                item: kept.item(),
                health: Some(self.0.health(&kept).await),
                traits: Traits::default(),
                installed: Installed::Program {
                    version: kept.now.version.to_string(),
                    exact: kept.now.exact,
                    index: kept.index,
                    address: kept.address,
                },
                product: None,
            });
        }
        Ok(items)
    }
}

/// Moves a kept program to the version its own index offers, and back.
pub struct ProgramUpdater(pub Arc<Programs>);

#[paapeos_core::async_trait]
impl Updater for ProgramUpdater {
    fn handles(&self, item: &ItemRef) -> bool {
        item.kind == ItemKind::Program && item.source == SOURCE
    }

    async fn current(&self, item: &ItemRef) -> ProviderResult<String> {
        Ok(self.0.of(item).await.map_err(failed)?.now.exact)
    }

    async fn apply(&self, item: &ItemRef, target: &str) -> ProviderResult<()> {
        self.0.change(item, target).await.map_err(failed)
    }

    async fn health(&self, item: &ItemRef) -> ProviderResult<ItemHealth> {
        let kept = self.0.of(item).await.map_err(failed)?;
        Ok(self.0.health(&kept).await)
    }

    fn settles(&self) -> bool {
        false
    }
}

impl Updates {
    /// Keeps `programs` for the house's devices.
    #[must_use]
    pub fn with_programs(mut self, programs: Arc<Programs>) -> Updates {
        self.programs = Some(programs);
        self
    }

    /// The programs kept, when the server was built to keep any.
    #[must_use]
    pub fn programs(&self) -> Option<&Arc<Programs>> {
        self.programs.as_ref()
    }

    fn keeper(&self) -> Result<Arc<Programs>, Refusal> {
        self.programs
            .clone()
            .ok_or_else(|| refused(RefusalKind::Conflict, NO_DIRECTORY))
    }

    /// Downloads the program `key` of the index `index`, as it offers it
    /// now, and offers it to the house's devices. It is carried through even
    /// if whoever asked stops waiting. Asked again, it answers what is kept,
    /// and downloads it anew only when its files are gone.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: not an operator, off, no directory to keep it in, no
    /// such program, one this server's version holds back, one kept from
    /// another index or at another version, or files that are not the ones
    /// the index lists.
    pub async fn keep(
        self: &Arc<Self>,
        principal: &Principal,
        index: &str,
        key: &str,
    ) -> Result<Offer, Refusal> {
        let this = self.clone();
        let (principal, index, key) = (principal.clone(), index.to_string(), key.to_string());
        let work = tokio::spawn(async move {
            let target = format!("{key} from the index {index}");
            let kept = this
                .audited(&principal, actions::KEEP, &target, false, async {
                    this.keeper()?.keep(&index, &key).await
                })
                .await?;
            this.show_the_change().await;
            // Only who may act gets this far.
            Ok(kept.offer(true))
        });
        work.await
            .unwrap_or_else(|error| Err(unavailable("keeping it stopped", error)))
    }

    /// Stops keeping the program `key`, and removes its files.
    ///
    /// # Errors
    ///
    /// A [`Refusal`]: not an operator, off, or not kept.
    pub async fn forget(self: &Arc<Self>, principal: &Principal, key: &str) -> Result<(), Refusal> {
        self.audited(principal, actions::FORGET, key, false, async {
            self.keeper()?.forget(key).await
        })
        .await?;
        self.show_the_change().await;
        Ok(())
    }
}

impl crate::Service {
    /// Keeps `programs` for devices, also while updates are off.
    #[must_use]
    pub fn with_programs(mut self, programs: Arc<Programs>) -> crate::Service {
        self.programs = Some(programs);
        self
    }

    /// The programs kept, when the server was built to keep any.
    #[must_use]
    pub fn programs(&self) -> Option<&Arc<Programs>> {
        self.programs
            .as_ref()
            .or_else(|| self.updates().and_then(|updates| updates.programs()))
    }

    /// The project's own clients kept here: public releases, which whoever
    /// reaches the server may take (ADR 86). Never what an operator kept
    /// from another index.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read.
    pub async fn own_clients(&self) -> Result<Offers, Refusal> {
        let mut offers = self.program_offers(None).await?;
        offers
            .programs
            .retain(|offer| offer.index == PROJECT && CLIENTS.contains(&offer.key.as_str()));
        Ok(offers)
    }

    /// What the devices are offered, as `caller` reads it; nothing while
    /// updates are off and no client is kept.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read.
    pub async fn program_offers(&self, caller: Option<&Principal>) -> Result<Offers, Refusal> {
        match self.programs() {
            Some(programs) => programs.offers(may_act(caller)).await,
            None => Ok(Offers::default()),
        }
    }

    /// The offer of the program `key`, as `caller` reads it.
    ///
    /// # Errors
    ///
    /// `not_found` when it is not kept or updates are off; `unavailable` when
    /// the state store cannot be read.
    pub async fn program_offer(
        &self,
        caller: Option<&Principal>,
        key: &str,
    ) -> Result<Offer, Refusal> {
        self.programs_with(key)?.offer(key, may_act(caller)).await
    }

    /// The updates screen's blocks for `tx.caller`, the programs kept
    /// included.
    pub(crate) async fn updates_blocks(&self, tx: &Texts<'_>) -> Vec<Block> {
        let overview = self.updates_overview(tx.caller).await;
        let acts = |item: &ItemRef| {
            tx.caller
                .is_some_and(|caller| self.changes_item(caller, item))
        };
        let mut blocks = screen::updates_blocks_by(tx, &overview, &acts);
        if let (Ok(overview), Some(updates)) = (&overview, self.updates()) {
            let can_keep = updates.programs().is_some_and(|kept| kept.can_keep());
            let programs = match self.program_offers(tx.caller).await {
                Ok(offers) => screen::programs(tx, overview, &offers, can_keep),
                Err(refusal) => vec![screen::failed_programs(tx, &refusal)],
            };
            // What is read comes before what is filled in.
            let forms = blocks.iter().rev();
            let forms = forms.take_while(|block| matches!(block, Block::Form { .. }));
            let at = blocks.len() - forms.count();
            blocks.splice(at..at, programs);
        }
        blocks
    }

    /// Get the applications (the place `Target::Programs`), for whoever
    /// reads it on `reader`; `shell` says whether the server serves the
    /// visual shell, which is what the applications open.
    pub async fn programs_screen(
        &self,
        tx: &Texts<'_>,
        reader: Option<Reader>,
        shell: bool,
    ) -> Screen {
        let programs = self.programs();
        let offers = self.program_offers(tx.caller).await;
        let place = Place {
            offers: offers.as_ref(),
            reader,
            no_directory: programs.is_some_and(|programs| !programs.can_keep()),
            shell,
            authority: self.house_authority().await.is_some(),
        };
        crate::screens::programs::screen(tx, &place)
    }

    /// The programs kept, to read one of them.
    ///
    /// # Errors
    ///
    /// `not_found` for any `key` while updates are off.
    pub fn programs_with(&self, key: &str) -> Result<&Arc<Programs>, Refusal> {
        self.programs().ok_or_else(|| not_kept(key))
    }
}
