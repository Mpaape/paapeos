//! Versions and version requirements, as Semantic Versioning 2.0 and Cargo
//! write them.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::cmp::Ordering;
use std::fmt;

/// A Semantic Versioning 2.0 version, such as `1.2.0` or `2.0.0-rc.1`.
/// Build metadata (`+...`) is kept as text and ignored when comparing, as
/// the specification says.
///
/// # Examples
///
/// ```
/// use paapeos_core::apps::Version;
///
/// let release: Version = "1.2.0".parse()?;
/// let candidate: Version = "1.2.0-rc.1".parse()?;
/// assert!(candidate < release);
/// assert!("1.10.0".parse::<Version>()? > "1.9.9".parse::<Version>()?);
/// assert!("01.2.0".parse::<Version>().is_err());
/// # Ok::<(), paapeos_core::apps::VersionError>(())
/// ```
#[derive(Debug, Clone, Eq)]
pub struct Version {
    /// Incompatible changes.
    pub major: u64,
    /// Compatible additions.
    pub minor: u64,
    /// Compatible fixes.
    pub patch: u64,
    /// The pre-release identifiers, empty for a release.
    pub pre: Vec<Identifier>,
    /// The build metadata, without its `+`; empty when there is none.
    pub build: String,
}

/// One pre-release identifier: a number or text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Identifier {
    /// Digits only, compared as a number.
    Number(u64),
    /// Letters, digits and `-`, compared as ASCII text.
    Text(String),
}

