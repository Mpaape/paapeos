//! Packages and images (ADR 91), the half that reads. Each repository is
//! read in the background, every six hours, and what it answered is kept in
//! the state store: no screen waits for a registry. One that does not answer
//! keeps what was last read, and says so.
//!
//! Nothing is copied or deleted here yet.

use crate::{Admission, Service};
use futures::StreamExt;
use paapeos_core::access::Level;
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal};
use paapeos_core::network::Source;
use paapeos_core::packages::{
    listed, Kept, KindWays, Offer, PackageKind, PackageRef, PackageRepository, Packages, Place,
    Quota, RepositoryContents, RepositoryView, RepositoryWays, Room, Uses, ASK_AGAIN, READ_EVERY,
    VERSIONS_MAX,
};
use paapeos_core::ports::{ProviderResult, StateStore};
use paapeos_core::section::Failure;
use paapeos_core::service::Capability;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// Where each reading is kept, by the id of its service.
const KEY: &str = "packages.read/";

/// How many versions of one repository are asked what they are made of at the
/// same time.
const AT_ONCE: usize = 4;

/// What was last read of one repository.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Reading {
    /// The address it was read at: another one is another repository.
    address: String,
    /// When it was last read whole, unix seconds.
    #[serde(default)]
    read: Option<u64>,
    /// When it was last asked, whether or not it answered.
    asked: u64,
    /// Why it was not read the last time.
    #[serde(default)]
    failure: Option<Failure>,
    #[serde(default)]
    place: Option<Place>,
    #[serde(default)]
    offers: Vec<Offer>,
    #[serde(default)]
    kept: Vec<Kept>,
    #[serde(default)]
    quota: Option<Quota>,
    #[serde(default)]
    left_out: u64,
    #[serde(default)]
    more: bool,
}

impl Reading {
    fn due(&self, now: u64) -> bool {
        let wait = if self.failure.is_some() {
            ASK_AGAIN
        } else {
            READ_EVERY
        };
        now >= self.asked.saturating_add(wait)
    }
}

fn key(id: &str) -> String {
    format!("{KEY}{id}")
}

async fn kept(store: &dyn StateStore, id: &str) -> Option<Reading> {
    let bytes = store.get(&key(id)).await.ok().flatten()?;
    serde_json::from_slice(&bytes).ok()
}

/// Everything `repository` holds. What was known of a version (`before`) is
/// not asked again when it cannot have changed: only a tag may mean something
/// else today.
async fn read(
    repository: &dyn PackageRepository,
    before: &[Kept],
    now: u64,
) -> ProviderResult<Reading> {
    let offers = repository.offers().await?;
    let mut held = Vec::new();
    let (mut left_out, mut more) = (0, false);
    'kinds: for offer in &offers {
        let mut after: Option<String> = None;
        loop {
            let page = repository.list(offer.kind, after.as_deref()).await?;
            held.extend(page.held);
            left_out += page.left_out;
            if held.len() > VERSIONS_MAX {
                held.truncate(VERSIONS_MAX);
                more = true;
                break 'kinds;
            }
            match page.next {
                // The same page again would never end.
                Some(next) if after.as_ref() != Some(&next) => after = Some(next),
                _ => break,
            }
        }
    }
    // Two pages may both have what was sent while they were read.
    let mut seen = BTreeSet::new();
    held.retain(|one| seen.insert(one.package.clone()));
    let before: BTreeMap<&PackageRef, &Kept> =
        before.iter().map(|one| (one.package(), one)).collect();
    let each = held.into_iter().map(|held| {
        let known = before
            .get(&held.package)
            .filter(|one| one.held.sent_at == held.sent_at)
            .and_then(|one| one.contents.clone());
        async move {
            let package = &held.package;
            let moves = package.kind() == PackageKind::Image
                && !paapeos_core::updates::is_digest(package.version());
            let contents = match known {
                Some(known) if !moves => Some(known),
                // Not read is not known: what a tag was yesterday is not
                // said to be what it is today.
                _ => repository.contents(package).await.ok(),
            };
            Kept { held, contents }
        }
    });
    let kept = futures::stream::iter(each)
        .buffered(AT_ONCE)
        .collect()
        .await;
    Ok(Reading {
        address: repository.address(),
        read: Some(now),
        asked: now,
        failure: None,
        place: Place::of(&repository.resolved().await),
        offers,
        kept,
        quota: repository.quota().await.ok().flatten(),
        left_out,
        more,
    })
}

type Repository = Source<dyn PackageRepository>;

/// The name of a reading that was asked for, in the audit log.
pub const READ_ACTION: &str = "packages.read";

/// Why the repositories were not read when somebody asked.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AskError {
    /// Only an operator asks.
    Forbidden,
    /// There is no such repository for this caller.
    NotFound,
    /// The caller asked for too many actions; when to try again.
    TooMany(Duration),
    /// The audit log or the state store could not be written.
    Unavailable(String),
}

