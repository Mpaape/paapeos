//! Releases of paapeOS, read over HTTP and proven signed (ADR 43): the
//! adapter behind [`Releases`]. It reads `<source>/v<version>/SHA256SUMS`
//! and its Sigstore bundle; `paapeos-provenance` verifies the bundle offline
//! against the trust root compiled in, for the release workflow of the
//! repository.
//!
//! The source is the project's releases unless the operator names a mirror;
//! the signature is required either way.

use paapeos_core::pool::{CheckedRelease, ReleaseError, Releases};
use paapeos_provenance::workflow_identity;
pub use paapeos_provenance::{check, sigstore};
use std::time::Duration;

/// The repository this build comes from, as `owner/name`.
#[must_use]
pub fn own_repository() -> &'static str {
    env!("CARGO_PKG_REPOSITORY")
        .trim_start_matches("https://github.com/")
        .trim_end_matches('/')
}

/// Where the release files are: `source` without its last `/`, else the
/// releases of `repository`.
pub(crate) fn source_of(source: Option<&str>, repository: &str) -> String {
    source.map_or_else(
        || format!("https://github.com/{repository}/releases/download"),
        |source| source.trim_end_matches('/').to_string(),
    )
}

/// Most bytes read for `SHA256SUMS` or its bundle.
const MAX_BYTES: usize = 1 << 20;

/// Releases read from `source` and signed by `repository`'s release
/// workflow.
///
/// # Examples
///
/// ```
/// use paapeos_providers::releases::SignedReleases;
///
/// let releases = SignedReleases::new(None, None)?;
/// assert!(releases.source().starts_with("https://github.com/"));
/// assert!(releases.identity("1.2.3").ends_with("/.github/workflows/release.yml@refs/tags/v1.2.3"));
/// # Ok::<(), String>(())
/// ```
pub struct SignedReleases {
    http: reqwest::Client,
    source: String,
    repository: String,
}

impl SignedReleases {
    /// Reads from `source` (else the project's releases), signed by the
    /// release workflow of `repository` (else the project's).
    ///
    /// # Errors
    ///
    /// A sentence when the HTTP client cannot be built.
    pub fn new(source: Option<&str>, repository: Option<&str>) -> Result<SignedReleases, String> {
        SignedReleases::trusting(source, repository, &[])
    }

    /// As [`new`](Self::new), also trusting the certificate authorities in
    /// `extra_cas` (PEM files, `[http] extra_ca_files`): a mirror behind an
    /// internal authority.
    ///
    /// # Errors
    ///
    /// A sentence when a file cannot be read or the client cannot be built.
    pub fn trusting(
        source: Option<&str>,
        repository: Option<&str>,
        extra_cas: &[std::path::PathBuf],
    ) -> Result<SignedReleases, String> {
        let repository = repository.unwrap_or(own_repository()).to_string();
        let source = source_of(source, &repository);
        // Release files are often served from another host (a CDN) after
        // a redirect; nothing secret is sent, and an https source never
        // follows to http.
        let builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::limited(10))
            .https_only(source.starts_with("https://"))
            .user_agent(concat!("paapeos/", env!("CARGO_PKG_VERSION")));
        let http = crate::http::trust_extra_cas(builder, extra_cas)
            .map_err(|error| error.to_string())?
            .build()
            .map_err(|error| format!("cannot build the HTTP client: {error}"))?;
        Ok(SignedReleases {
            http,
            source,
            repository,
        })
    }

    /// Where the release files are read from.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The identity that must have signed `version`.
    #[must_use]
    pub fn identity(&self, version: &str) -> String {
        workflow_identity(&self.repository, version)
    }

    async fn read(&self, url: &str) -> Result<Vec<u8>, ReleaseError> {
        let unreachable = |error: String| ReleaseError::Unreachable(format!("{url}: {error}"));
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|error| unreachable(error.to_string()))?;
        if !response.status().is_success() {
            return Err(unreachable(format!("answered {}", response.status())));
        }
        // Refused by its announced length, or as soon as it passes the
        // limit: never read whole first.
        crate::http::capped_body(response, "the release", MAX_BYTES)
            .await
            .map_err(|error| unreachable(error.to_string()))
    }
}

