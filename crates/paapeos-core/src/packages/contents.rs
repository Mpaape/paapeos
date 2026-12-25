//! What a version is made of, and how much room everything takes.

use super::name::{Family, PackageRef};
use super::repository::{Held, Quota};
use super::sum::Sum;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// What a part of a version is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PartRole {
    /// A layer or a configuration of an image: known by its sum.
    Blob,
    /// The description of one platform of an image, or of something that
    /// refers to it: known by its sum.
    Manifest,
    /// The description the version's name stands for. It is sent last,
    /// under that name: until then nobody sees the version.
    Root,
    /// The file of a package.
    File,
}

/// One part of a version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Part {
    /// What it is.
    pub role: PartRole,
    /// Its sum. Always there for a part of an image; for a file, when the
    /// repository says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sum: Option<Sum>,
    /// Its size in bytes, when the repository says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Its media type, for a part of an image: a registry is sent the one
    /// it had.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    /// The name of a file, as the repository keeps it. **Outside text.**
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// What a version is made of.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Contents {
    /// Its parts, each after the ones it names: layers, then descriptions,
    /// the root last. A package has its file, or one for each architecture.
    pub parts: Vec<Part>,
    /// The platforms it is for (`linux/arm64`, `amd64`, `noarch`), when it
    /// says.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<String>,
}

impl Contents {
    /// What the version is, whatever its name: the sum of its root, or of
    /// its one file.
    #[must_use]
    pub fn digest(&self) -> Option<&Sum> {
        let last = self.parts.last()?;
        match last.role {
            PartRole::Root => last.sum.as_ref(),
            PartRole::File if self.parts.len() == 1 => last.sum.as_ref(),
            _ => None,
        }
    }

    /// The sums an engine may say it runs when it runs this image: the
    /// root's, and the one of each platform.
    pub fn descriptions(&self) -> impl Iterator<Item = &Sum> {
        self.parts
            .iter()
            .filter(|part| matches!(part.role, PartRole::Manifest | PartRole::Root))
            .filter_map(|part| part.sum.as_ref())
    }

    /// Whether it is the same content as `other`; `None` when a sum that
    /// would tell is not known.
    #[must_use]
    pub fn same(&self, other: &Contents) -> Option<bool> {
        let sums = |contents: &Contents| match contents.digest() {
            Some(digest) => Some(BTreeSet::from([digest.clone()])),
            None if contents.parts.is_empty() => None,
            None => contents.parts.iter().map(|part| part.sum.clone()).collect(),
        };
        let (ours, theirs) = (sums(self)?, sums(other)?);
        // Two kinds of sum say nothing of each other.
        let kinds = |sums: &BTreeSet<Sum>| -> BTreeSet<bool> {
            sums.iter()
                .map(|sum| sum.as_str().starts_with("sha512:"))
                .collect()
        };
        (kinds(&ours) == kinds(&theirs)).then(|| ours == theirs)
    }

    /// The bytes of all its parts; `None` when the size of one is not known.
    /// A part named twice is counted once, as it is sent once.
    #[must_use]
    pub fn size(&self) -> Option<u64> {
        let mut seen = BTreeSet::new();
        self.parts
            .iter()
            .filter(|part| part.sum.as_ref().is_none_or(|sum| seen.insert(sum)))
            .try_fold(0u64, |all, part| Some(all.saturating_add(part.size?)))
    }
}

/// One version as it was last read: what the list said, and what it is made
/// of when that could be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Kept {
    /// As it is listed.
    pub held: Held,
    /// What it is made of; `None` when it was not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contents: Option<Contents>,
}

impl Kept {
    /// Which version it is.
    #[must_use]
    pub fn package(&self) -> &PackageRef {
        &self.held.package
    }

    /// Its [digest](Contents::digest), when it was read.
    #[must_use]
    pub fn digest(&self) -> Option<&Sum> {
        self.contents.as_ref().and_then(Contents::digest)
    }
}

/// The room of one family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FamilyRoom {
    /// The family.
    pub family: Family,
    /// The bytes of its content.
    pub bytes: u64,
    /// How many versions it has.
    pub versions: u64,
}

/// How much room a repository's content takes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Room {
    /// Each family that has something, in the order of [`Family::ALL`].
    pub families: Vec<FamilyRoom>,
    /// Whether something could not be measured: there is at least this much.
    pub at_least: bool,
    /// What the repository itself counts as used, when it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counted_bytes: Option<u64>,
    /// The most it may take: the smaller of the repository's own limit and
    /// the one of the settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_bytes: Option<u64>,
}

impl Room {
    /// The room of `kept`, everything one repository holds. Content is
    /// counted once however many versions share it, for the family it is
    /// first met in. `limit_bytes` is the limit of the settings.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::packages::Room;
    ///
    /// let empty = Room::of(&[], None, Some(1_000));
    /// assert_eq!((empty.bytes(), empty.percent()), (0, Some(0)));
    /// assert_eq!(Room::of(&[], None, None).percent(), None);
    /// ```
    #[must_use]
    pub fn of(kept: &[Kept], quota: Option<Quota>, limit_bytes: Option<u64>) -> Room {
        let mut seen: BTreeSet<&Sum> = BTreeSet::new();
        let mut families: BTreeMap<Family, FamilyRoom> = BTreeMap::new();
        let mut at_least = false;
        for version in kept {
            let Some(family) = version.package().kind().family() else {
                continue;
            };
            let room = families.entry(family).or_insert(FamilyRoom {
                family,
                bytes: 0,
                versions: 0,
            });
            room.versions += 1;
            let Some(contents) = &version.contents else {
                at_least = true;
                continue;
            };
            for part in &contents.parts {
                if part.sum.as_ref().is_some_and(|sum| !seen.insert(sum)) {
                    continue;
                }
                match part.size {
                    Some(size) => room.bytes = room.bytes.saturating_add(size),
                    None => at_least = true,
                }
            }
        }
        Room {
            families: families.into_values().collect(),
            at_least,
            counted_bytes: quota.map(|quota| quota.used_bytes),
            limit_bytes: [quota.map(|quota| quota.limit_bytes), limit_bytes]
                .into_iter()
                .flatten()
                .min(),
        }
    }

