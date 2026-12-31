//! Updates (ADR 34): what is installed, what is newer, what is vulnerable,
//! and what to do about it, by risk and policy.
//!
//! Everything here is pure: the ports say what an adapter answers, the
//! functions decide. The use case (`paapeos-app`) asks the adapters,
//! keeps the journal of runs and calls these functions; it decides
//! nothing of its own.
//!
//! - [`ItemRef`] names one thing that can be updated: a container's image,
//!   a machine's packages, a part of paapeOS, an app or a program.
//! - [`version`] reads tags as versions and picks the newest a rule allows.
//! - [`policy`] turns an item, its candidate and the advisories it fixes
//!   into a [`policy::Decision`]: tonight, at the monthly window, or only
//!   when a person asks.
//! - [`slots`] computes the quiet nights and the monthly window.
//! - [`run`] is the journal of one update, and what a restart does with a
//!   run it finds unfinished.
//! - [`packages`] reads the package databases a system or an image keeps.
//! - [`index`] is the file that says which apps and programs exist, and at
//!   which version (ADR 59).
//! - [`products`] groups the items one installation updates together, so a
//!   product is one row and one decision.

pub mod index;
pub mod packages;
pub mod policy;
pub mod ports;
pub mod products;
pub mod run;
pub mod settings;
pub mod slots;
pub mod version;
pub mod view;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;

pub use ports::{
    Advisories, ChangeProposer, ExploitSignals, FileAt, ImageContents, IndexFailure, IndexPlace,
    Indexes, Inventory, ProposedChange, ReadIndex, Registry, Snapshots, Trust, Updater,
};
pub use settings::UpdatesSettings;

/// What kind of thing an item is.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    /// One container of a workload: its image.
    Image,
    /// The packages of one machine's system.
    Packages,
    /// A part of paapeOS itself: the server or an agent.
    Paapeos,
    /// An installed app (ADR 59).
    App,
    /// A program the server keeps for the house's devices (ADR 59).
    Program,
}

impl ItemKind {
    /// Its name in a reference.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ItemKind::Image => "image",
            ItemKind::Packages => "packages",
            ItemKind::Paapeos => "paapeos",
            ItemKind::App => "app",
            ItemKind::Program => "program",
        }
    }

    fn parse(text: &str) -> Option<ItemKind> {
        match text {
            "image" => Some(ItemKind::Image),
            "packages" => Some(ItemKind::Packages),
            "paapeos" => Some(ItemKind::Paapeos),
            "app" => Some(ItemKind::App),
            "program" => Some(ItemKind::Program),
            _ => None,
        }
    }

    /// Whether its newer versions come from an index (ADR 59): an app or a
    /// program.
    #[must_use]
    pub fn is_indexed(self) -> bool {
        matches!(self, ItemKind::App | ItemKind::Program)
    }
}

/// One thing that can be updated, written
/// `kind:source/scope/name[/part]`.
///
/// `source` is the `[[services]]` id (or `pool` for machines, `paapeos` for
/// paapeOS itself, `apps` and `programs` for those, whose `scope` is the id
/// of the index they came from, `hand` for an app installed by hand); `scope`, `name` and `part` are the adapter's own (a
/// namespace, a workload, a container). Each is a plain name, so no part can
/// change a path an adapter builds from it.
///
/// # Examples
///
/// ```
/// use paapeos_core::updates::{ItemKind, ItemRef};
///
/// let item: ItemRef = "image:cluster/web/site/app".parse().unwrap();
/// assert_eq!(item.kind, ItemKind::Image);
/// assert_eq!(item.part.as_deref(), Some("app"));
/// assert_eq!(item.to_string(), "image:cluster/web/site/app");
/// let app: ItemRef = "app:apps/home/notes".parse().unwrap();
/// assert!(app.kind.is_indexed() && !item.kind.is_indexed());
/// assert!("image:cluster/../site".parse::<ItemRef>().is_err());
/// assert!("disk:cluster/web/site".parse::<ItemRef>().is_err());
/// ```
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub struct ItemRef {
    /// What it is.
    pub kind: ItemKind,
    /// Who reports it.
    pub source: String,
    /// What groups names in the source.
    pub scope: String,
    /// Its name in the scope.
    pub name: String,
    /// A part of it (a container of a workload).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
}

