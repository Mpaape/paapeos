//! What of an image is in use, and whether a version may be deleted.

use super::contents::{Contents, Kept};
use super::name::{PackageKind, PackageRef};
use super::repository::Deletion;
use crate::updates::{ImageRef, Installed, InstalledItem, ItemRef};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One thing that runs an image, as the updates know it (ADR 34).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageUse {
    /// What runs it.
    pub item: ItemRef,
    /// The image as it is declared: what is asked for at the next start.
    pub image: ImageRef,
    /// The digest it runs now, when its source says.
    pub running: Option<String>,
}

/// What is known of the images in use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Uses {
    /// Every use that is known.
    pub images: Vec<ImageUse>,
    /// How far that can be trusted.
    pub known: Known,
}

/// How far the known uses can be trusted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Known {
    /// Nothing is set up here that could tell what runs an image.
    #[default]
    Nobody,
    /// Every source answered.
    All,
    /// Some source did not answer: there may be uses nobody told.
    Some {
        /// The sources that did not, by id.
        silent: Vec<String>,
    },
    /// A state this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl Uses {
    /// The uses among `items`, the inventory of the updates. `silent` are
    /// the sources of it that did not answer; `configured` is whether there
    /// is any source at all.
    #[must_use]
    pub fn of(items: &[InstalledItem], silent: Vec<String>, configured: bool) -> Uses {
        let images = items
            .iter()
            .filter_map(|item| match &item.installed {
                Installed::Image { image, running } => Some(ImageUse {
                    item: item.item.clone(),
                    image: image.clone(),
                    running: running.clone(),
                }),
                _ => None,
            })
            .collect();
        let known = if !configured {
            Known::Nobody
        } else if silent.is_empty() {
            Known::All
        } else {
            Known::Some { silent }
        };
        Uses { images, known }
    }

    /// What uses `version`, a version of a repository whose images are taken
    /// by `host`: what runs its digest, from whatever address it was taken,
    /// and what is declared with its address and its tag or digest.
    /// Nothing for a kind that is no image: nobody can tell.
    #[must_use]
    pub fn of_version(&self, version: &Kept, host: Option<&str>) -> Vec<&ItemRef> {
        let package = version.package();
        if package.kind() != PackageKind::Image {
            return Vec::new();
        }
        let descriptions: Vec<&str> = version
            .contents
            .iter()
            .flat_map(Contents::descriptions)
            .map(super::Sum::as_str)
            .collect();
        let is_it = |digest: &str| digest == package.version() || descriptions.contains(&digest);
        self.images
            .iter()
            .filter(|used| {
                let declared = || match &used.image.digest {
                    // A digest wins over the tag beside it.
                    Some(digest) => is_it(digest),
                    None => {
                        used.image.tag_or_latest() == package.version()
                            && used.image.repository == package.name()
                            && host.is_some_and(|host| host == used.image.registry)
                    }
                };
                used.running.as_deref().is_some_and(is_it) || declared()
            })
            .map(|used| &used.item)
            .collect()
    }
}

/// What a delete would do, for the question before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Falls {
    /// Every version that goes, the one asked for first.
    pub versions: Vec<PackageRef>,
    /// It is only left out of the list, and no room is freed.
    pub only_hides: bool,
    /// Whether what runs images is known. When it is not, the question says
    /// that nobody knows whether something needs this.
    pub uses_known: bool,
}

/// Why a version is not deleted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DeleteRefusal {
    /// The repository has no such version, as it was last read.
    #[error("{0} is not in the repository")]
    NotThere(PackageRef),
    /// The repository deletes nothing when asked from here.
    #[error("this repository does not delete when asked from here: delete it on its own page")]
    NotOffered,
    /// Something runs it, or a version that would go with it.
    #[error("{version} is in use by {}", by.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "))]
    InUse {
        /// The version in use.
        version: PackageRef,
        /// What uses it.
        by: Vec<ItemRef>,
    },
    /// It is one platform of a version that stays.
    #[error("{0} is made of it: delete that one first")]
    PartOf(PackageRef),
    /// A source that knows what runs images did not answer.
    #[error("nothing is deleted while it is not known what runs: {} did not answer", .0.join(", "))]
    UsesUnknown(Vec<String>),
    /// What it is made of was not read, so what it takes along is not known.
    #[error("what {0} is made of could not be read, so it is not known what would go with it: read the repository again")]
    Unread(PackageRef),
}

