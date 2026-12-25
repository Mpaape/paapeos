//! The indexes of apps and programs (ADR 59): when each is looked at, what
//! the last good read said, and what it offers this server.

use super::{refused, unavailable, Adapters, Updates};
use paapeos_core::apps::Version;
use paapeos_core::ports::StateStore;
use paapeos_core::updates::index::{Entry, EntryKind, Fit, Index, PROJECT};
use paapeos_core::updates::policy::Candidate;
use paapeos_core::updates::version::{ChangeClass, Track};
use paapeos_core::updates::view::{EntryView, IndexView, ItemStatus, Refusal, RefusalKind};
use paapeos_core::updates::{
    IndexFailure, IndexPlace, Installed, InstalledItem, ItemKind, ReadIndex, Trust,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Where what a look found is kept, by the index's id.
pub(super) const LOOKS_PREFIX: &str = "updates.index/";
/// The entry of the project's index that is the server itself.
pub(crate) const SERVER_KEY: &str = "server";

/// An index a person added on a screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct AddedIndex {
    /// The id it says it has.
    pub id: String,
    /// Where it is.
    pub address: String,
}

/// What the last look at one index found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Looked {
    /// Where it looked.
    pub place: IndexPlace,
    /// When, whether it was read or not.
    pub at: u64,
    /// The last good read, which a failed look keeps.
    #[serde(default)]
    pub read: Option<ReadIndex>,
    /// Why this look took nothing, when it did not. It may name an address
    /// inside the network: only operators see it.
    #[serde(default)]
    pub error: Option<String>,
}

/// One index this server looks at.
pub(super) struct Place {
    pub id: String,
    pub place: IndexPlace,
    pub added: bool,
}

/// An entry as an index offers it to this server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offered {
    /// The index's id.
    pub index: String,
    /// The address it was read from.
    pub address: String,
    /// Why it is believed.
    pub trust: Trust,
    /// The entry.
    pub entry: Entry,
    /// Whether it works with this server.
    pub fit: Fit,
}

impl Offered {
    /// Whether it is the server itself, which the project's index lists too.
    pub(super) fn is_server(&self) -> bool {
        self.index == PROJECT && self.entry.key == SERVER_KEY
    }
}

/// Reads what the looks at the indexes found, from the state store alone:
/// what installs apps and keeps programs shares it with the engine, and
/// asks no index itself.
#[derive(Clone)]
pub struct Looks {
    state: Arc<dyn StateStore>,
    server: Option<Version>,
}

impl Looks {
    /// Over the state store the engine writes, for a server of version
    /// `server`.
    #[must_use]
    pub fn new(state: Arc<dyn StateStore>, server: &str) -> Looks {
        Looks {
            state,
            server: None,
        }
        .of(server)
    }

    pub(super) fn unversioned(state: Arc<dyn StateStore>) -> Looks {
        Looks {
            state,
            server: None,
        }
    }

    pub(super) fn of(mut self, server: &str) -> Looks {
        self.server = server.parse().ok();
        if self.server.is_none() {
            tracing::warn!(
                server,
                "[updates]: this server's version cannot be read: nothing is held back by it"
            );
        }
        self
    }

    /// Whether what works with `range` works with this server.
    fn fit(&self, range: &paapeos_core::updates::index::ServerRange) -> Fit {
        self.server
            .as_ref()
            .map_or(Fit::Fits, |server| range.fit(server))
    }

    /// Whether `candidate` works with this server.
    pub(super) fn fits(&self, candidate: Option<&Candidate>) -> Fit {
        candidate
            .and_then(|candidate| candidate.server.as_ref())
            .map_or(Fit::Fits, |range| self.fit(range))
    }

    /// This server's version, when it was given one.
    pub(super) fn server(&self) -> Option<&Version> {
        self.server.as_ref()
    }

    /// What the last look at the index `id` found; `None` before the first.
    ///
    /// # Errors
    ///
    /// When the state store cannot be read.
    pub async fn looked(&self, id: &str) -> Result<Option<Looked>, Refusal> {
        match self.state.get(&format!("{LOOKS_PREFIX}{id}")).await {
            Ok(Some(bytes)) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| unavailable("the state store holds an unreadable record", e)),
            Ok(None) => Ok(None),
            Err(error) => Err(unavailable("the state store", error)),
        }
    }

    /// The entry `key` of the index `index`, as its last good read has it.
    ///
    /// # Errors
    ///
    /// `not_found` when that index was never read here or has no such
    /// entry; `unavailable` when the state store cannot be read.
    pub async fn offered(&self, index: &str, key: &str) -> Result<Offered, Refusal> {
        let not_found = |message: String| refused(RefusalKind::NotFound, message);
        let read = self
            .looked(index)
            .await?
            .and_then(|looked| looked.read)
            .ok_or_else(|| not_found(format!("no index {index:?} was read here")))?;
        let entry = read
            .index
            .entry(key)
            .cloned()
            .ok_or_else(|| not_found(format!("the index {index} has no {key:?}")))?;
        Ok(Offered {
            index: read.index.id,
            address: read.address,
            trust: read.trust,
            fit: self.fit(&entry.server),
            entry,
        })
    }
}