impl PartialEq for Version {
    fn eq(&self, other: &Version) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Version) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => compare_pre(&self.pre, &other.pre),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Version) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_pre(a: &[Identifier], b: &[Identifier]) -> Ordering {
    for (left, right) in a.iter().zip(b) {
        let order = match (left, right) {
            (Identifier::Number(x), Identifier::Number(y)) => x.cmp(y),
            (Identifier::Number(_), Identifier::Text(_)) => Ordering::Less,
            (Identifier::Text(_), Identifier::Number(_)) => Ordering::Greater,
            (Identifier::Text(x), Identifier::Text(y)) => x.cmp(y),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

/// Why a version or a requirement was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct VersionError(pub String);

/// The longest version or requirement read, in bytes.
const VERSION_MAX: usize = 64;

fn number(part: &str, what: &str) -> Result<u64, VersionError> {
    let valid = !part.is_empty()
        && part.bytes().all(|b| b.is_ascii_digit())
        && (part == "0" || !part.starts_with('0'));
    if !valid {
        return Err(VersionError(format!(
            "the {what} number must be digits without a leading zero"
        )));
    }
    part.parse()
        .map_err(|_| VersionError(format!("the {what} number is too large")))
}

impl std::str::FromStr for Version {
    type Err = VersionError;

    fn from_str(text: &str) -> Result<Version, VersionError> {
        if text.is_empty() || text.len() > VERSION_MAX {
            return Err(VersionError(format!(
                "a version has from 5 to {VERSION_MAX} characters, such as 1.2.0"
            )));
        }
        let (rest, build) = match text.split_once('+') {
            Some((rest, build)) => (rest, build),
            None => (text, ""),
        };
        if text.contains('+') {
            let valid = !build.is_empty()
                && build.split('.').all(|part| {
                    !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                });
            if !valid {
                return Err(VersionError("the build metadata is not valid".to_string()));
            }
        }
        let (core, pre) = match rest.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (rest, None),
        };
        let parts: Vec<&str> = core.split('.').collect();
        let [major, minor, patch] = parts.as_slice() else {
            return Err(VersionError(
                "a version is three numbers separated by dots, such as 1.2.0".to_string(),
            ));
        };
        let pre = match pre {
            None => Vec::new(),
            Some(pre) => pre
                .split('.')
                .map(|part| {
                    if part.is_empty()
                        || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    {
                        Err(VersionError("the pre-release is not valid".to_string()))
                    } else if part.bytes().all(|b| b.is_ascii_digit()) {
                        number(part, "pre-release").map(Identifier::Number)
                    } else {
                        Ok(Identifier::Text(part.to_string()))
                    }
                })
                .collect::<Result<_, _>>()?,
        };
        Ok(Version {
            major: number(major, "major")?,
            minor: number(minor, "minor")?,
            patch: number(patch, "patch")?,
            pre,
            build: build.to_string(),
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        for (index, identifier) in self.pre.iter().enumerate() {
            f.write_str(if index == 0 { "-" } else { "." })?;
            match identifier {
                Identifier::Number(number) => write!(f, "{number}")?,
                Identifier::Text(text) => f.write_str(text)?,
            }
        }
        if !self.build.is_empty() {
            write!(f, "+{}", self.build)?;
        }
        Ok(())
    }
}

impl Serialize for Version {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Version {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Version, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// Written as a string, as `Serialize` writes it.
impl schemars::JsonSchema for Version {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Version".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "description": "A semantic version, such as `1.4.0` or `2.0.0-rc.1`."
        })
    }
}

/// How a comparator compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Exact,
    Greater,
    GreaterEq,
    Less,
    LessEq,
}

/// Which versions an app works with, as Cargo writes a requirement:
/// comparators (`>=`, `>`, `<=`, `<`, `=`) separated by commas, all of
/// which must hold. A version may leave out its minor or patch number
/// (`<0.11` is `<0.11.0`).
///
/// # Examples
///
/// ```
/// use paapeos_core::apps::{Requirement, Version};
///
/// let requirement: Requirement = ">=0.10.0, <0.11".parse()?;
/// assert!(requirement.matches(&"0.10.3".parse()?));
/// assert!(!requirement.matches(&"0.11.0".parse()?));
/// assert!("~0.10".parse::<Requirement>().is_err());
/// # Ok::<(), paapeos_core::apps::VersionError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requirement {
    text: String,
    comparators: Vec<(Op, Version)>,
}

impl Requirement {
    /// Whether `version` meets every comparator.
    #[must_use]
    pub fn matches(&self, version: &Version) -> bool {
        self.comparators.iter().all(|(op, bound)| match op {
            Op::Exact => version == bound,
            Op::Greater => version > bound,
            Op::GreaterEq => version >= bound,
            Op::Less => version < bound,
            Op::LessEq => version <= bound,
        })
    }

    /// The same requirement as a lower bound and an end that is not
    /// included, when it is `>=a` or `>=a, <b`; `None` for any other, which
    /// those two cannot say.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::apps::Requirement;
    ///
    /// let requirement: Requirement = ">=0.10, <0.11".parse()?;
    /// let (min, before) = requirement.range().unwrap();
    /// assert_eq!((min.to_string(), before.unwrap().to_string()), ("0.10.0".into(), "0.11.0".into()));
    /// assert!(">0.10".parse::<Requirement>()?.range().is_none());
    /// # Ok::<(), paapeos_core::apps::VersionError>(())
    /// ```
    #[must_use]
    pub fn range(&self) -> Option<(Version, Option<Version>)> {
        let (mut min, mut before) = (None, None);
        for (op, bound) in &self.comparators {
            let slot = match op {
                Op::GreaterEq => &mut min,
                Op::Less => &mut before,
                Op::Exact | Op::Greater | Op::LessEq => return None,
            };
            if slot.replace(bound.clone()).is_some() {
                return None;
            }
        }
        min.map(|min| (min, before))
    }
}

impl std::str::FromStr for Requirement {
    type Err = VersionError;

    fn from_str(text: &str) -> Result<Requirement, VersionError> {
        if text.trim().is_empty() || text.len() > VERSION_MAX {
            return Err(VersionError(format!(
                "a requirement has from 1 to {VERSION_MAX} characters, such as \">=0.10.0, <0.11\""
            )));
        }
        let mut comparators = Vec::new();
        for part in text.split(',') {
            let part = part.trim();
            let (op, rest) = if let Some(rest) = part.strip_prefix(">=") {
                (Op::GreaterEq, rest)
            } else if let Some(rest) = part.strip_prefix("<=") {
                (Op::LessEq, rest)
            } else if let Some(rest) = part.strip_prefix('>') {
                (Op::Greater, rest)
            } else if let Some(rest) = part.strip_prefix('<') {
                (Op::Less, rest)
            } else if let Some(rest) = part.strip_prefix('=') {
                (Op::Exact, rest)
            } else {
                return Err(VersionError(format!(
                    "\"{part}\" must start with >=, >, <=, < or ="
                )));
            };
            let rest = rest.trim();
            let full = match rest.split('-').next().unwrap_or("").matches('.').count() {
                0 if !rest.contains('-') => format!("{rest}.0.0"),
                1 if !rest.contains('-') => format!("{rest}.0"),
                _ => rest.to_string(),
            };
            comparators.push((op, full.parse::<Version>()?));
        }
        Ok(Requirement {
            text: text.to_string(),
            comparators,
        })
    }
}

impl fmt::Display for Requirement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl Serialize for Requirement {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.text)
    }
}

