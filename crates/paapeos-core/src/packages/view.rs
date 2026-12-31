//! What the API answers about packages.

use super::contents::{Kept, Room};
use super::copy::{CopyJob, CopyState, Progress};
use super::name::{PackageKind, PackageRef};
use super::repository::Offer;
use super::sum::Sum;
use super::uses::{Known, Uses};
use super::ways::Way;
use crate::network::address::{reach, Reach};
use crate::section::Failure;
use crate::updates::ItemRef;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

/// Where a repository is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Place {
    /// On the network.
    Network,
    /// In a cloud.
    Cloud,
    /// A place this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl Place {
    /// Where a repository is whose address the server resolves to
    /// `addresses`. One private address is enough for the network: a
    /// machine there may have a public IPv6 address beside it. `None` when
    /// nothing tells.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::packages::Place;
    ///
    /// let of = |a: &[&str]| Place::of(&a.iter().map(|a| a.parse().unwrap()).collect::<Vec<_>>());
    /// assert_eq!(of(&["10.0.0.5"]), Some(Place::Network));
    /// assert_eq!(of(&["2600::5", "10.0.0.5"]), Some(Place::Network));
    /// assert_eq!(of(&["9.9.9.9"]), Some(Place::Cloud));
    /// assert_eq!(of(&[]), None);
    /// ```
    #[must_use]
    pub fn of(addresses: &[IpAddr]) -> Option<Place> {
        let is = |wanted: &[Reach]| {
            addresses
                .iter()
                .any(|address| wanted.contains(&reach(*address)))
        };
        if is(&[Reach::Private, Reach::SharedNat, Reach::Loopback]) {
            Some(Place::Network)
        } else if is(&[Reach::Public]) {
            Some(Place::Cloud)
        } else {
            None
        }
    }
}

/// `GET /api/v1/packages`: every repository, and the copies.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Packages {
    /// Every repository, in configuration order; empty when none is
    /// configured.
    pub repositories: Vec<RepositoryView>,
    /// The copies that have not ended, and the last that did, newest first.
    #[serde(default)]
    pub copies: Vec<CopyView>,
    /// What takes most room, over every repository, the largest first; at
    /// most [`LARGEST_MAX`].
    #[serde(default)]
    pub largest: Vec<Largest>,
    /// How far the uses of images can be trusted.
    #[serde(default)]
    pub uses: Known,
}

/// How many things [`Packages::largest`] names.
pub const LARGEST_MAX: usize = 60;

/// One thing among those that take most room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Largest {
    /// The id of the repository it is in.
    pub repository: String,
    /// Its kind.
    pub kind: PackageKind,
    /// Its name.
    pub name: String,
    /// The bytes of its content, as [`PackageView::bytes`].
    pub bytes: u64,
    /// How many versions it has there.
    pub versions: u64,
}

impl Packages {
    /// Fills [`Packages::largest`] from what each repository holds.
    #[must_use]
    pub fn with_largest<'a>(
        mut self,
        held: impl IntoIterator<Item = (&'a str, &'a [PackageView])>,
    ) -> Packages {
        let mut all: Vec<Largest> = held
            .into_iter()
            .flat_map(|(repository, packages)| {
                packages.iter().map(move |package| Largest {
                    repository: repository.to_string(),
                    kind: package.kind,
                    name: package.name.clone(),
                    bytes: package.bytes,
                    versions: package.versions.len() as u64,
                })
            })
            .filter(|one| one.bytes > 0)
            .collect();
        all.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
        all.truncate(LARGEST_MAX);
        self.largest = all;
        self
    }
}

/// One repository, as it was last read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RepositoryView {
    /// The id of its service.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// Its address.
    pub address: String,
    /// Where it is; `None` while its name does not resolve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// What it can do for each kind; empty until it was read.
    pub offers: Vec<Offer>,
    /// The room its content takes.
    pub room: Room,
    /// Whether the room asks for attention.
    pub nearly_full: bool,
    /// When it was last read, unix seconds; `None` before the first time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<u64>,
    /// Why the last read took nothing, when it did not: what is shown is
    /// then of an earlier one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    /// How many versions are not shown because of their names.
    #[serde(default)]
    pub left_out: u64,
    /// Whether it holds more than is read ([`VERSIONS_MAX`](super::VERSIONS_MAX)).
    #[serde(default)]
    pub more: bool,
    /// How many different things it holds.
    #[serde(default)]
    pub packages: u64,
}

