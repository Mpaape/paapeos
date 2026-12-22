//! Tags read as versions, and the newest a rule allows.
//!
//! A tag is a version when it is one to four dot-separated numbers, with an
//! optional leading `v` and an optional `-suffix`: `1.25.3`, `v2.1`, `16`,
//! `1.25.3-alpine3.19`. A suffix that starts with a pre-release word
//! (`alpha`, `beta`, `rc`, `pre`, `dev`, `preview`, `snapshot`, `nightly`)
//! makes it a pre-release, never proposed to a stable tag. Any other suffix
//! is a *variant* (`alpine`, `bookworm`): a tag is only compared with tags
//! of the same variant, ignoring the variant's own numbers, so
//! `1.25.3-alpine3.19` may move to `1.25.4-alpine3.20` but never to
//! `1.25.4` or `1.25.4-bookworm`.
//!
//! A tag is only compared with tags of the same *shape* (the number of
//! numbers and the `v`): `1.25.3` never moves to the moving tag `1.26`.
//! A tag that is not a version (`latest`, `stable`, `edge`) is *floating*.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// How far an item follows newer versions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Track {
    /// The same tag, a newer digest only.
    Digest,
    /// Newer patch versions: the same `x.y`. The default.
    #[default]
    Patch,
    /// Newer minor versions: the same `x`.
    Minor,
    /// Any newer version.
    Major,
    /// Nothing is ever proposed.
    None,
}

impl Track {
    /// Its name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Track::Digest => "digest",
            Track::Patch => "patch",
            Track::Minor => "minor",
            Track::Major => "major",
            Track::None => "none",
        }
    }
}

/// How big a change is.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ChangeClass {
    /// The same tag pinned to the digest it runs: nothing changes but
    /// that it can no longer move.
    Pin,
    /// The same tag, rebuilt.
    Digest,
    /// A newer patch version.
    Patch,
    /// A newer minor version.
    Minor,
    /// A newer major version.
    Major,
}

impl ChangeClass {
    /// How big the change between two versions of an app or a program is,
    /// by the first of their three numbers that differs.
    ///
    /// ```
    /// use paapeos_core::updates::version::ChangeClass;
    ///
    /// let class = |a: &str, b: &str| {
    ///     ChangeClass::between(&a.parse().unwrap(), &b.parse().unwrap())
    /// };
    /// assert_eq!(class("1.2.3", "2.0.0"), ChangeClass::Major);
    /// assert_eq!(class("1.2.3", "1.3.0"), ChangeClass::Minor);
    /// assert_eq!(class("1.3.0-rc.1", "1.3.0"), ChangeClass::Patch);
    /// ```
    #[must_use]
    pub fn between(from: &crate::apps::Version, to: &crate::apps::Version) -> ChangeClass {
        if from.major != to.major {
            ChangeClass::Major
        } else if from.minor != to.minor {
            ChangeClass::Minor
        } else {
            ChangeClass::Patch
        }
    }

    /// Its name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ChangeClass::Pin => "pin",
            ChangeClass::Digest => "digest",
            ChangeClass::Patch => "patch",
            ChangeClass::Minor => "minor",
            ChangeClass::Major => "major",
        }
    }
}

/// A tag read as a version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// Its numbers, one to four.
    pub numbers: Vec<u64>,
    /// Whether it starts with `v`.
    pub v: bool,
    /// The variant, its numbers removed (`alpine` for `alpine3.19`).
    pub variant: String,
    /// Whether it is a pre-release.
    pub pre: bool,
}

const PRE: [&str; 8] = [
    "alpha", "beta", "rc", "pre", "dev", "preview", "snapshot", "nightly",
];

impl Version {
    /// Reads `tag`; `None` when it is not a version.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::updates::version::Version;
    ///
    /// let v = Version::parse("v1.25.3-alpine3.19").unwrap();
    /// assert_eq!(v.numbers, [1, 25, 3]);
    /// assert!(v.v && !v.pre);
    /// assert_eq!(v.variant, "alpine");
    /// assert!(Version::parse("2.0.0-rc1").unwrap().pre);
    /// assert!(Version::parse("latest").is_none());
    /// assert!(Version::parse("1.2.3.4.5").is_none());
    /// ```
    #[must_use]
    pub fn parse(tag: &str) -> Option<Version> {
        let (v, rest) = match tag.strip_prefix('v') {
            Some(rest) => (true, rest),
            None => (false, tag),
        };
        let (core, suffix) = match rest.split_once('-') {
            Some((core, suffix)) => (core, Some(suffix)),
            None => (rest, None),
        };
        let numbers: Vec<u64> = core
            .split('.')
            .map(|part| {
                (!part.is_empty() && part.len() <= 18 && part.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| part.parse().ok())
                    .flatten()
            })
            .collect::<Option<_>>()?;
        if numbers.is_empty() || numbers.len() > 4 {
            return None;
        }
        let suffix = suffix.unwrap_or("").to_ascii_lowercase();
        let pre = PRE.iter().any(|word| suffix.starts_with(word));
        let variant = if pre {
            String::new()
        } else {
            suffix
                .chars()
                .filter(|c| !c.is_ascii_digit() && *c != '.')
                .collect()
        };
        Some(Version {
            numbers,
            v,
            variant,
            pre,
        })
    }

    /// Whether `other` may replace it: the same shape and variant, and a
    /// pre-release only for a pre-release.
    #[must_use]
    pub fn comparable(&self, other: &Version) -> bool {
        self.numbers.len() == other.numbers.len()
            && self.v == other.v
            && self.variant == other.variant
            && (self.pre || !other.pre)
    }