/// The text is not an item reference.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("\"{0}\" is not kind:source/scope/name[/part]")]
pub struct ItemRefError(pub String);

impl std::str::FromStr for ItemRef {
    type Err = ItemRefError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = || ItemRefError(text.chars().take(200).collect());
        let (kind, rest) = text.split_once(':').ok_or_else(error)?;
        let kind = ItemKind::parse(kind).ok_or_else(error)?;
        let parts: Vec<&str> = rest.split('/').collect();
        let item = match parts.as_slice() {
            [source, scope, name] => ItemRef::new(kind, *source, *scope, *name, None),
            [source, scope, name, part] => {
                ItemRef::new(kind, *source, *scope, *name, Some((*part).to_string()))
            }
            _ => return Err(error()),
        };
        if item.is_valid() {
            Ok(item)
        } else {
            Err(error())
        }
    }
}

impl fmt::Display for ItemRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}/{}/{}",
            self.kind.as_str(),
            self.source,
            self.scope,
            self.name
        )?;
        if let Some(part) = &self.part {
            write!(f, "/{part}")?;
        }
        Ok(())
    }
}

impl ItemRef {
    /// A reference from its parts.
    #[must_use]
    pub fn new(
        kind: ItemKind,
        source: impl Into<String>,
        scope: impl Into<String>,
        name: impl Into<String>,
        part: Option<String>,
    ) -> ItemRef {
        ItemRef {
            kind,
            source: source.into(),
            scope: scope.into(),
            name: name.into(),
            part,
        }
    }

    /// Whether every part is a plain name (see
    /// [`WorkloadRef::is_part`](crate::model::WorkloadRef::is_part)).
    #[must_use]
    pub fn is_valid(&self) -> bool {
        use crate::model::WorkloadRef;
        WorkloadRef::is_part(&self.source)
            && WorkloadRef::is_part(&self.scope)
            && WorkloadRef::is_part(&self.name)
            && self.part.as_deref().is_none_or(WorkloadRef::is_part)
    }

    /// The workload it belongs to, for an image.
    #[must_use]
    pub fn workload(&self) -> crate::model::WorkloadRef {
        crate::model::WorkloadRef::new(&self.source, &self.scope, &self.name)
    }

    /// Whether `pattern` matches it: the written reference with `*`
    /// standing for any run of characters (`image:cluster/db/*`,
    /// `*/postgres*`).
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::updates::ItemRef;
    ///
    /// let item: ItemRef = "image:cluster/db/main/postgres".parse().unwrap();
    /// assert!(item.matches("image:cluster/db/*"));
    /// assert!(item.matches("*/postgres*"));
    /// assert!(item.matches("*"));
    /// assert!(!item.matches("image:cluster/web/*"));
    /// ```
    #[must_use]
    pub fn matches(&self, pattern: &str) -> bool {
        glob(pattern.as_bytes(), self.to_string().as_bytes())
    }
}

