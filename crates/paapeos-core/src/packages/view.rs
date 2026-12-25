//! What the API answers about packages.

use super::contents::{Kept, Room};
use super::copy::{CopyJob, CopyState, Progress};
use super::name::{PackageKind, PackageRef};
use super::repository::Offer;
use super::sum::Sum;
use super::uses::Known;
use crate::network::address::{reach, Reach};
use crate::updates::ItemRef;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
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
    /// How far the uses of images can be trusted.
    #[serde(default)]
    pub uses: Known,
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
    pub error: Option<String>,
    /// How many versions are not shown because of their names.
    #[serde(default)]
    pub left_out: u64,
}

/// `GET /api/v1/packages/{repository}`: one thing a repository holds, with
/// its versions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PackageView {
    /// Its kind.
    pub kind: PackageKind,
    /// Its name.
    pub name: String,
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
    use super::super::testing::{kept, kept_file};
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
