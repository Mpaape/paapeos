//! Release provenance (ADR 43): the offline check that a release's
//! `SHA256SUMS` was signed by the release workflow of its repository. It
//! reads nothing over the network, so both the server and the agent can
//! link it; the feature `download` adds what takes a release's files.

#[cfg(feature = "download")]
pub mod download;
pub mod sigstore;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod trust_root;

use paapeos_core::pool::{parse_sums, valid_version, CheckedRelease, ReleaseError};
use std::fmt;

/// The programs that may be released alone, by the name their tags begin
/// with.
const ALONE: [&str; 1] = ["android"];

/// A tag the release workflow runs for: the whole project's, or one
/// program's alone (ADR 59). There is no other shape.
///
/// # Examples
///
/// ```
/// use paapeos_provenance::Tag;
///
/// assert_eq!(Tag::parse("v1.2.3"), Some(Tag::Release("1.2.3".into())));
/// let alone = Tag::parse("android-v1.2.3").unwrap();
/// assert!(matches!(alone, Tag::Program { program: "android", .. }));
/// assert_eq!(alone.to_string(), "android-v1.2.3");
/// assert_eq!(Tag::parse("1.2.3"), None);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tag {
    /// `v<version>`: a release of everything.
    Release(String),
    /// `<program>-v<version>`: a release of one program.
    Program {
        /// The program's key in the update index.
        program: &'static str,
        /// Its version.
        version: String,
    },
}

impl Tag {
    /// Reads a tag; `None` for any other text.
    #[must_use]
    pub fn parse(text: &str) -> Option<Tag> {
        let version = |text: &str| {
            text.strip_prefix('v')
                .filter(|version| valid_version(version))
                .map(str::to_string)
        };
        if let Some(version) = version(text) {
            return Some(Tag::Release(version));
        }
        ALONE.iter().find_map(|program| {
            let rest = text.strip_prefix(program)?.strip_prefix('-')?;
            Some(Tag::Program {
                program,
                version: version(rest)?,
            })
        })
    }

    /// The version it releases.
    #[must_use]
    pub fn version(&self) -> &str {
        match self {
            Tag::Release(version) | Tag::Program { version, .. } => version,
        }
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Tag::Release(version) => write!(f, "v{version}"),
            Tag::Program { program, version } => write!(f, "{program}-v{version}"),
        }
    }
}

/// The repository this build comes from, as `owner/name`.
#[must_use]
pub fn own_repository() -> &'static str {
    env!("CARGO_PKG_REPOSITORY")
        .trim_start_matches("https://github.com/")
        .trim_end_matches('/')
}

/// The identity of `repository`'s release workflow run for `tag`.
///
/// # Examples
///
/// ```
/// use paapeos_provenance::{workflow_identity, Tag};
///
/// let identity = workflow_identity("owner/name", &Tag::Release("1.2.3".into()));
/// assert!(identity.ends_with("/.github/workflows/release.yml@refs/tags/v1.2.3"));
/// ```
#[must_use]
pub fn workflow_identity(repository: &str, tag: &Tag) -> String {
    format!("https://github.com/{repository}/.github/workflows/release.yml@refs/tags/{tag}")
}

/// Checks `sums` against `bundle`, signed by the release workflow of
/// `repository` (`owner/name`) when `tag` was pushed, and no other tag: what
/// was signed for one program alone proves no file of a whole release.
///
/// # Errors
///
/// [`ReleaseError::NotTrusted`] when the signature or the file does not hold.
pub fn check(
    tag: &Tag,
    source: &str,
    repository: &str,
    sums: &[u8],
    bundle: &[u8],
) -> Result<CheckedRelease, ReleaseError> {
    let trust = sigstore::Trust::public_good();
    check_with(&trust, tag, source, repository, sums, bundle)
}

/// [`check`] against `trust`, which is [`sigstore::Trust::public_good`]
/// everywhere but in tests.
///
/// # Errors
///
/// As [`check`].
pub fn check_with(
    trust: &sigstore::Trust,
    tag: &Tag,
    source: &str,
    repository: &str,
    sums: &[u8],
    bundle: &[u8],
) -> Result<CheckedRelease, ReleaseError> {
    let identity = workflow_identity(repository, tag);
    let repository_uri = format!("https://github.com/{repository}");
    let git_ref = format!("refs/tags/{tag}");
    let expected = sigstore::Expected {
        identity: &identity,
        issuer: sigstore::GITHUB_ACTIONS_ISSUER,
        repository: &repository_uri,
        git_ref: &git_ref,
        trigger: "push",
    };
    let signer =
        sigstore::verify_with(sums, bundle, &expected, trust).map_err(ReleaseError::NotTrusted)?;
    let text = std::str::from_utf8(sums)
        .map_err(|_| ReleaseError::NotTrusted("SHA256SUMS is not text".into()))?;
    let sums = parse_sums(text).map_err(ReleaseError::NotTrusted)?;
    Ok(CheckedRelease {
        version: tag.version().to_string(),
        source: source.to_string(),
        signer,
        sums,
    })
}

#[cfg(test)]
mod tests {
    use super::testing::{sign, Signing};
    use super::*;

    const SUMS: &[u8] =
        b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  index.json\n";

    #[test]
    fn a_tag_has_two_shapes() {
        for text in ["v0.14.0", "v1.0.0-rc.1", "android-v0.14.1"] {
            let tag = Tag::parse(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(tag.to_string(), text);
            assert!(text.ends_with(&format!("v{}", tag.version())));
        }
        for text in [
            "",
            "v",
            "0.14.0",
            "android-v",
            "android-0.14.0",
            "android-vv0.14.0",
            "Android-v0.14.0",
            "androidv0.14.0",
            "server-v0.14.0",
            "app-notes-v1.2.0",
            "xandroid-v0.14.0",
            "v0.14.0/../v0.1.0",
            "android-v0.14.0/../../v0.1.0",
            "android-v0.14.0\n",
        ] {
            assert_eq!(Tag::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn sums_signed_for_one_tag_prove_nothing_of_another() {
        let whole = Tag::Release("1.2.3".into());
        let alone = Tag::parse("android-v1.2.3").unwrap();
        for (signed, other) in [(&whole, &alone), (&alone, &whole)] {
            let (bundle, trust) = sign(SUMS, &Signing::tag("owner/repo", signed));
            let check = |tag: &Tag| check_with(&trust, tag, "", "owner/repo", SUMS, &bundle);
            let checked = check(signed).unwrap();
            assert_eq!(checked.version, "1.2.3");
            assert!(checked.signer.ends_with(&format!("refs/tags/{signed}")));
            assert!(matches!(check(other), Err(ReleaseError::NotTrusted(_))));
        }
    }
}