    fn number(&self, index: usize) -> u64 {
        self.numbers.get(index).copied().unwrap_or(0)
    }

    /// The class of the change from `self` to the newer `other`.
    #[must_use]
    pub fn class_to(&self, other: &Version) -> ChangeClass {
        if other.number(0) != self.number(0) {
            ChangeClass::Major
        } else if other.number(1) != self.number(1) {
            ChangeClass::Minor
        } else {
            ChangeClass::Patch
        }
    }

    /// Compares the numbers only.
    #[must_use]
    pub fn order(&self, other: &Version) -> Ordering {
        (0..4)
            .map(|i| self.number(i).cmp(&other.number(i)))
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    }
}

/// Whether `tag` is floating: not a version, so its publisher moves it.
///
/// ```
/// use paapeos_core::updates::version::is_floating;
///
/// assert!(is_floating("latest"));
/// assert!(is_floating("stable"));
/// assert!(!is_floating("1.25.3"));
/// ```
#[must_use]
pub fn is_floating(tag: &str) -> bool {
    Version::parse(tag).is_none()
}

/// The newest tag of `tags` that `track` allows from `current`, with the
/// class of that change; `None` when there is none (or `current` is not a
/// version, or the track is `digest` or `none`).
///
/// # Examples
///
/// ```
/// use paapeos_core::updates::version::{newest, ChangeClass, Track};
///
/// let tags: Vec<String> = ["1.25.3", "1.25.4", "1.26.0", "2.0.0", "1.26", "2.1.0-rc1", "latest"]
///     .iter().map(|t| t.to_string()).collect();
/// assert_eq!(newest("1.25.3", &tags, Track::Patch), Some(("1.25.4".into(), ChangeClass::Patch)));
/// assert_eq!(newest("1.25.3", &tags, Track::Minor), Some(("1.26.0".into(), ChangeClass::Minor)));
/// assert_eq!(newest("1.25.3", &tags, Track::Major), Some(("2.0.0".into(), ChangeClass::Major)));
/// assert_eq!(newest("2.0.0", &tags, Track::Major), None);
/// assert_eq!(newest("latest", &tags, Track::Major), None);
/// ```
#[must_use]
pub fn newest(current: &str, tags: &[String], track: Track) -> Option<(String, ChangeClass)> {
    let now = Version::parse(current)?;
    let allowed = |candidate: &Version| match track {
        Track::Digest | Track::None => false,
        Track::Patch => {
            candidate.number(0) == now.number(0) && candidate.number(1) == now.number(1)
        }
        Track::Minor => candidate.number(0) == now.number(0),
        Track::Major => true,
    };
    tags.iter()
        .filter_map(|tag| Version::parse(tag).map(|v| (tag, v)))
        .filter(|(_, v)| now.comparable(v) && v.order(&now).is_gt() && allowed(v))
        .max_by(|(ta, a), (tb, b)| a.order(b).then_with(|| tb.len().cmp(&ta.len())))
        .map(|(tag, v)| (tag.clone(), now.class_to(&v)))
}

/// The newest tag of any class from `current`, whatever the track: what
/// a person is told exists even when the rule does not follow it.
#[must_use]
pub fn newest_of_all(current: &str, tags: &[String]) -> Option<(String, ChangeClass)> {
    newest(current, tags, Track::Major)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| (*t).to_string()).collect()
    }

    #[test]
    fn variants_stay_variants() {
        let all = tags(&[
            "1.25.4",
            "1.25.4-alpine3.20",
            "1.25.4-bookworm",
            "1.25.5-alpine",
        ]);
        assert_eq!(
            newest("1.25.3-alpine3.19", &all, Track::Patch),
            Some(("1.25.5-alpine".into(), ChangeClass::Patch))
        );
        assert_eq!(
            newest("1.25.3", &all, Track::Patch),
            Some(("1.25.4".into(), ChangeClass::Patch))
        );
    }

    #[test]
    fn shapes_and_prefixes_stay_apart() {
        let all = tags(&["16", "17", "16.4", "17.1", "v16.5", "18-rc1"]);
        assert_eq!(
            newest("16", &all, Track::Major),
            Some(("17".into(), ChangeClass::Major))
        );
        assert_eq!(newest("16", &all, Track::Minor), None);
        assert_eq!(
            newest("16.4", &all, Track::Major),
            Some(("17.1".into(), ChangeClass::Major))
        );
        assert_eq!(newest("16.4", &all, Track::Patch), None);
    }

    #[test]
    fn pre_releases_only_for_pre_releases() {
        let all = tags(&["2.0.0-rc1", "2.0.0-rc2", "1.9.9"]);
        assert_eq!(newest("1.9.8", &all, Track::Major).unwrap().0, "1.9.9");
        let rc = Version::parse("2.0.0-rc1").unwrap();
        assert!(rc.comparable(&Version::parse("2.0.1").unwrap()));
    }

    #[test]
    fn numbers_compare_as_numbers() {
        let all = tags(&["1.9.0", "1.10.0", "1.2.0"]);
        assert_eq!(newest("1.2.0", &all, Track::Minor).unwrap().0, "1.10.0");
        assert!(Version::parse("01x").is_none());
        assert!(Version::parse("").is_none());
        assert!(Version::parse("1..2").is_none());
    }

    #[test]
    fn digest_and_none_tracks_propose_no_tag() {
        let all = tags(&["1.0.1"]);
        assert_eq!(newest("1.0.0", &all, Track::Digest), None);
        assert_eq!(newest("1.0.0", &all, Track::None), None);
        assert_eq!(newest_of_all("1.0.0", &all).unwrap().0, "1.0.1");
    }
}