/// `*` matches any run of bytes; everything else matches itself.
fn glob(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while t < text.len() {
        if p < pattern.len() && pattern[p] == b'*' {
            star = Some(p);
            mark = t;
            p += 1;
        } else if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if let Some(s) = star {
            p = s + 1;
            mark += 1;
            t = mark;
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&b| b == b'*')
}

/// A container image reference: `registry/repository[:tag][@digest]`.
///
/// Read the way container engines read one: with no registry the default
/// one (`docker.io`) is meant, and a one-part repository there is under
/// `library/`.
///
/// # Examples
///
/// ```
/// use paapeos_core::updates::ImageRef;
///
/// let image: ImageRef = "nginx:1.25.3".parse().unwrap();
/// assert_eq!(image.registry, "docker.io");
/// assert_eq!(image.repository, "library/nginx");
/// assert_eq!(image.tag.as_deref(), Some("1.25.3"));
///
/// let pinned: ImageRef = "192.0.2.10:5000/lab/site:2.0.1@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
///     .parse().unwrap();
/// assert_eq!(pinned.registry, "192.0.2.10:5000");
/// assert_eq!(pinned.repository, "lab/site");
/// assert!(pinned.digest.is_some());
/// assert_eq!(pinned.to_string().parse::<ImageRef>().unwrap(), pinned);
/// assert!("Bad Image".parse::<ImageRef>().is_err());
/// ```
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub struct ImageRef {
    /// The registry's host and port.
    pub registry: String,
    /// The repository in it.
    pub repository: String,
    /// The tag, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// The digest (`sha256:<64 hex>`), when it is pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// The registry an image without one comes from.
pub const DEFAULT_REGISTRY: &str = "docker.io";

/// The text is not an image reference.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("\"{0}\" is not an image reference")]
pub struct ImageRefError(pub String);

impl std::str::FromStr for ImageRef {
    type Err = ImageRefError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = || ImageRefError(text.chars().take(300).collect());
        if text.is_empty() || text.len() > 512 {
            return Err(error());
        }
        let (rest, digest) = match text.split_once('@') {
            Some((rest, digest)) => {
                if !is_digest(digest) {
                    return Err(error());
                }
                (rest, Some(digest.to_string()))
            }
            None => (text, None),
        };
        // A tag is after the last ':' that comes after the last '/'.
        let slash = rest.rfind('/').map_or(0, |i| i + 1);
        let (name, tag) = match rest[slash..].rfind(':') {
            Some(i) => (&rest[..slash + i], Some(rest[slash + i + 1..].to_string())),
            None => (rest, None),
        };
        if tag.as_deref().is_some_and(|tag| !is_tag(tag)) {
            return Err(error());
        }
        let (registry, repository) = match name.split_once('/') {
            Some((first, path))
                if first.contains('.') || first.contains(':') || first == "localhost" =>
            {
                (first.to_string(), path.to_string())
            }
            _ if name.contains('/') => (DEFAULT_REGISTRY.to_string(), name.to_string()),
            _ => (DEFAULT_REGISTRY.to_string(), format!("library/{name}")),
        };
        if !is_host(&registry) || !is_repository(&repository) {
            return Err(error());
        }
        Ok(ImageRef {
            registry,
            repository,
            tag,
            digest,
        })
    }
}

impl fmt::Display for ImageRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.registry, self.repository)?;
        if let Some(tag) = &self.tag {
            write!(f, ":{tag}")?;
        }
        if let Some(digest) = &self.digest {
            write!(f, "@{digest}")?;
        }
        Ok(())
    }
}

impl ImageRef {
    /// The same image at `tag` pinned to `digest`: what an update writes.
    #[must_use]
    pub fn pinned(&self, tag: Option<&str>, digest: &str) -> ImageRef {
        ImageRef {
            registry: self.registry.clone(),
            repository: self.repository.clone(),
            tag: tag.map(str::to_string).or_else(|| self.tag.clone()),
            digest: Some(digest.to_string()),
        }
    }

    /// Whether `a` and `b` name the same image, however each is written
    /// (`nginx:1.25` is `docker.io/library/nginx:1.25`); references whose
    /// digests are the same but one is cut short are the same too (see
    /// [`same_reference`]); texts that are not image references are compared
    /// as they are.
    ///
    /// ```
    /// use paapeos_core::updates::ImageRef;
    ///
    /// assert!(ImageRef::same("nginx:1.25", "docker.io/library/nginx:1.25"));
    /// assert!(!ImageRef::same("nginx:1.25", "nginx:1.26"));
    /// assert!(ImageRef::same("latest@31757ca2", "latest@31757ca295c4"));
    /// ```
    #[must_use]
    pub fn same(a: &str, b: &str) -> bool {
        match (a.parse::<ImageRef>(), b.parse::<ImageRef>()) {
            (Ok(a), Ok(b)) => a == b,
            _ => a == b || same_reference(a, b),
        }
    }

    /// The tag, or `latest` when there is none, as engines read it.
    #[must_use]
    pub fn tag_or_latest(&self) -> &str {
        self.tag.as_deref().unwrap_or("latest")
    }
}

