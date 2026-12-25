//! The ports of updates. Each is implemented by adapters in
//! `paapeos-providers`; the use case never knows which.

use super::index::{Index, IndexError, IndexFile};
use super::packages::{Ecosystem, PackageReport};
use super::{Advisory, Coverage, ImageRef, InstalledItem, ItemHealth, ItemRef};
use crate::ports::ProviderResult;
use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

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
    /// The ecosystem of an application's library, which then says where to
    /// look instead of `os`.
    pub ecosystem: Option<Ecosystem>,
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
    /// source does not cover (a library's query is always answered).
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
    /// The system packages and application libraries of `image` at `digest`,
    /// or why they cannot be told.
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

    /// Whether a change must stay healthy for a while before it counts as
    /// done, as containers that may still crash must. `false` where the
    /// first healthy read says it all.
    fn settles(&self) -> bool {
        true
    }

    /// Why it never puts an item back to the version it had, for a person
    /// who asks; `None` when it does.
    fn never_returns(&self) -> Option<&'static str> {
        None
    }

    /// Whether [`apply`](Self::apply) can put a previous version back. When
    /// it cannot, a change that got worse ends `failed`, and nothing claims
    /// to undo it.
    fn can_restore(&self) -> bool {
        true
    }

    /// How long a change may take once accepted, besides the minutes its
    /// health is given.
    fn takes(&self) -> Duration {
        Duration::ZERO
    }

    /// Lets go of what [`apply`](Self::apply) held for `item`, before its
    /// run ends, however it ends; answers what a person should know of the
    /// change, in a few words. May be called again, and is before the next run
    /// of `item`, for what this one could not let go of.
    ///
    /// # Errors
    ///
    /// When it could not: it is called again.
    async fn finish(&self, _item: &ItemRef) -> ProviderResult<Option<String>> {
        Ok(None)
    }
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

/// Which index to read (ADR 59).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IndexPlace {
    /// The project's own, at the release source the configuration names.
    Project,
    /// The project's own, as one release published it: signed by that very
    /// release, and at the same address as [`Project`](Self::Project).
    Release {
        /// The release's version.
        version: String,
    },
    /// Somebody else's.
    Other {
        /// Where its file is.
        address: String,
    },
}

/// Why a read index is believed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trust {
    /// The signed sums of a release of the project list it.
    Signed {
        /// Who signed them.
        signer: String,
        /// The release.
        release: String,
    },
    /// Nothing signs it: it is as trustworthy as its address and whoever
    /// serves it. Every screen that shows it says so.
    Unsigned,
}

/// An index as it was read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReadIndex {
    /// The index, with every file's address absolute.
    pub index: Index,
    /// Where it was read from.
    pub address: String,
    /// Why it is believed.
    pub trust: Trust,
}

/// One file to read, and what it must be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileAt {
    /// Its absolute address.
    pub address: String,
    /// Its size in bytes.
    pub size: u64,
    /// Its SHA-256, 64 lower-case hexadecimal digits.
    pub sha256: String,
}

impl From<&IndexFile> for FileAt {
    /// The file of a [read](ReadIndex) index, whose address is absolute.
    fn from(file: &IndexFile) -> FileAt {
        FileAt {
            address: file.url.clone(),
            size: file.size,
            sha256: file.sha256.clone(),
        }
    }
}

/// Why an index or one of its files was not taken. The text is the reason a
/// person reads; it may name an address inside the network, so only
/// operators see it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IndexFailure {
    /// It could not be fetched.
    #[error("{0}")]
    Unreachable(String),
    /// What should vouch for it does not.
    #[error("{0}")]
    NotTrusted(String),
    /// It is not an index, or it names an address that is not allowed.
    #[error("{0}")]
    Invalid(String),
    /// A file is not the size or the SHA-256 the index gives.
    #[error("{0}")]
    Mismatch(String),
    /// It is larger than the limits allow.
    #[error("{0}")]
    TooLarge(String),
}

impl From<IndexError> for IndexFailure {
    fn from(error: IndexError) -> IndexFailure {
        IndexFailure::Invalid(error.to_string())
    }
}

/// Where indexes and their files are read. A **read** port, outbound.
#[async_trait]
pub trait Indexes: Send + Sync {
    /// The index at `place`, checked, with every address absolute.
    ///
    /// # Errors
    ///
    /// When it cannot be fetched, is not trusted or is not a valid index.
    async fn read(&self, place: &IndexPlace) -> Result<ReadIndex, IndexFailure>;

    /// A small file (at most 1 MiB, such as a manifest), once its size and
    /// SHA-256 are the ones of `file`.
    ///
    /// # Errors
    ///
    /// When it cannot be fetched, or is not that file.
    async fn bytes(&self, file: &FileAt) -> Result<Vec<u8>, IndexFailure>;

    /// Writes `file` to `to`, only once its size and SHA-256 are the ones of
    /// `file`; on failure `to` is left as it was.
    ///
    /// # Errors
    ///
    /// When it cannot be fetched or written, or is not that file.
    async fn save(&self, file: &FileAt, to: &Path) -> Result<(), IndexFailure>;
}
