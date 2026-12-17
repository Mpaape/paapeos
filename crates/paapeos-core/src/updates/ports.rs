//! The ports of updates. Each is implemented by adapters in
//! `paapeos-providers`; the use case never knows which.

use super::packages::PackageReport;
use super::{Advisory, Coverage, ImageRef, InstalledItem, ItemHealth, ItemRef};
use crate::ports::ProviderResult;
use async_trait::async_trait;
use std::collections::BTreeMap;

/// What is installed. A **read** port.
#[async_trait]
pub trait Inventory: Send + Sync {
    /// Every item this source knows, with what it runs.
    ///
    /// # Errors
    ///
    /// When the source cannot be read.
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>>;
}

/// What a container registry holds. A **read** port, outbound.
#[async_trait]
pub trait Registry: Send + Sync {
    /// The tags of `image`'s repository.
    ///
    /// # Errors
    ///
    /// When the registry cannot be read, refuses, or limits the rate
    /// ([`ProviderError::Unreachable`](crate::ports::ProviderError) with the
    /// time to wait).
    async fn tags(&self, image: &ImageRef) -> ProviderResult<Vec<String>>;

    /// The digest `tag` of `image`'s repository points at now.
    ///
    /// # Errors
    ///
    /// As [`tags`](Self::tags).
    async fn digest(&self, image: &ImageRef, tag: &str) -> ProviderResult<String>;
}

/// A package as advisory databases name it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackageQuery {
    /// The system it is from (`os-release` `ID` and `VERSION_ID`); the
    /// adapter maps it to its own names.
    pub os: super::packages::OsRelease,
    /// The package (the source package, when it has one).
    pub name: String,
    /// The version installed.
    pub version: String,
}

/// What an advisory source found for one package.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// The advisories that affect it.
    pub advisories: Vec<Advisory>,
    /// Whether that is all of them: `false` when the source had more than
    /// this build reads in one scan.
    pub complete: bool,
}

/// Which advisories affect packages. A **read** port, outbound.
#[async_trait]
pub trait Advisories: Send + Sync {
    /// For each query, in order, what was found; `None` for a system the
    /// source does not cover.
    ///
    /// # Errors
    ///
    /// When the source cannot be read.
    async fn affecting(&self, queries: &[PackageQuery]) -> ProviderResult<Vec<Option<Found>>>;
}

/// What is known of a CVE's exploitation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Signal {
    /// Known to be exploited; `None` when this source does not say.
    pub exploited: Option<bool>,
    /// The exploit prediction, in thousandths; `None` when this source does
    /// not say.
    pub epss: Option<u16>,
}

/// Whether CVEs are exploited, or likely to be. A **read** port, outbound.
#[async_trait]
pub trait ExploitSignals: Send + Sync {
    /// What this source says of each CVE id it knows.
    ///
    /// # Errors
    ///
    /// When the source cannot be read.
    async fn signals(&self, cves: &[String]) -> ProviderResult<BTreeMap<String, Signal>>;
}

/// What is inside an image. A **read** port, outbound.
#[async_trait]
pub trait ImageContents: Send + Sync {
    /// The system packages of `image` at `digest`, or why they cannot be
    /// told.
    async fn packages(&self, image: &ImageRef, digest: &str) -> Result<PackageReport, Coverage>;
}

/// What changes an item. A **write** port: the use case calls it only when
/// `[updates] apply` is on, for an item the configuration allows, one at a
/// time, audited.
#[async_trait]
pub trait Updater: Send + Sync {
    /// Whether it can change `item`.
    fn handles(&self, item: &ItemRef) -> bool;

    /// What `item` is declared to run now, exactly as written.
    ///
    /// # Errors
    ///
    /// When the source cannot be read, or the item is not there.
    async fn current(&self, item: &ItemRef) -> ProviderResult<String>;

    /// Changes `item` to run `target`, exactly. Returns once the source
    /// accepted it, not when it rolled out.
    ///
    /// # Errors
    ///
    /// When the source refuses or cannot be reached.
    async fn apply(&self, item: &ItemRef, target: &str) -> ProviderResult<()>;

    /// How `item` is doing now.
    ///
    /// # Errors
    ///
    /// When the source cannot be read.
    async fn health(&self, item: &ItemRef) -> ProviderResult<ItemHealth>;
}

/// What snapshots an item's data before a change. A **write** port.
#[async_trait]
pub trait Snapshots: Send + Sync {
    /// Whether it can snapshot `item`.
    fn can(&self, item: &ItemRef) -> bool;

    /// Takes a snapshot; answers its name.
    ///
    /// # Errors
    ///
    /// When it cannot.
    async fn snapshot(&self, item: &ItemRef, label: &str) -> ProviderResult<String>;
}

/// A change to propose where an item is declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposedChange {
    /// The repository, `owner/name`.
    pub repository: String,
    /// The file.
    pub path: String,
    /// The branch it is proposed to.
    pub base: String,
    /// The branch made for it.
    pub branch: String,
    /// The exact text replaced.
    pub old: String,
    /// What replaces it.
    pub new: String,
    /// The change request's title.
    pub title: String,
    /// Its description.
    pub body: String,
}

/// What proposes a change in a code forge. A **write** port.
#[async_trait]
pub trait ChangeProposer: Send + Sync {
    /// Makes the branch and the change request; answers its address.
    ///
    /// # Errors
    ///
    /// When the forge refuses, or the file does not hold `old`.
    async fn propose(&self, change: &ProposedChange) -> ProviderResult<String>;
}
