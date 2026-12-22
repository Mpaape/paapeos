//! Release provenance (ADR 43): the offline check that a release's
//! `SHA256SUMS` was signed by the release workflow of its repository. It
//! reads nothing over the network, so both the server and the agent can
//! link it.

pub mod sigstore;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod trust_root;

use paapeos_core::pool::{parse_sums, CheckedRelease, ReleaseError};

/// The repository this build comes from, as `owner/name`.
#[must_use]
pub fn own_repository() -> &'static str {
    env!("CARGO_PKG_REPOSITORY")
        .trim_start_matches("https://github.com/")
        .trim_end_matches('/')
}

/// The identity of `repository`'s release workflow run for the tag
/// `v<version>`.
///
/// # Examples
///
/// ```
/// let identity = paapeos_provenance::workflow_identity("owner/name", "1.2.3");
/// assert!(identity.ends_with("/.github/workflows/release.yml@refs/tags/v1.2.3"));
/// ```
#[must_use]
pub fn workflow_identity(repository: &str, version: &str) -> String {
    format!("https://github.com/{repository}/.github/workflows/release.yml@refs/tags/v{version}")
}

/// Checks `sums` against `bundle` for `version`, signed by the release
/// workflow of `repository` (`owner/name`) when the tag `v<version>` was
/// pushed.
///
/// # Errors
///
/// [`ReleaseError::NotTrusted`] when the signature or the file does not hold.
pub fn check(
    version: &str,
    source: &str,
    repository: &str,
    sums: &[u8],
    bundle: &[u8],
) -> Result<CheckedRelease, ReleaseError> {
    let trust = sigstore::Trust::public_good();
    check_with(&trust, version, source, repository, sums, bundle)
}

/// [`check`] against `trust`, which is [`sigstore::Trust::public_good`]
/// everywhere but in tests.
///
/// # Errors
///
/// As [`check`].
pub fn check_with(
    trust: &sigstore::Trust,
    version: &str,
    source: &str,
    repository: &str,
    sums: &[u8],
    bundle: &[u8],
) -> Result<CheckedRelease, ReleaseError> {
    let identity = workflow_identity(repository, version);
    let repository_uri = format!("https://github.com/{repository}");
    let git_ref = format!("refs/tags/v{version}");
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
        version: version.to_string(),
        source: source.to_string(),
        signer,
        sums,
    })
}
