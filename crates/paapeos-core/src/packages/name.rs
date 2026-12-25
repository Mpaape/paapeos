//! What a thing in a repository is called: its kind, and
//! `kind:repository/name@version`.

use crate::model::WorkloadRef;
use crate::updates::{is_digest, is_repository, is_tag};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// The longest name of a package that is not an image.
const NAME_MAX: usize = 200;
/// The longest version.
const VERSION_MAX: usize = 128;

/// The form of file a thing is.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PackageKind {
    /// A container image, or another artifact a container registry keeps.
    Image,
    /// A `.deb` package.
    Deb,
    /// An `.rpm` package.
    Rpm,
    /// A `.nupkg` package: programs for Windows, libraries of .NET.
    Nupkg,
    /// A kind this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl PackageKind {
    /// Every kind this build knows, in the order they are shown.
    pub const ALL: [PackageKind; 4] = [
        PackageKind::Image,
        PackageKind::Deb,
        PackageKind::Rpm,
        PackageKind::Nupkg,
    ];

    /// Its name in a reference and in the API.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            PackageKind::Image => "image",
            PackageKind::Deb => "deb",
            PackageKind::Rpm => "rpm",
            PackageKind::Nupkg => "nupkg",
            PackageKind::Unknown => "unknown",
        }
    }

    /// The kind with this slug, if any.
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<PackageKind> {
        PackageKind::ALL
            .into_iter()
            .find(|kind| kind.slug() == slug)
    }

    /// What it is counted with; `None` for a kind this build does not know.
    #[must_use]
    pub fn family(self) -> Option<Family> {
        match self {
            PackageKind::Image => Some(Family::Images),
            PackageKind::Deb | PackageKind::Rpm => Some(Family::Linux),
            PackageKind::Nupkg => Some(Family::Windows),
            PackageKind::Unknown => None,
        }
    }

    /// Whether `name` is a name of this kind.
    #[must_use]
    pub fn is_name(self, name: &str) -> bool {
        match self {
            PackageKind::Image => is_repository(name),
            PackageKind::Deb | PackageKind::Rpm | PackageKind::Nupkg => {
                name.len() <= NAME_MAX && is_word(name, "+._-")
            }
            PackageKind::Unknown => false,
        }
    }

    /// Whether `version` is a version of this kind: a tag or a digest for
    /// an image.
    #[must_use]
    pub fn is_version(self, version: &str) -> bool {
        match self {
            PackageKind::Image => is_tag(version) || is_digest(version),
            PackageKind::Deb | PackageKind::Rpm | PackageKind::Nupkg => {
                version.len() <= VERSION_MAX && is_word(version, "+._-:~^")
            }
            PackageKind::Unknown => false,
        }
    }
}

/// Letters, digits and the characters of `also`, a letter or digit first.
fn is_word(text: &str, also: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || also.contains(c))
}

/// What the room and the screen are divided by.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Family {
    /// Container images.
    Images,
    /// Packages of Linux systems.
    Linux,
    /// Packages of Windows.
    Windows,
    /// A family this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl Family {
    /// Every family this build knows, in the order they are shown.
    pub const ALL: [Family; 3] = [Family::Images, Family::Linux, Family::Windows];

    /// Its name in the API and in the keys of texts.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Family::Images => "images",
            Family::Linux => "linux",
            Family::Windows => "windows",
            Family::Unknown => "unknown",
        }
    }
}

/// One version of one thing in one repository, written
/// `kind:repository/name@version`. In JSON it is that text.
///
/// `repository` is the id of the `[[services]]` entry. A reference that
/// exists is valid: each part was checked when it was made, so none can
/// change a path an adapter builds from it.
///
/// # Examples
///
/// ```
/// use paapeos_core::packages::{PackageKind, PackageRef};
///
/// let image: PackageRef = "image:nas/lab/site@1.4.2".parse().unwrap();
/// assert_eq!(image.kind(), PackageKind::Image);
/// assert_eq!((image.repository(), image.name(), image.version()), ("nas", "lab/site", "1.4.2"));
/// assert_eq!(image.to_string(), "image:nas/lab/site@1.4.2");
/// assert!("deb:nas/tool@1:2.0~rc1-1".parse::<PackageRef>().is_ok());
/// assert!("deb:nas/../tool@1".parse::<PackageRef>().is_err());
/// assert!("nupkg:nas/tool@1;reboot".parse::<PackageRef>().is_err());
/// ```
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(try_from = "String", into = "String")]
#[schemars(with = "String")]
pub struct PackageRef {
    kind: PackageKind,
    repository: String,
    name: String,
    version: String,
}