/// `GET /api/v1/packages/repositories/{repository}`: a repository and what
/// it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RepositoryContents {
    /// The repository.
    pub repository: RepositoryView,
    /// What it holds, what takes most room first.
    pub packages: Vec<PackageView>,
    /// How far the uses of images can be trusted.
    #[serde(default)]
    pub uses: Known,
}

/// `GET /api/v1/packages/repositories/{repository}/ways`: how a device uses
/// a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RepositoryWays {
    /// The id of the repository.
    pub repository: String,
    /// The name people read.
    pub name: String,
    /// The address the devices take it by.
    pub address: String,
    /// Where it is; `None` while its name does not resolve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// The version the lines name, when they are of one thing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<PackageRef>,
    /// The ways, for each kind it keeps.
    pub kinds: Vec<KindWays>,
}

/// How a device uses what a repository keeps of one kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KindWays {
    /// The kind.
    pub kind: PackageKind,
    /// One for each system or program.
    pub ways: Vec<Way>,
}

/// One thing a repository holds, with its versions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PackageView {
    /// Its kind.
    pub kind: PackageKind,
    /// Its name.
    pub name: String,
    /// The bytes of its content, each content once. A part that another
    /// thing has too is counted in both.
    #[serde(default)]
    pub bytes: u64,
    /// Whether something of it could not be measured.
    #[serde(default)]
    pub at_least: bool,
    /// Its versions, the last sent first.
    pub versions: Vec<VersionView>,
}

/// One version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VersionView {
    /// Which: what the actions take.
    pub package: PackageRef,
    /// What it is, whatever its name: what a copy is asked with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<Sum>,
    /// Its bytes, all of them, also those other versions share; `None` when
    /// they are not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// The platforms it is for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<String>,
    /// When it was sent, RFC 3339, when the repository says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    /// Who sent it, when the repository says. **Outside text.**
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_by: Option<String>,
    /// Its page, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// What runs it. Always empty for what is no image: nobody can tell.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub used_by: Vec<ItemRef>,
}

impl VersionView {
    /// `kept`, used by `used_by`.
    #[must_use]
    pub fn of(kept: &Kept, used_by: Vec<ItemRef>) -> VersionView {
        let contents = kept.contents.as_ref();
        VersionView {
            package: kept.package().clone(),
            digest: kept.digest().cloned(),
            size: contents.and_then(super::Contents::size),
            platforms: contents
                .map(|contents| contents.platforms.clone())
                .unwrap_or_default(),
            sent_at: kept.held.sent_at.clone(),
            sent_by: kept.held.sent_by.clone(),
            url: kept.held.url.clone(),
            used_by,
        }
    }
}

/// What `kept` is, thing by thing, what takes most room first. `uses` and
/// `host` say what runs each image.
///
/// One platform of an image that another version names is a part of that
/// version, and no version of its own.
#[must_use]
pub fn listed(kept: &[Kept], uses: &Uses, host: Option<&str>) -> Vec<PackageView> {
    let mut things: BTreeMap<(PackageKind, &str), Vec<&Kept>> = BTreeMap::new();
    for version in kept {
        let package = version.package();
        let thing = things.entry((package.kind(), package.name())).or_default();
        thing.push(version);
    }
    let mut all: Vec<PackageView> = things
        .into_iter()
        .map(|((kind, name), kept)| {
            let mut seen = BTreeSet::new();
            let (mut bytes, mut at_least) = (0u64, false);
            for version in &kept {
                let Some(contents) = &version.contents else {
                    at_least = true;
                    continue;
                };
                for part in &contents.parts {
                    if part.sum.as_ref().is_some_and(|sum| !seen.insert(sum)) {
                        continue;
                    }
                    match part.size {
                        Some(size) => bytes = bytes.saturating_add(size),
                        None => at_least = true,
                    }
                }
            }
            // What each version is made of besides its own root.
            let parts: BTreeSet<&str> = kept
                .iter()
                .filter_map(|version| version.contents.as_ref())
                .flat_map(|contents| {
                    let own = contents.digest();
                    contents.descriptions().filter(move |sum| Some(*sum) != own)
                })
                .map(Sum::as_str)
                .collect();
            let mut versions: Vec<VersionView> = kept
                .iter()
                .filter(|version| !parts.contains(version.package().version()))
                .map(|version| {
                    let used = uses.of_version(version, host);
                    VersionView::of(version, used.into_iter().cloned().collect())
                })
                .collect();
            versions.sort_by(|a, b| b.sent_at.cmp(&a.sent_at));
            PackageView {
                kind,
                name: name.to_string(),
                bytes,
                at_least,
                versions,
            }
        })
        .collect();
    all.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    all
}