impl<'de> Deserialize<'de> for Requirement {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Requirement, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        text.parse().unwrap()
    }

    #[test]
    fn orders_as_the_specification_says() {
        let ordered = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.1.0",
            "2.0.0",
        ];
        for pair in ordered.windows(2) {
            assert!(v(pair[0]) < v(pair[1]), "{} < {}", pair[0], pair[1]);
        }
        assert_eq!(v("1.0.0+build.5"), v("1.0.0"));
        assert_eq!(v("1.0.0-rc.1+x").to_string(), "1.0.0-rc.1+x");
    }

    #[test]
    fn refuses_what_is_not_a_version() {
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.02.3",
            "a.b.c",
            "1.2.3-",
            "1.2.3-a..b",
            "1.2.3+",
            "1.2.3-ä",
            " 1.2.3",
            "99999999999999999999.0.0",
        ] {
            assert!(bad.parse::<Version>().is_err(), "{bad:?}");
        }
        assert!("1.0.0".repeat(20).parse::<Version>().is_err());
    }

    #[test]
    fn a_range_is_a_lower_bound_and_at_most_one_end() {
        let range = |text: &str| {
            text.parse::<Requirement>()
                .unwrap()
                .range()
                .map(|(min, before)| (min.to_string(), before.map(|v| v.to_string())))
        };
        assert_eq!(range(">=0.14"), Some(("0.14.0".into(), None)));
        assert_eq!(
            range(">=0.14.0, <1"),
            Some(("0.14.0".into(), Some("1.0.0".into())))
        );
        for other in [
            "<1",
            ">0.14",
            "=0.14.0",
            ">=0.14, <=1",
            ">=0.14, >=0.15",
            ">=0.14, <1, <2",
        ] {
            assert_eq!(range(other), None, "{other}");
        }
    }

    #[test]
    fn requirements_hold_every_comparator() {
        let r: Requirement = ">=0.10.0, <0.11".parse().unwrap();
        assert!(r.matches(&v("0.10.0")) && r.matches(&v("0.10.99")));
        assert!(!r.matches(&v("0.9.9")) && !r.matches(&v("0.11.0")));
        assert!("=1.2.3"
            .parse::<Requirement>()
            .unwrap()
            .matches(&v("1.2.3")));
        assert!(">1".parse::<Requirement>().unwrap().matches(&v("1.0.1")));
        assert!("<=1.2".parse::<Requirement>().unwrap().matches(&v("1.2.0")));
        assert_eq!(r.to_string(), ">=0.10.0, <0.11");
        for bad in ["", "^1.0", "~1", "1.0", ">=", ">=a", ">=1.0, ", "*"] {
            assert!(bad.parse::<Requirement>().is_err(), "{bad:?}");
        }
    }
}