#[paapeos_core::async_trait]
impl Releases for SignedReleases {
    async fn checked(&self, version: &str) -> Result<CheckedRelease, ReleaseError> {
        let base = format!("{}/v{version}", self.source);
        let sums = self.read(&format!("{base}/SHA256SUMS")).await?;
        let bundle = self
            .read(&format!("{base}/SHA256SUMS.sigstore.json"))
            .await?;
        check(version, &self.source, &self.repository, &sums, &bundle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;

    const SUMS: &[u8] = include_bytes!("../../paapeos-provenance/src/fixtures/SHA256SUMS-0.12.0");
    const BUNDLE: &[u8] =
        include_bytes!("../../paapeos-provenance/src/fixtures/SHA256SUMS-0.12.0.sigstore.json");

    #[test]
    fn the_project_is_the_default_signer() {
        let releases = SignedReleases::new(None, None).unwrap();
        assert_eq!(own_repository().split('/').count(), 2);
        assert_eq!(
            releases.source(),
            format!("https://github.com/{}/releases/download", own_repository())
        );
        let mirror =
            SignedReleases::new(Some("http://192.0.2.10/files/"), Some("owner/fork")).unwrap();
        assert_eq!(mirror.source(), "http://192.0.2.10/files");
        assert_eq!(
            mirror.identity("1.0.0"),
            "https://github.com/owner/fork/.github/workflows/release.yml@refs/tags/v1.0.0"
        );
    }

    /// A mirror on this machine that serves the 0.12.0 release's files,
    /// or the bundle of `bundle`.
    async fn mirror(bundle: &'static [u8]) -> String {
        let app = axum::Router::new()
            .route("/v0.12.0/SHA256SUMS", get(|| async { SUMS }))
            .route(
                "/v0.12.0/SHA256SUMS.sigstore.json",
                get(move || async move { bundle }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        format!("http://{address}")
    }

    #[tokio::test]
    async fn a_mirror_serves_a_release_that_must_still_be_signed() {
        let source = mirror(BUNDLE).await;
        let releases = SignedReleases::new(Some(&source), Some("Mpaape/paapeos")).unwrap();
        let checked = releases.checked("0.12.0").await.unwrap();
        assert_eq!(checked.version, "0.12.0");
        assert!(checked
            .sums
            .iter()
            .any(|sum| sum.name == "paapeos-agent-0.12.0-x86_64-pc-windows-msvc.zip"));

        // Another repository's workflow did not sign it.
        let fork = SignedReleases::new(Some(&source), Some("owner/fork")).unwrap();
        assert!(matches!(
            fork.checked("0.12.0").await,
            Err(ReleaseError::NotTrusted(_))
        ));
        // A version the mirror does not have.
        assert!(matches!(
            releases.checked("0.12.1").await,
            Err(ReleaseError::Unreachable(_))
        ));
        // A bundle that is not one.
        let broken = SignedReleases::new(Some(&mirror(b"{}").await), None).unwrap();
        assert!(matches!(
            broken.checked("0.12.0").await,
            Err(ReleaseError::NotTrusted(_))
        ));
    }

    #[tokio::test]
    async fn a_body_past_the_limit_is_never_read_whole() {
        use axum::body::Body;
        // Announced too long: refused before reading.
        let announced = axum::Router::new().route(
            "/v1.0.0/SHA256SUMS",
            get(|| async { vec![b'a'; MAX_BYTES + 1] }),
        );
        // Without a length and without an end: refused once past the limit,
        // where reading it whole would never finish.
        let endless = axum::Router::new().route(
            "/v1.0.0/SHA256SUMS",
            get(|| async {
                let chunk = axum::body::Bytes::from(vec![b'a'; 64 * 1024]);
                Body::from_stream(futures::stream::repeat_with(move || {
                    Ok::<_, std::convert::Infallible>(chunk.clone())
                }))
            }),
        );
        for app in [announced, endless] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            tokio::spawn(async move { axum::serve(listener, app).await });
            let releases = SignedReleases::new(Some(&format!("http://{address}")), None).unwrap();
            let answer = tokio::time::timeout(Duration::from_secs(10), releases.checked("1.0.0"))
                .await
                .expect("a body past the limit was read on");
            match answer {
                Err(ReleaseError::Unreachable(why)) => {
                    assert!(why.contains("longer than"), "{why}")
                }
                other => panic!("{other:?}"),
            }
        }
    }
}