/// The text is not a reference to a package.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("\"{0}\" is not kind:repository/name@version")]
pub struct PackageRefError(pub String);

impl PackageRef {
    /// A reference from its parts.
    ///
    /// # Errors
    ///
    /// When a part is not one of its kind.
    pub fn new(
        kind: PackageKind,
        repository: impl Into<String>,
        name: impl Into<String>,
        version: impl Into<String>,
    ) -> Result<PackageRef, PackageRefError> {
        let made = PackageRef {
            kind,
            repository: repository.into(),
            name: name.into(),
            version: version.into(),
        };
        if WorkloadRef::is_part(&made.repository)
            && kind.is_name(&made.name)
            && kind.is_version(&made.version)
        {
            Ok(made)
        } else {
            Err(PackageRefError(shown(&made.to_string())))
        }
    }

    /// Its kind.
    #[must_use]
    pub fn kind(&self) -> PackageKind {
        self.kind
    }

    /// The id of the repository it is in.
    #[must_use]
    pub fn repository(&self) -> &str {
        &self.repository
    }

    /// Its name there.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Its version: for an image, a tag or a digest.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }
}

/// `text` as a refusal quotes it: short, and without control characters.
fn shown(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(200).collect()
}

impl FromStr for PackageRef {
    type Err = PackageRefError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let parts = || {
            let (kind, rest) = text.split_once(':')?;
            let (path, version) = rest.split_once('@')?;
            let (repository, name) = path.split_once('/')?;
            Some((PackageKind::from_slug(kind)?, repository, name, version))
        };
        let (kind, repository, name, version) =
            parts().ok_or_else(|| PackageRefError(shown(text)))?;
        PackageRef::new(kind, repository, name, version)
    }
}

impl fmt::Display for PackageRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}/{}@{}",
            self.kind.slug(),
            self.repository,
            self.name,
            self.version
        )
    }
}

impl TryFrom<String> for PackageRef {
    type Error = PackageRefError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<PackageRef> for String {
    fn from(reference: PackageRef) -> String {
        reference.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_repositories_really_hold_has_a_name() {
        let digest = format!("image:cloud/lab/site@sha256:{}", "0a".repeat(32));
        for text in [
            "image:nas/site@latest",
            "image:nas/a/b/c@_x.Y-1",
            digest.as_str(),
            "deb:nas/libstdc++6@13.2.0-5",
            "deb:nas/tool@2:1.0+dfsg~rc1-1",
            "rpm:nas/NetworkManager-libnm@1:1.48.0^20260101-1.fc42",
            "nupkg:shop/Newtonsoft.Json@13.0.3",
            "nupkg:shop/tool@1.0.0-beta.1+build.5",
        ] {
            let read: PackageRef = text.parse().unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(read.to_string(), text);
            let json = serde_json::to_string(&read).unwrap();
            assert_eq!(serde_json::from_str::<PackageRef>(&json).unwrap(), read);
        }
    }

    #[test]
    fn nothing_that_could_change_a_path_or_a_command_is_a_name() {
        for text in [
            "",
            "image:nas/site",
            "disk:nas/site@1",
            "unknown:nas/site@1",
            "image:../site@1",
            "image:nas/../site@1",
            "image:nas//site@1",
            "image:nas/Site@1",
            "image:nas/site@1@2",
            "image:nas/site@sha256:0a",
            "deb:nas/a/b@1",
            "deb:nas/-o@1",
            "deb:nas/tool@..",
            "deb:nas/tool@1 && id",
            "nupkg:nas/tool@$(id)",
            "nupkg:nas/tool@1\n2",
            "nupkg:nas/tool@",
        ] {
            assert!(text.parse::<PackageRef>().is_err(), "{text:?}");
            let json = serde_json::to_string(text).unwrap();
            assert!(serde_json::from_str::<PackageRef>(&json).is_err());
        }
        assert!(!PackageKind::Deb.is_name(&"a".repeat(NAME_MAX + 1)));
        let error = "x\u{1b}[31m".parse::<PackageRef>().unwrap_err();
        assert!(!error.to_string().contains('\u{1b}'));
    }

    #[test]
    fn a_kind_of_a_newer_server_is_read_and_counted_nowhere() {
        let kind: PackageKind = serde_json::from_str("\"apk\"").unwrap();
        assert_eq!((kind, kind.family()), (PackageKind::Unknown, None));
        for kind in PackageKind::ALL {
            assert_eq!(PackageKind::from_slug(kind.slug()), Some(kind));
            assert!(kind.family().is_some_and(|f| Family::ALL.contains(&f)));
        }
    }
}
