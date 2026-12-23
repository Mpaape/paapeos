//! A release's files, taken from where they are published only once the
//! release is proven signed. Behind the feature `download`: the check itself
//! reads nothing over the network.

use crate::sigstore::Trust;
use crate::{check_with, own_repository, Tag};
use paapeos_core::pool::CheckedRelease;
use sha2::{Digest, Sha256};
use std::time::Duration;

/// Most bytes of `SHA256SUMS` and of its bundle.
const SUMS_MAX: usize = 1 << 20;

/// Where a release's files are, and who must have signed them.
pub struct Source {
    /// Where the files are, one directory per tag.
    pub url: String,
    /// The repository whose release workflow must have signed them.
    pub repository: String,
    /// The Sigstore that must have vouched for it:
    /// [`Trust::public_good`] everywhere but in tests.
    pub trust: Trust,
}

impl Source {
    /// The releases of the project this build comes from.
    ///
    /// # Examples
    ///
    /// ```
    /// let source = paapeos_provenance::download::Source::own();
    /// assert!(source.url.ends_with("/releases/download"));
    /// ```
    #[must_use]
    pub fn own() -> Source {
        let repository = own_repository();
        Source {
            url: format!("https://github.com/{repository}/releases/download"),
            repository: repository.to_string(),
            trust: Trust::public_good(),
        }
    }

    /// A client for these files, which says it is `user_agent`.
    ///
    /// # Errors
    ///
    /// A sentence when the client cannot be built.
    pub fn client(&self, user_agent: &str) -> Result<reqwest::Client, String> {
        // Release files are often served from another host after a redirect;
        // an https source never goes on to http.
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(300))
            .redirect(reqwest::redirect::Policy::limited(10))
            .https_only(self.url.starts_with("https://"))
            .user_agent(user_agent)
            .build()
            .map_err(|error| format!("cannot build the HTTP client: {error}"))
    }

    /// The full release `version`, proven signed. The release of everything:
    /// one of a program alone, signed for another tag, proves none of its
    /// files.
    ///
    /// # Errors
    ///
    /// A sentence when its sums cannot be read or their signature does not
    /// hold.
    pub async fn release(
        &self,
        http: &reqwest::Client,
        version: &str,
    ) -> Result<CheckedRelease, String> {
        let base = format!("{}/v{version}", self.url);
        let sums = read(http, &format!("{base}/SHA256SUMS"), SUMS_MAX).await?;
        let bundle = read(http, &format!("{base}/SHA256SUMS.sigstore.json"), SUMS_MAX).await?;
        check_with(
            &self.trust,
            &Tag::Release(version.into()),
            &self.url,
            &self.repository,
            &sums,
            &bundle,
        )
        .map_err(|error| error.to_string())
    }
}

/// The file `name` of a release already proven signed, of at most `max`
/// bytes, when it is the one its sums list.
///
/// # Errors
///
/// A sentence when the release has no such file, it cannot be read, is
/// longer, or is another one.
pub async fn file(
    http: &reqwest::Client,
    release: &CheckedRelease,
    name: &str,
    max: usize,
) -> Result<Vec<u8>, String> {
    let version = &release.version;
    let listed = release
        .sums
        .iter()
        .find(|sum| sum.name == name)
        .ok_or_else(|| format!("release {version} has no {name}"))?;
    let bytes = read(http, &format!("{}/v{version}/{name}", release.source), max).await?;
    let sum: String = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if sum != listed.sha256 {
        return Err(format!(
            "{name} does not match its checksum in SHA256SUMS (it lists {}, this is {sum})",
            listed.sha256
        ));
    }
    Ok(bytes)
}

/// The body at `url`, given up as soon as it passes `max` bytes.
async fn read(http: &reqwest::Client, url: &str, max: usize) -> Result<Vec<u8>, String> {
    let unreadable = |error: String| format!("{url} could not be read: {error}");
    let mut response = http
        .get(url)
        .send()
        .await
        .map_err(|error| unreadable(error.to_string()))?;
    if !response.status().is_success() {
        return Err(unreadable(format!("answered {}", response.status())));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| unreadable(error.to_string()))?
    {
        if body.len() + chunk.len() > max {
            return Err(unreadable(format!("longer than {max} bytes")));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