    /// The bytes of every family.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.families
            .iter()
            .fold(0, |all, room| all.saturating_add(room.bytes))
    }

    /// How much of the limit is taken, in whole percents rounded down;
    /// `None` without a limit. The larger of what was measured and what the
    /// repository counts, and more than 100 when it is past the limit.
    #[must_use]
    pub fn percent(&self) -> Option<u64> {
        let limit = u128::from(self.limit_bytes?);
        let taken = u128::from(self.bytes().max(self.counted_bytes.unwrap_or(0)));
        // A limit of nothing is full.
        Some(
            (taken * 100)
                .checked_div(limit)
                .map_or(100, |percent| u64::try_from(percent).unwrap_or(u64::MAX)),
        )
    }

    /// Whether it asks for attention: taken to `warn_percent` of its limit.
    #[must_use]
    pub fn warns(&self, warn_percent: u8) -> bool {
        self.percent()
            .is_some_and(|percent| percent >= u64::from(warn_percent))
    }
}

/// From which percent of the limit a repository asks for attention, when the
/// settings do not say.
pub const WARN_PERCENT: u8 = 85;

#[cfg(test)]
mod tests {
    use super::super::testing::{image, kept, kept_file, part, sum};
    use super::*;

    #[test]
    fn a_layer_of_two_images_takes_its_room_once() {
        let kept = [
            kept("image:nas/site@1", &[(1, 100), (2, 10)], 3),
            kept("image:nas/site@2", &[(1, 100), (4, 20)], 5),
            kept_file("deb:nas/tool@1", 6, Some(7)),
            kept_file("rpm:nas/tool@1", 7, Some(8)),
        ];
        let room = Room::of(&kept, None, None);
        let of = |family| room.families.iter().find(|r| r.family == family).unwrap();
        // 100 + 10 + 20, and the two roots of one byte.
        assert_eq!(
            (of(Family::Images).bytes, of(Family::Images).versions),
            (132, 2)
        );
        assert_eq!(
            (of(Family::Linux).bytes, of(Family::Linux).versions),
            (15, 2)
        );
        assert_eq!(room.families.len(), 2, "no family that has nothing");
        assert_eq!(room.bytes(), 147);
        assert!(!room.at_least);
        assert!(!room.warns(1), "no limit, no warning");
    }

    #[test]
    fn what_was_not_measured_makes_it_at_least() {
        let mut unread = kept("image:nas/site@1", &[(1, 100)], 2);
        unread.contents = None;
        let room = Room::of(&[unread], None, None);
        assert!(room.at_least);
        assert_eq!((room.bytes(), room.families[0].versions), (0, 1));
        let unsaid = kept_file("nupkg:nas/tool@1", 1, None);
        assert!(Room::of(&[unsaid], None, None).at_least);
    }

    #[test]
    fn the_smaller_limit_counts_and_so_does_the_larger_use() {
        let kept = [kept_file("deb:nas/tool@1", 1, Some(50))];
        let quota = Quota {
            limit_bytes: 200,
            used_bytes: 170,
        };
        let room = Room::of(&kept, Some(quota), Some(1_000));
        assert_eq!((room.limit_bytes, room.percent()), (Some(200), Some(85)));
        assert!(room.warns(WARN_PERCENT) && !room.warns(86));
        let room = Room::of(&kept, Some(quota), Some(100));
        assert_eq!(room.percent(), Some(170));
        assert_eq!(Room::of(&kept, None, Some(0)).percent(), Some(100));
        let huge = [kept_file("deb:nas/tool@1", 1, Some(u64::MAX))];
        assert_eq!(Room::of(&huge, None, Some(u64::MAX)).percent(), Some(100));
    }

    #[test]
    fn a_version_is_its_root_or_its_one_file() {
        let contents = image(&[(1, 100), (1, 100)], 9);
        assert_eq!(contents.digest(), Some(&sum(9)));
        assert_eq!(
            contents.size(),
            Some(101),
            "a part named twice is sent once"
        );
        let two = Contents {
            parts: vec![
                part(PartRole::File, 1, Some(5)),
                part(PartRole::File, 2, None),
            ],
            platforms: vec!["amd64".into(), "arm64".into()],
        };
        assert_eq!((two.digest(), two.size()), (None, None));
        assert_eq!(Contents::default().digest(), None);
        assert_eq!(contents.same(&image(&[(1, 100)], 9)), Some(true));
        assert_eq!(contents.same(&image(&[(1, 100)], 8)), Some(false));
        assert_eq!(two.same(&two), Some(true));
        let mut unsaid = two.clone();
        unsaid.parts[1].sum = None;
        assert_eq!(two.same(&unsaid), None);
        assert_eq!(Contents::default().same(&two), None);
        let mut long = image(&[], 9);
        long.parts[0].sum = Some(format!("sha512:{}", "0".repeat(128)).parse().unwrap());
        assert_eq!(
            contents.same(&long),
            None,
            "another kind of sum says nothing"
        );
    }
}