/// A copy, as it is shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CopyView {
    /// Its id: the one of its operation.
    pub id: String,
    /// What is copied.
    pub from: PackageRef,
    /// What it will be.
    pub to: PackageRef,
    /// Where it stands.
    pub state: CopyState,
    /// How far it came.
    pub progress: Progress,
    /// Whether what arrived was, or will be, compared with a sum the source
    /// gave.
    pub compared: bool,
    /// Who asked.
    pub asked_by: String,
    /// When, unix seconds.
    pub asked: u64,
    /// When it last moved, unix seconds.
    pub updated: u64,
    /// When it is tried again, unix seconds, when it was cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub again: Option<u64>,
    /// Why it was cut or ended. May quote a repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl From<&CopyJob> for CopyView {
    fn from(job: &CopyJob) -> CopyView {
        CopyView {
            id: job.id.clone(),
            from: job.from.clone(),
            to: job.to.clone(),
            state: job.state,
            progress: job.progress(),
            compared: job.compared(),
            asked_by: job.asked_by.clone(),
            asked: job.asked,
            updated: job.updated,
            again: job.not_before,
            detail: job.detail.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{kept, kept_file, kept_index, sum};
    use super::super::Upload;
    use super::*;

    #[test]
    fn a_reserved_address_says_nothing_of_the_place() {
        assert_eq!(Place::of(&["192.0.2.7".parse().unwrap()]), None);
        assert_eq!(
            Place::of(&["100.64.0.9".parse().unwrap()]),
            Some(Place::Network)
        );
    }

    #[test]
    fn a_version_is_shown_with_what_is_known() {
        let image = kept("image:nas/lab/site@1", &[(1, 100)], 9);
        let used = vec!["image:cluster/web/site/app".parse().unwrap()];
        let shown = VersionView::of(&image, used.clone());
        assert_eq!((shown.size, shown.used_by), (Some(101), used));
        assert!(shown.digest.is_some());
        let mut unread = kept_file("deb:nas/tool@1", 1, Some(1));
        unread.contents = None;
        let shown = serde_json::to_value(VersionView::of(&unread, vec![])).unwrap();
        assert_eq!(shown, serde_json::json!({ "package": "deb:nas/tool@1" }));
    }

    #[test]
    fn things_are_listed_by_the_room_they_take() {
        let platform = sum(7);
        let mut old = kept("image:nas/lab/site@1", &[(1, 100), (2, 10)], 3);
        old.held.sent_at = Some("2026-01-02T03:04:05Z".into());
        let mut new = kept("image:nas/lab/site@2", &[(1, 100), (4, 20)], 5);
        new.held.sent_at = Some("2026-02-02T03:04:05Z".into());
        let held = [
            kept_file("deb:nas/tool@1", 6, Some(7)),
            old,
            new,
            kept_index("image:nas/lab/many@1", &[7, 8], 9),
            kept(&format!("image:nas/lab/many@{platform}"), &[(11, 5)], 7),
            kept(&format!("image:nas/lab/many@{}", sum(6)), &[(11, 5)], 6),
        ];
        let all = listed(&held, &Uses::default(), None);
        let names: Vec<(&str, u64, usize)> = all
            .iter()
            .map(|one| (one.name.as_str(), one.bytes, one.versions.len()))
            .collect();
        // 100 + 10 + 20 and two roots; the untagged image is a version, and
        // the platform of the tagged one is not.
        assert_eq!(names[0], ("lab/site", 132, 2));
        assert_eq!(all[0].versions[0].package.version(), "2", "the last first");
        assert!(names.contains(&("lab/many", 9, 2)));
        let packages = Packages::default().with_largest([("nas", all.as_slice())]);
        assert_eq!(packages.largest[0].name, "lab/site");
        assert_eq!(packages.largest.len(), 3);
    }

    #[test]
    fn a_copy_is_shown_without_its_session() {
        let image = kept("image:nas/lab/site@1", &[(1, 100)], 9);
        let mut job = CopyJob::new(
            "op-1",
            image.package().clone(),
            "image:cloud/lab/site@1".parse().unwrap(),
            image.contents.unwrap(),
            "ana",
            5,
        );
        job.at(
            Some(Upload {
                session: "secret".into(),
                offset: 40,
            }),
            6,
        );
        let view = CopyView::from(&job);
        assert_eq!((view.progress.bytes, view.progress.of), (40, Some(101)));
        let json = serde_json::to_string(&view).unwrap();
        assert!(!json.contains("secret"));
        assert_eq!(serde_json::from_str::<CopyView>(&json).unwrap(), view);
    }
}