/// Whether `text` is `sha256:` and 64 lowercase hex digits.
#[must_use]
pub fn is_digest(text: &str) -> bool {
    text.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// Splits a reference into its repository, tag and optional digest. A bare
/// word is read as a tag (`latest@31757ca2`), and an optional `sha256:` is
/// kept out of the returned digest.
fn reference_parts(text: &str) -> (&str, &str, Option<&str>) {
    let (named, digest) = match text.split_once('@') {
        Some((named, digest)) => (named, Some(digest)),
        None => (text, None),
    };
    let slash = named.rfind('/');
    let after = slash.map_or(0, |index| index + 1);
    let (repository, tag) = match named[after..].rfind(':') {
        Some(index) => {
            let colon = after + index;
            (&named[..colon], &named[colon + 1..])
        }
        None if slash.is_some() => (named, "latest"),
        None => ("", named),
    };
    (repository, tag, digest)
}

fn digest_hex(text: &str) -> Option<String> {
    let hex = text.strip_prefix("sha256:").unwrap_or(text);
    (!hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hex.to_ascii_lowercase())
}

/// Whether two image references are the same: their tags (and repositories,
/// when both write one) are equal, and either neither has a digest, or both
/// have one where the shorter is a beginning of the longer with at least
/// eight hexadecimal characters. A digest may omit `sha256:`.
///
/// # Examples
///
/// ```
/// use paapeos_core::updates::same_reference;
///
/// assert!(same_reference("latest@31757ca2", "latest@31757ca295c4"));
/// assert!(same_reference("latest@31757ca295c4", "latest@sha256:31757ca2"));
/// assert!(!same_reference("latest@31757ca", "latest@31757ca295c4"));
/// assert!(!same_reference("latest@31757ca2", "stable@31757ca2"));
/// ```
#[must_use]
pub fn same_reference(a: &str, b: &str) -> bool {
    let (a_repository, a_tag, a_digest) = reference_parts(a);
    let (b_repository, b_tag, b_digest) = reference_parts(b);
    if a_tag != b_tag {
        return false;
    }
    if !a_repository.is_empty() && !b_repository.is_empty() && a_repository != b_repository {
        return false;
    }
    match (a_digest, b_digest) {
        (None, None) => true,
        (Some(a), Some(b)) => match (digest_hex(a), digest_hex(b)) {
            (Some(a), Some(b)) => {
                let (shorter, longer) = if a.len() <= b.len() {
                    (a.as_str(), b.as_str())
                } else {
                    (b.as_str(), a.as_str())
                };
                shorter.len() >= 8 && longer.starts_with(shorter)
            }
            _ => a == b,
        },
        _ => false,
    }
}

pub(crate) fn is_tag(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 128
        && text
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

pub(crate) fn is_host(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 253
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
}

pub(crate) fn is_repository(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 255
        && text.split('/').all(|part| {
            !part.is_empty()
                && part.chars().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-')
                })
                && part
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

/// What an item is like, as its adapter could tell.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Traits {
    /// It keeps data of its own: replicas with storage, volumes.
    #[serde(default)]
    pub stateful: bool,
    /// Its adapter recognised a database.
    #[serde(default)]
    pub database: bool,
    /// Whether it is reached from outside the lab; `None` when the adapter
    /// cannot tell, which the policy reads as exposed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposed: Option<bool>,
    /// Whether what it runs is declared in a file beside it, which has to be
    /// changed with it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_a_file: bool,
    /// Why its adapter will not let it be updated alone, when it will not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caution: Option<Caution>,
}

/// Why an adapter keeps an item from being updated alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Caution {
    /// It runs paapeOS itself: if the update broke it, nothing would be
    /// left to put it back. Only a person updates it.
    RunsPaapeos,
    /// Its instances start one after the other, each waiting for the one
    /// before to be ready: a broken version blocks putting the previous
    /// one back until a person removes the stuck instance. Never updated by
    /// paapeOS, not even when a person asks.
    OrderedStart,
}

impl Caution {
    /// Whether a person may still ask for it.
    #[must_use]
    pub fn person_may(self) -> bool {
        matches!(self, Caution::RunsPaapeos)
    }

    /// Its name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Caution::RunsPaapeos => "runs_paapeos",
            Caution::OrderedStart => "ordered_start",
        }
    }
}

/// How an item is doing, as the source of its workload says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ItemHealth {
    /// Instances ready.
    pub ready: u64,
    /// Instances wanted.
    pub desired: u64,
    /// Whether its latest change has rolled out (every instance ready,
    /// updated and its definition seen).
    pub rolled_out: bool,
    /// Whether an instance of its latest version cannot start (its image
    /// cannot be pulled, it crashes in a loop, its rollout gave up): no
    /// need to wait for the deadline to know it got worse.
    #[serde(default)]
    pub failing: bool,
    /// How many times the containers of its current version restarted, in
    /// all: a count that grows after a change means it crashes.
    #[serde(default)]
    pub restarts: u64,
}