impl std::fmt::Display for AskError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AskError::Forbidden => {
                f.write_str("reading the repositories again needs the role operator")
            }
            AskError::NotFound => f.write_str(
                "there is no such repository: GET /api/v1/packages lists the ones there are",
            ),
            AskError::TooMany(after) => write!(
                f,
                "too many actions in a short time: try again in {} s",
                after.as_secs().max(1)
            ),
            AskError::Unavailable(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for AskError {}

impl Service {
    fn repository(&self, id: &str) -> Option<&Repository> {
        self.providers.packages.iter().find(|one| one.id == id)
    }

    /// What is kept of `repository`, when it is of the address it has now.
    async fn reading(&self, repository: &Repository) -> Option<Reading> {
        let store = self.state_store.as_deref()?;
        kept(store, &repository.id)
            .await
            .filter(|reading| reading.address == repository.port.address())
    }

    /// Reads every repository whose time has come, one after another, and
    /// keeps what each answered. Called in the background, by the server.
    ///
    /// # Errors
    ///
    /// When the state store cannot be written.
    pub async fn read_packages(&self, now: u64) -> ProviderResult<()> {
        for repository in &self.providers.packages {
            let before = self.reading(repository).await;
            if before.as_ref().is_none_or(|before| before.due(now)) {
                self.read_repository(repository, before, now).await?;
            }
        }
        Ok(())
    }

    /// Reads the repository `id` now, or every one, whether or not its time
    /// has come, because `who` asked; the ids of those that were read. Only an
    /// operator asks, within the limit of actions, and each time is recorded.
    ///
    /// # Errors
    ///
    /// [`AskError`]: not an operator, no such repository, too many attempts,
    /// or the audit log or the state store could not be written.
    pub async fn ask_packages(
        &self,
        who: &Principal,
        id: Option<&str>,
        now: u64,
    ) -> Result<Vec<String>, AskError> {
        let Some(audit) = self.audit_log.clone() else {
            return Err(AskError::Unavailable(
                "no audit log is configured, so no action is carried out".to_string(),
            ));
        };
        let target: String = id.unwrap_or("all").escape_default().take(80).collect();
        let record = |outcome: AuditOutcome| {
            let event = AuditEvent {
                at: time::rfc3339(time::now_unix()),
                actor: who.name.clone(),
                action: READ_ACTION.to_string(),
                target: target.clone(),
                outcome,
                id: String::new(),
                via: None,
                reason: None,
                operation: None,
            };
            let audit = audit.clone();
            async move {
                audit.record(event.clone()).await.map_err(|error| {
                    AskError::Unavailable(format!("the audit log could not be written: {error}"))
                })?;
                Ok::<_, AskError>(event)
            }
        };
        let refused = match self
            .throttle
            .admit(&who.name, self.action_limit, Instant::now())
        {
            Admission::Allowed if !who.role.may_act() => Some((
                "only an operator asks for the repositories to be read",
                AskError::Forbidden,
            )),
            Admission::Allowed => None,
            Admission::FirstOver(retry_after) => Some((
                "too many actions in a short time: further attempts are refused without being recorded",
                AskError::TooMany(retry_after),
            )),
            Admission::Over(retry_after) => return Err(AskError::TooMany(retry_after)),
        };
        if let Some((why, error)) = refused {
            let event = record(AuditOutcome::Refused(why.to_string())).await?;
            self.ran(&event).await;
            return Err(error);
        }
        // An operator whom a rule lets only read a service does not act on it.
        let asked: Vec<&Repository> = self
            .providers
            .packages
            .iter()
            .filter(|one| id.is_none_or(|id| one.id == id))
            .filter(|one| self.grants(&one.id, Some(Capability::Packages), Level::Operate))
            .collect();
        if asked.is_empty() {
            return Err(AskError::NotFound);
        }
        record(AuditOutcome::Requested).await?;
        let mut read = Vec::new();
        for repository in asked {
            let before = self.reading(repository).await;
            if let Err(error) = self.read_repository(repository, before, now).await {
                let why = error.to_string();
                let event = record(AuditOutcome::Failed(why.clone())).await?;
                self.ran(&event).await;
                return Err(AskError::Unavailable(why));
            }
            read.push(repository.id.clone());
        }
        let event = record(AuditOutcome::Succeeded).await?;
        self.ran(&event).await;
        Ok(read)
    }

    async fn read_repository(
        &self,
        repository: &Repository,
        before: Option<Reading>,
        now: u64,
    ) -> ProviderResult<()> {
        let Some(store) = self.state_store.as_deref() else {
            return Ok(());
        };
        let before = before.unwrap_or_default();
        let port = repository.port.as_ref();
        let reading = match read(port, &before.kept, now).await {
            Ok(reading) => reading,
            Err(error) => Reading {
                address: port.address(),
                asked: now,
                failure: Some(Failure::from(&error)),
                ..before
            },
        };
        let bytes = serde_json::to_vec(&reading).map_err(|error| {
            paapeos_core::ports::ProviderError::Invalid(format!("encoding: {error}"))
        })?;
        store.put(&key(&repository.id), bytes).await
    }

    /// What runs images, as the last scan of the updates knows it and this
    /// caller may see it.
    async fn image_uses(&self) -> Uses {
        let Some(updates) = self.updates() else {
            return Uses::default();
        };
        let Ok(Some(scan)) = updates.last_scan().await else {
            return Uses::default();
        };
        let scan = self.cut_scan(scan);
        let sources: Vec<(&str, bool)> = scan
            .sources
            .iter()
            .filter_map(|one| Some((one.name.strip_prefix("inventory:")?, one.ok)))
            // The other inventories are of programs and systems, not images.
            .filter(|(name, _)| self.providers.cluster.iter().any(|one| one.source == *name))
            .collect();
        let silent = sources.iter().filter(|(_, ok)| !ok);
        let silent = silent.map(|(name, _)| (*name).to_string()).collect();
        let items: Vec<_> = scan.items.into_iter().map(|one| one.installed).collect();
        Uses::of(&items, silent, !sources.is_empty())
    }

    /// One repository and what it holds, as it was last read.
    async fn held_by(&self, repository: &Repository, uses: &Uses) -> RepositoryContents {
        let port = repository.port.as_ref();
        let reading = self.reading(repository).await.unwrap_or_default();
        let limits = port.limits();
        let packages = listed(&reading.kept, uses, port.image_host().as_deref());
        let room = Room::of(&reading.kept, reading.quota, limits.limit_bytes);
        RepositoryContents {
            repository: RepositoryView {
                id: repository.id.clone(),
                name: repository.name.clone(),
                address: port.address(),
                place: reading.place,
                offers: reading.offers,
                nearly_full: room.warns(limits.warn_percent),
                room,
                read: reading.read,
                failure: reading.failure,
                left_out: reading.left_out,
                more: reading.more,
                packages: packages.len() as u64,
            },
            packages,
            uses: uses.known.clone(),
        }
    }

    /// Every repository this caller may read, as each was last read.
    pub async fn packages(&self) -> Packages {
        let uses = self.image_uses().await;
        let mut all = Vec::new();
        for repository in &self.providers.packages {
            all.push(self.held_by(repository, &uses).await);
        }
        let largest = all
            .iter()
            .map(|one| (one.repository.id.as_str(), one.packages.as_slice()));
        let packages = Packages {
            uses: uses.known.clone(),
            ..Packages::default()
        }
        .with_largest(largest);
        Packages {
            repositories: all.into_iter().map(|one| one.repository).collect(),
            ..packages
        }
    }

    /// The repository `id` and what it holds; `None` when there is none for
    /// this caller.
    pub async fn package_repository(&self, id: &str) -> Option<RepositoryContents> {
        let repository = self.repository(id)?;
        let uses = self.image_uses().await;
        Some(self.held_by(repository, &uses).await)
    }

    /// How a device uses the repository `id`, for each kind it keeps; with
    /// `package`, `kind:name`, for that thing alone, at its last version.
    /// `None` when there is no such repository or thing for this caller.
    pub async fn package_ways(&self, id: &str, package: Option<&str>) -> Option<RepositoryWays> {
        let repository = self.repository(id)?;
        let port = repository.port.as_ref();
        let named = match package {
            None => None,
            Some(package) => {
                let (kind, name) = package.split_once(':')?;
                let kind = PackageKind::from_slug(kind)?;
                let held = self.held_by(repository, &Uses::default()).await;
                let thing = held
                    .packages
                    .into_iter()
                    .find(|one| one.kind == kind && one.name == name)?;
                Some(thing.versions.into_iter().next()?.package)
            }
        };
        let kinds = match &named {
            Some(package) => vec![package.kind()],
            None => {
                let offers = port.offers().await.unwrap_or_default();
                offers.into_iter().map(|offer| offer.kind).collect()
            }
        };
        let mut all = Vec::new();
        for kind in kinds {
            let ways = port.ways(kind, named.as_ref()).await.unwrap_or_default();
            if !ways.is_empty() {
                all.push(KindWays { kind, ways });
            }
        }
        Some(RepositoryWays {
            repository: repository.id.clone(),
            name: repository.name.clone(),
            address: port.address(),
            place: self.reading(repository).await.and_then(|one| one.place),
            package: named,
            kinds: all,
        })
    }

    /// Whether anything is read here at all.
    #[must_use]
    pub fn has_packages(&self) -> bool {
        !self.providers.packages.is_empty()
    }
}

#[cfg(test)]
mod tests;