/// Whether `read` may replace `last` as what the index `id` says.
fn accepted(id: &str, last: Option<&ReadIndex>, read: ReadIndex) -> Result<ReadIndex, String> {
    if read.index.id != id {
        return Err(format!(
            "it says it is the index {:?}, not {id}",
            read.index.id
        ));
    }
    match last.map(|last| last.index.successor(&read.index)) {
        Some(Err(error)) => Err(error.to_string()),
        _ => Ok(read),
    }
}

fn entry_kind(kind: ItemKind) -> Option<EntryKind> {
    match kind {
        ItemKind::App => Some(EntryKind::App),
        ItemKind::Program => Some(EntryKind::Program),
        _ => None,
    }
}

/// The entry `installed` came from in `read`, when it came from there.
fn own_entry<'a>(read: &'a ReadIndex, installed: &InstalledItem) -> Option<&'a Entry> {
    let item = &installed.item;
    let (index, address) = installed.installed.origin()?;
    (index == read.index.id && address == read.address)
        .then(|| read.index.entry(&item.name))?
        .filter(|entry| entry_kind(item.kind) == Some(entry.kind))
}

/// What `entry` offers who has `version`: nothing unless it is higher.
fn newer(entry: &Entry, version: &str) -> Result<Option<Candidate>, String> {
    let now: Version = version
        .parse()
        .map_err(|_| format!("the version it has, {version}, cannot be compared"))?;
    Ok((entry.version > now).then(|| Candidate {
        class: ChangeClass::between(&now, &entry.version),
        version: entry.version.to_string(),
        target: entry.exact(),
        beyond: None,
        server: Some(entry.server.clone()),
    }))
}

/// What the looks offer the app or program `installed`; the error says why
/// newer versions were not looked for.
pub(super) fn offer(
    looks: &BTreeMap<String, Looked>,
    installed: &InstalledItem,
    version: &str,
    track: Track,
) -> Result<Option<Candidate>, String> {
    let Some((index, address)) = installed.installed.origin() else {
        return Err("it was installed by hand: no index offers it newer versions".to_string());
    };
    if track == Track::None {
        return Ok(None);
    }
    let Some(looked) = looks.get(index) else {
        return Err(format!("its index, {index}, is not one this server reads"));
    };
    let Some(read) = &looked.read else {
        return Err(format!("its index, {index}, could not be read yet"));
    };
    if read.address != address {
        return Err("its index is now at another address".to_string());
    }
    // An entry its publisher removed offers nothing.
    own_entry(read, installed).map_or(Ok(None), |entry| newer(entry, version))
}

/// What the project's index offers the server itself, when it was read.
/// Nothing here applies it, so it has no target, and it is held back by no
/// range: it is the server.
pub(super) fn server_offer(
    looks: &BTreeMap<String, Looked>,
    version: &str,
    track: Track,
) -> Result<Option<Candidate>, String> {
    let entry = looks
        .get(PROJECT)
        .and_then(|looked| looked.read.as_ref())
        .and_then(|read| read.index.entry(SERVER_KEY))
        .filter(|entry| entry.kind == EntryKind::Program && track != Track::None);
    let candidate = entry.map_or(Ok(None), |entry| newer(entry, version))?;
    Ok(candidate.map(|candidate| Candidate {
        target: String::new(),
        server: None,
        ..candidate
    }))
}

impl Updates {
    /// A reader of what the looks find, for what installs apps and keeps
    /// programs.
    #[must_use]
    pub fn looks(&self) -> Looks {
        self.looks.clone()
    }

    /// Every index this server looks at: the project's, the
    /// configuration's, then those a person added. The first with an id
    /// keeps it.
    pub(super) async fn places(&self) -> Result<Vec<Place>, Refusal> {
        let mut places = Vec::new();
        if self.settings.sources.index {
            places.push(Place {
                id: PROJECT.to_string(),
                place: IndexPlace::Project,
                added: false,
            });
        }
        let other = |id: &str, address: &str, added| Place {
            id: id.to_string(),
            place: IndexPlace::Other {
                address: address.to_string(),
            },
            added,
        };
        for index in &self.settings.indexes {
            places.push(other(&index.id, &index.address, false));
        }
        for index in self.meta().await?.indexes {
            places.push(other(&index.id, &index.address, true));
        }
        let mut ids = BTreeSet::new();
        places.retain(|place| ids.insert(place.id.clone()));
        Ok(places)
    }