impl ItemHealth {
    /// Whether it is healthy: rolled out and every instance ready.
    #[must_use]
    pub fn healthy(&self) -> bool {
        !self.failing && self.rolled_out && self.ready >= self.desired
    }

    /// Whether `self`, after a change, is no worse than `before`: rolled
    /// out, with at least as many ready (and all wanted ones ready when
    /// they all were).
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::updates::ItemHealth;
    ///
    /// let before = ItemHealth { ready: 2, desired: 2, rolled_out: true, failing: false, restarts: 0 };
    /// assert!(ItemHealth { ready: 2, desired: 2, rolled_out: true, failing: false, restarts: 0 }.no_worse_than(&before));
    /// assert!(!ItemHealth { ready: 1, desired: 2, rolled_out: true, failing: false, restarts: 0 }.no_worse_than(&before));
    /// assert!(!ItemHealth { ready: 2, desired: 2, rolled_out: false, failing: false, restarts: 0 }.no_worse_than(&before));
    /// ```
    #[must_use]
    pub fn no_worse_than(&self, before: &ItemHealth) -> bool {
        !self.failing
            && self.rolled_out
            && self.ready >= before.ready.min(self.desired)
            && (!before.healthy() || self.ready >= self.desired)
    }
}

/// What is installed in an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Installed {
    /// A container image.
    Image {
        /// The reference as declared.
        image: ImageRef,
        /// The digest the instances run, when the source says.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        running: Option<String>,
    },
    /// A machine's system packages.
    Packages(packages::PackageReport),
    /// A part of paapeOS.
    Paapeos {
        /// Its version.
        version: String,
    },
    /// An installed app.
    App {
        /// Its version.
        version: String,
        /// Exactly what is installed, `<id>:<version>@sha256:<digest>` as
        /// its index [wrote it](index::Entry::exact), without the digest
        /// when it was installed by hand.
        exact: String,
        /// The id of the index it came from; `None` when it was installed
        /// by hand, and then no index offers it anything.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<String>,
        /// The address that index was read from.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        address: Option<String>,
    },
    /// A program the server keeps.
    Program {
        /// Its version.
        version: String,
        /// Exactly what is kept, `<key>:<version>@sha256:<digest>`.
        exact: String,
        /// The id of the index it came from.
        index: String,
        /// The address that index was read from.
        address: String,
    },
}

impl Installed {
    /// The index it came from and the address that index was read from,
    /// for an app or a program that came from one.
    #[must_use]
    pub fn origin(&self) -> Option<(&str, &str)> {
        match self {
            Installed::App {
                index: Some(index),
                address: Some(address),
                ..
            }
            | Installed::Program { index, address, .. } => Some((index, address)),
            _ => None,
        }
    }
}

/// One item as an inventory adapter reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InstalledItem {
    /// Which item.
    pub item: ItemRef,
    /// What is installed.
    pub installed: Installed,
    /// What it is like.
    #[serde(default)]
    pub traits: Traits,
    /// How it is doing, when the source says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<ItemHealth>,
    /// What the source knows of the product it belongs to, when it can tell:
    /// a Helm release or chart, or a label shared by its workloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<products::ProductHint>,
}

/// How bad an advisory is.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Its source gave no severity.
    #[default]
    Unknown,
    /// Low.
    Low,
    /// Medium.
    Medium,
    /// High.
    High,
    /// Critical.
    Critical,
}

impl Severity {
    /// The severity of a CVSS base score, in tenths (`98` is 9.8).
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::updates::Severity;
    ///
    /// assert_eq!(Severity::from_score(98), Severity::Critical);
    /// assert_eq!(Severity::from_score(75), Severity::High);
    /// assert_eq!(Severity::from_score(0), Severity::Unknown);
    /// ```
    #[must_use]
    pub fn from_score(tenths: u8) -> Severity {
        match tenths {
            90.. => Severity::Critical,
            70..=89 => Severity::High,
            40..=69 => Severity::Medium,
            1..=39 => Severity::Low,
            0 => Severity::Unknown,
        }
    }

    /// Its text key.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Unknown => "unknown",
            Severity::Low => "low",
            Severity::Medium => "medium",
            Severity::High => "high",
            Severity::Critical => "critical",
        }
    }
}