/// Whether `package` may be deleted, and what goes with it. `kept` is all
/// the repository holds, `deletion` what a delete does there, `host` the
/// address its images are taken by.
///
/// Not knowing is not "no": when a source that would know what runs did not
/// answer, or what a version is made of was not read, nothing is deleted.
///
/// # Errors
///
/// The reason, in a sentence for people.
pub fn may_delete(
    package: &PackageRef,
    kept: &[Kept],
    deletion: Deletion,
    host: Option<&str>,
    uses: &Uses,
) -> Result<Falls, DeleteRefusal> {
    if matches!(deletion, Deletion::None | Deletion::Unknown) {
        return Err(DeleteRefusal::NotOffered);
    }
    let asked = kept
        .iter()
        .find(|version| version.package() == package)
        .ok_or_else(|| DeleteRefusal::NotThere(package.clone()))?;
    let mut falling = vec![asked];
    let is_image = package.kind() == PackageKind::Image;
    if is_image {
        match &uses.known {
            Known::Some { silent } => return Err(DeleteRefusal::UsesUnknown(silent.clone())),
            Known::Unknown => return Err(DeleteRefusal::UsesUnknown(vec!["a source".into()])),
            Known::Nobody | Known::All => {}
        }
        let digest = |version: &Kept| {
            version
                .digest()
                .cloned()
                .ok_or_else(|| DeleteRefusal::Unread(version.package().clone()))
        };
        let own = digest(asked)?;
        // One name of several is only a name: the content stays for the rest.
        let takes_the_content =
            deletion == Deletion::SameDigest || crate::updates::is_digest(package.version());
        for other in kept.iter().filter(|_| takes_the_content) {
            let of_the_name = other.package().kind() == PackageKind::Image
                && other.package().name() == package.name()
                && other.package() != package;
            if !of_the_name {
                continue;
            }
            // Not read, it may be the same image, or made of this one.
            if digest(other)? == own {
                if deletion == Deletion::SameDigest {
                    falling.push(other);
                }
            } else if other
                .contents
                .iter()
                .flat_map(Contents::descriptions)
                .any(|part| *part == own)
            {
                return Err(DeleteRefusal::PartOf(other.package().clone()));
            }
        }
        for version in &falling {
            let by: Vec<ItemRef> = uses
                .of_version(version, host)
                .into_iter()
                .cloned()
                .collect();
            if !by.is_empty() {
                return Err(DeleteRefusal::InUse {
                    version: version.package().clone(),
                    by,
                });
            }
        }
    }
    Ok(Falls {
        versions: falling
            .into_iter()
            .map(|version| version.package().clone())
            .collect(),
        only_hides: deletion == Deletion::Hides,
        uses_known: is_image && uses.known == Known::All,
    })
}

#[cfg(test)]
mod tests {
    use super::super::testing::{kept, kept_file, kept_index, sum};
    use super::*;

    const HOST: Option<&str> = Some("registry.example.org");

    fn used(image: &str, running: Option<u8>) -> ImageUse {
        ImageUse {
            item: "image:cluster/web/site/app".parse().unwrap(),
            image: image.parse().unwrap(),
            running: running.map(|n| sum(n).to_string()),
        }
    }

    fn all(images: Vec<ImageUse>) -> Uses {
        Uses {
            images,
            known: Known::All,
        }
    }

    fn site(version: &str) -> PackageRef {
        PackageRef::new(PackageKind::Image, "nas", "lab/site", version).unwrap()
    }

    #[test]
    fn what_runs_is_not_deleted_wherever_it_was_taken_from() {
        let kept = [kept("image:nas/lab/site@1", &[(1, 10)], 9)];
        for (what, uses) in [
            (
                "its address and tag",
                used("registry.example.org/lab/site:1", None),
            ),
            ("its digest", used("other.example.org/copy/site:7", Some(9))),
            (
                "pinned to its digest",
                used(&format!("other.example.org/copy/site@{}", sum(9)), None),
            ),
        ] {
            let refused = may_delete(&site("1"), &kept, Deletion::Alone, HOST, &all(vec![uses]));
            assert!(
                matches!(&refused, Err(DeleteRefusal::InUse { by, .. }) if by.len() == 1),
                "{what}: {refused:?}"
            );
        }
        for other in [
            used("registry.example.org/lab/site:2", Some(8)),
            used("other.example.org/lab/site:1", None),
            used(&format!("registry.example.org/lab/site:1@{}", sum(8)), None),
        ] {
            let falls = may_delete(&site("1"), &kept, Deletion::Alone, HOST, &all(vec![other]));
            assert_eq!(falls.unwrap().versions, [site("1")]);
        }
    }

    #[test]
    fn one_platform_that_runs_keeps_the_whole_image() {
        let kept = [kept_index("image:nas/lab/site@1", &[7, 8], 9)];
        let uses = all(vec![used("other.example.org/site:x", Some(8))]);
        assert!(matches!(
            may_delete(&site("1"), &kept, Deletion::Alone, HOST, &uses),
            Err(DeleteRefusal::InUse { .. })
        ));
    }