    /// Looks at every index whose last look, read or not, is `[updates]
    /// index_hours` old, or at all of them when `force`d, and answers what
    /// is known of each. A look that fails keeps the last good read; an
    /// index no longer named is forgotten.
    ///
    /// # Errors
    ///
    /// When the state store cannot be used.
    pub async fn look(&self, force: bool) -> Result<BTreeMap<String, Looked>, Refusal> {
        let _guard = self.look_lock.lock().await;
        let places = self.places().await?;
        let mut looks = BTreeMap::new();
        for Place { id, place, .. } in places {
            // What another address said is no measure of this one.
            let last = self
                .looks
                .looked(&id)
                .await?
                .filter(|last| last.place == place);
            let now = self.clock.now_unix();
            let hours = self.settings.index_hours.saturating_mul(3600);
            if let Some(last) = &last {
                // A clock that was ahead must not silence an index for good.
                let fresh = last.at <= now && now - last.at < hours;
                if fresh && !force {
                    looks.insert(id, last.clone());
                    continue;
                }
            }
            let last = last.and_then(|last| last.read);
            let result = match &self.adapters {
                Adapters {
                    indexes: Some(indexes),
                    ..
                } => indexes
                    .read(&place)
                    .await
                    .map_err(|error: IndexFailure| error.to_string())
                    .and_then(|read| accepted(&id, last.as_ref(), read)),
                _ => Err("nothing here reads indexes".to_string()),
            };
            let (read, error) = match result {
                Ok(read) => (Some(read), None),
                Err(error) => (last, Some(super::scan::clean(&error))),
            };
            let looked = Looked {
                place,
                at: now,
                read,
                error,
            };
            self.write(&format!("{LOOKS_PREFIX}{id}"), &looked).await?;
            looks.insert(id, looked);
        }
        let kept = self
            .state
            .keys(LOOKS_PREFIX)
            .await
            .map_err(|error| unavailable("the state store", error))?;
        for key in kept {
            if !looks.contains_key(&key[LOOKS_PREFIX.len()..]) {
                self.state
                    .delete(&key)
                    .await
                    .map_err(|error| unavailable("the state store", error))?;
            }
        }
        Ok(looks)
    }

    /// Every index this server looks at, with what `items` have of it.
    pub(super) async fn index_views(
        &self,
        items: &[ItemStatus],
    ) -> Result<Vec<IndexView>, Refusal> {
        let mut views = Vec::new();
        for Place { id, place, added } in self.places().await? {
            let looked = self
                .looks
                .looked(&id)
                .await?
                .filter(|looked| looked.place == place);
            let (looked_at, error, read) = match looked {
                Some(looked) => (Some(looked.at), looked.error, looked.read),
                None => (None, None, None),
            };
            let address = match (&read, place) {
                (Some(read), _) => read.address.clone(),
                (None, IndexPlace::Other { address }) => address,
                (None, IndexPlace::Project | IndexPlace::Release { .. }) => String::new(),
            };
            let entries = read.as_ref().map(|read| self.entry_views(read, items));
            views.push(IndexView {
                name: read
                    .as_ref()
                    .map_or_else(|| id.clone(), |read| read.index.name.clone()),
                id,
                address,
                trust: read.map(|read| read.trust),
                looked_at,
                error,
                added,
                entries: entries.unwrap_or_default(),
            });
        }
        Ok(views)
    }

    fn entry_views(&self, read: &ReadIndex, items: &[ItemStatus]) -> Vec<EntryView> {
        let is_server = |entry: &Entry| is_server(&read.index, entry);
        let mut views: Vec<EntryView> = read
            .index
            .entries
            .iter()
            .map(|entry| EntryView {
                entry: entry.clone(),
                // The server is not held back by its own version.
                fit: if is_server(entry) {
                    Fit::Fits
                } else {
                    self.looks.fit(&entry.server)
                },
                item: None,
                installed: None,
            })
            .collect();
        for status in items {
            let installed = &status.installed;
            let (key, version) = match &installed.installed {
                Installed::App { version, .. } | Installed::Program { version, .. } => {
                    match own_entry(read, installed) {
                        Some(entry) => (entry.key.as_str(), version),
                        None => continue,
                    }
                }
                Installed::Paapeos { version } if read.index.id == PROJECT => (SERVER_KEY, version),
                _ => continue,
            };
            if let Some(view) = views.iter_mut().find(|view| view.entry.key == key) {
                view.item = Some(installed.item.clone());
                view.installed = Some(version.clone());
            }
        }
        views
    }
}

fn is_server(index: &Index, entry: &Entry) -> bool {
    index.id == PROJECT && entry.key == SERVER_KEY
}