/// One known vulnerability that affects an installed version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Advisory {
    /// Its id in its source (`GHSA-...`, `DSA-...`, `CVE-...`).
    pub id: String,
    /// Other ids of the same thing, CVE ids among them.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// One line on what it is. **Outside text.**
    #[serde(default)]
    pub summary: String,
    /// How bad it is.
    #[serde(default)]
    pub severity: Severity,
    /// The package it is in.
    #[serde(default)]
    pub package: String,
    /// The versions that fix it, when known.
    #[serde(default)]
    pub fixed: Vec<String>,
    /// Where to read more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Whether it is known to be exploited; `None` when not checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exploited: Option<bool>,
    /// The predicted probability of exploitation in the next 30 days, in
    /// thousandths; `None` when not checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epss: Option<u16>,
}

impl Advisory {
    /// Its CVE ids: its own id when it is one, and its aliases that are.
    #[must_use]
    pub fn cves(&self) -> Vec<String> {
        std::iter::once(&self.id)
            .chain(&self.aliases)
            .filter(|id| id.starts_with("CVE-"))
            .cloned()
            .collect()
    }

    /// The id people know it by: its first CVE id, or its own.
    #[must_use]
    pub fn name(&self) -> &str {
        std::iter::once(&self.id)
            .chain(&self.aliases)
            .find(|id| id.starts_with("CVE-"))
            .unwrap_or(&self.id)
    }
}

/// The `scope` of a [`Coverage::Checked`] that read a system's packages and
/// the Python, Node and Rust libraries beside them.
pub const SCOPE_LIBRARIES: &str = "os_packages_and_libraries";

/// Whether, and how far, an item's vulnerabilities were looked at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Coverage {
    /// Its packages were checked against advisories.
    Checked {
        /// When.
        at: u64,
        /// What was read: `os_packages` for a system's packages only, or
        /// [`SCOPE_LIBRARIES`].
        scope: String,
    },
    /// It was checked, but not all of it (a file too large to read, or a
    /// source with more advisories than one scan reads): what is listed is
    /// true, and there may be more.
    Partial {
        /// When.
        at: u64,
        /// What was left out.
        reason: String,
    },
    /// The source that would check it is off.
    NotChecked,
    /// Nothing this build reads can tell (an image with no package database
    /// or library it knows, a system its sources do not cover).
    Unsupported {
        /// Why.
        reason: String,
    },
    /// The image is larger than the limits allow reading.
    TooLarge,
    /// Checking failed.
    Failed {
        /// Why.
        reason: String,
    },
}

impl Coverage {
    /// Whether "no advisories" means none were found.
    #[must_use]
    pub fn checked(&self) -> bool {
        matches!(self, Coverage::Checked { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::same_reference;

    #[test]
    fn the_same_reference_is_the_same() {
        assert!(same_reference("latest@31757ca295c4", "latest@31757ca295c4"));
        assert!(same_reference(
            "latest@sha256:31757ca295c4",
            "latest@31757ca295c4"
        ));
    }

    #[test]
    fn one_digest_beginning_the_other_is_the_same_either_way() {
        assert!(same_reference("latest@31757ca2", "latest@31757ca295c4"));
        assert!(same_reference("latest@31757ca295c4", "latest@31757ca2"));
    }

    #[test]
    fn different_digests_are_different() {
        assert!(!same_reference("latest@31757ca2", "latest@41757ca295c4"));
        assert!(!same_reference(
            "latest@31757ca295c4",
            "latest@31757ca295c5"
        ));
    }

    #[test]
    fn a_prefix_shorter_than_eight_hex_characters_is_not_enough() {
        assert!(!same_reference("latest@31757ca", "latest@31757ca295c4"));
        assert!(!same_reference("latest@31757ca295c4", "latest@31757ca"));
        assert!(!same_reference("latest@31757ca", "latest@31757ca"));
    }

    #[test]
    fn a_reference_without_a_digest_is_only_the_same_as_another_without_one() {
        assert!(same_reference("latest", "latest"));
        assert!(!same_reference("latest", "latest@31757ca295c4"));
        assert!(!same_reference("latest@31757ca295c4", "latest"));
    }

    #[test]
    fn different_tags_are_different() {
        assert!(!same_reference("latest@31757ca2", "stable@31757ca2"));
        assert!(!same_reference("1.0.0@31757ca295c4", "1.0.1@31757ca295c4"));
    }
}