    #[test]
    fn a_silent_source_and_an_unread_image_stop_it() {
        let mut two = [
            kept("image:nas/lab/site@1", &[(1, 10)], 9),
            kept("image:nas/lab/site@2", &[(1, 10)], 8),
        ];
        let silent = Uses {
            images: vec![],
            known: Known::Some {
                silent: vec!["cluster".into()],
            },
        };
        let refused = may_delete(&site("1"), &two, Deletion::Alone, HOST, &silent).unwrap_err();
        assert!(refused.to_string().contains("cluster did not answer"));
        two[1].contents = None;
        assert_eq!(
            may_delete(&site("1"), &two, Deletion::SameDigest, HOST, &all(vec![])),
            Err(DeleteRefusal::Unread(site("2")))
        );
        assert!(may_delete(&site("1"), &two, Deletion::Alone, HOST, &all(vec![])).is_ok());
        assert_eq!(
            may_delete(&site("2"), &two, Deletion::Alone, HOST, &all(vec![])),
            Err(DeleteRefusal::Unread(site("2")))
        );
        // Nothing set up that could know: it is said, and a person decides.
        two[1] = kept("image:nas/lab/site@2", &[(1, 10)], 8);
        let falls = may_delete(&site("1"), &two, Deletion::Alone, HOST, &Uses::default());
        assert!(!falls.unwrap().uses_known);
    }

    #[test]
    fn tags_of_one_digest_fall_together_where_the_registry_does_so() {
        let kept = [
            kept("image:nas/lab/site@1.4", &[(1, 10)], 9),
            kept("image:nas/lab/site@1.4.2", &[(1, 10)], 9),
            kept("image:nas/lab/other@1.4", &[(1, 10)], 9),
        ];
        let nothing = all(vec![]);
        let falls = may_delete(&site("1.4"), &kept, Deletion::SameDigest, HOST, &nothing).unwrap();
        assert_eq!(falls.versions, [site("1.4"), site("1.4.2")]);
        assert!(falls.uses_known && !falls.only_hides);
        let alone = may_delete(&site("1.4"), &kept, Deletion::Alone, HOST, &nothing).unwrap();
        assert_eq!(alone.versions, [site("1.4")]);
        let uses = all(vec![used("registry.example.org/lab/site:1.4.2", None)]);
        assert_eq!(
            may_delete(&site("1.4"), &kept, Deletion::SameDigest, HOST, &uses),
            Err(DeleteRefusal::InUse {
                version: site("1.4.2"),
                by: vec!["image:cluster/web/site/app".parse().unwrap()],
            })
        );
    }

    #[test]
    fn a_platform_of_an_image_that_stays_is_not_taken_from_it() {
        let platform = sum(7).to_string();
        let kept = [
            kept_index("image:nas/lab/site@1", &[7, 8], 9),
            kept(&format!("image:nas/lab/site@{platform}"), &[(1, 10)], 7),
            kept("image:nas/lab/site@only-arm", &[(1, 10)], 7),
        ];
        let nothing = all(vec![]);
        assert_eq!(
            may_delete(&site(&platform), &kept, Deletion::Alone, HOST, &nothing),
            Err(DeleteRefusal::PartOf(site("1")))
        );
        assert!(may_delete(&site("1"), &kept, Deletion::Alone, HOST, &nothing).is_ok());
        // A second name of that platform is only a name, unless the digest
        // goes with it.
        assert!(may_delete(&site("only-arm"), &kept, Deletion::Alone, HOST, &nothing).is_ok());
        assert_eq!(
            may_delete(
                &site("only-arm"),
                &kept,
                Deletion::SameDigest,
                HOST,
                &nothing
            ),
            Err(DeleteRefusal::PartOf(site("1")))
        );
    }

    #[test]
    fn packages_are_deleted_as_the_repository_offers() {
        let kept = [kept_file("nupkg:shop/tool@1", 1, None)];
        let tool = kept[0].package().clone();
        let falls = may_delete(&tool, &kept, Deletion::Hides, None, &all(vec![])).unwrap();
        assert!(
            falls.only_hides && !falls.uses_known,
            "nobody knows who installed it"
        );
        for deletion in [Deletion::None, Deletion::Unknown] {
            assert_eq!(
                may_delete(&tool, &kept, deletion, None, &all(vec![])),
                Err(DeleteRefusal::NotOffered)
            );
        }
        let gone = PackageRef::new(PackageKind::Nupkg, "shop", "tool", "2").unwrap();
        assert_eq!(
            may_delete(&gone, &kept, Deletion::Alone, None, &all(vec![])),
            Err(DeleteRefusal::NotThere(gone.clone()))
        );
    }

    #[test]
    fn only_images_of_the_inventory_are_uses() {
        let items: Vec<InstalledItem> = serde_json::from_value(serde_json::json!([
            { "item": { "kind": "image", "source": "cluster", "scope": "web", "name": "site", "part": "app" },
              "installed": { "type": "image",
                             "image": { "registry": "registry.example.org", "repository": "lab/site", "tag": "1" } } },
            { "item": { "kind": "paapeos", "source": "paapeos", "scope": "_", "name": "server" },
              "installed": { "type": "paapeos", "version": "0.18.1" } }
        ]))
        .unwrap();
        let uses = Uses::of(&items, vec![], true);
        assert_eq!((uses.images.len(), uses.known), (1, Known::All));
        assert_eq!(Uses::of(&[], vec![], false).known, Known::Nobody);
        let silent = vec!["cluster".to_string()];
        assert_eq!(
            Uses::of(&items, silent.clone(), true).known,
            Known::Some { silent }
        );
    }
}
