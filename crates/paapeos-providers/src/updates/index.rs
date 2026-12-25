//! The update index over HTTP (ADR 59): the adapter behind [`Indexes`].
//!
//! What it returns is what the server installs and hands to the house's
//! devices, so everything is checked here:
//!
//! - the project's index is read from the release source and believed only
//!   when the signed `SHA256SUMS` of the release it names lists its SHA-256;
//! - somebody else's has no signature: it is read over `https` (or `http` to
//!   this computer) and may not call itself the project's;
//! - a file is used only when its size and its SHA-256 are the ones of the
//!   index.
//!
//! Nothing secret is ever sent: no credential, no cookie, no referrer. The
//! reasons of a failure may name an address inside the network, so only
//! operators see them, as with a mirror of the releases (ADR 43).

use super::oci::hex;
use crate::http::{capped_body, describe, trust_extra_cas, HttpSettings};
use crate::releases::{own_repository, source_of};
use paapeos_core::pool::Releases;
use paapeos_core::ports::ProviderError;
use paapeos_core::updates::index::{is_index_address, Index, INDEX_MAX_BYTES, PROJECT};
use paapeos_core::updates::{
    FileAt, IndexFailure, IndexPlace, Indexes, ReadIndex, Trust, UpdatesSettings,
};
use paapeos_provenance::Tag;
use reqwest::{redirect, Response, Url};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// The index's name, in a release and at a mirror.
const FILE: &str = "index.json";
/// Most redirects followed for one request.
const MAX_REDIRECTS: usize = 10;
/// The slowest download waited for, in bytes per second: a file has the
/// time of a request, and this much more for its size.
const SLOWEST: u64 = 64 * 1024;

/// The adapter of `settings`, `None` when updates are off and no client is
/// kept. `source` and
/// `repository` are `[pool.install] releases` and `repository`: they place
/// the project's index too. `releases` proves a release signed.
///
/// # Errors
///
/// A sentence when the release source is not an address or the HTTP client
/// cannot be built.
pub fn build(
    settings: &UpdatesSettings,
    source: Option<&str>,
    repository: Option<&str>,
    releases: Arc<dyn Releases>,
    http: &HttpSettings,
) -> Result<Option<Arc<dyn Indexes>>, String> {
    if !settings.enabled && !settings.keep_clients {
        return Ok(None);
    }
    let indexes = HttpIndexes::new(settings, source, repository, releases, http)?;
    Ok(Some(Arc::new(indexes)))
}

/// Indexes and their files, read over HTTP.
pub struct HttpIndexes {
    http: reqwest::Client,
    timeout: Duration,
    releases: Arc<dyn Releases>,
    /// Where the project's index is.
    project: Url,
    /// Where the release files are, ending in `/`.
    source: Url,
    /// Where the project publishes its files, ending in `/`; they are read
    /// from `source` instead.
    published: String,
    /// The largest file downloaded, in bytes.
    file_max: u64,
    /// One file is written at a time, so that two requests for the same one
    /// never write the same part.
    saving: tokio::sync::Mutex<()>,
}

impl HttpIndexes {
    /// See [`build`]. Calls nothing until asked.
    ///
    /// # Errors
    ///
    /// A sentence when the release source is not an address or the HTTP
    /// client cannot be built.
    pub fn new(
        settings: &UpdatesSettings,
        source: Option<&str>,
        repository: Option<&str>,
        releases: Arc<dyn Releases>,
        http: &HttpSettings,
    ) -> Result<HttpIndexes, String> {
        let repository = repository.unwrap_or(own_repository());
        let source = source_of(source, repository);
        let project = match source.strip_suffix("/releases/download") {
            Some(home) => format!("{home}/releases/latest/download/{FILE}"),
            None => format!("{source}/{FILE}"),
        };
        let address = |text: &str| {
            Url::parse(text)
                .ok()
                .filter(|url| matches!(url.scheme(), "http" | "https"))
                .ok_or_else(|| "the release source is not a web address".to_string())
        };
        let timeout = Duration::from_secs(http.timeout_seconds.max(30));
        Ok(HttpIndexes {
            http: client(timeout, &http.extra_ca_files)?,
            timeout,
            releases,
            project: address(&project)?,
            source: address(&format!("{source}/"))?,
            published: format!("https://github.com/{repository}/releases/download/"),
            file_max: settings.limits.file_mib.saturating_mul(1024 * 1024),
            saving: tokio::sync::Mutex::new(()),
        })
    }

    /// Whether a file may be read from `url`: `https`, `http` to this
    /// computer, or below the release source, which the operator named and
    /// may be a plain `http` mirror.
    fn allowed(&self, url: &Url) -> bool {
        is_index_address(url.as_str()) || url.as_str().starts_with(self.source.as_str())
    }

    async fn get(&self, url: Url, timeout: Duration) -> Result<Response, IndexFailure> {
        let name = shown(&url);
        let response = self
            .http
            .get(url)
            .timeout(timeout)
            .send()
            .await
            .map_err(|error| IndexFailure::Unreachable(format!("{name}: {}", describe(&error))))?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let why = if status.is_redirection() {
            "a redirect that is not followed: one too many, or one that leaves https"
        } else {
            "not the file"
        };
        Err(IndexFailure::Unreachable(format!(
            "{name}: HTTP {}, {why}",
            status.as_u16()
        )))
    }

    /// Why the project's `index`, read as `bytes`, is believed: a signed
    /// release lists its SHA-256.
    async fn signed(&self, index: &Index, bytes: &[u8]) -> Result<Trust, IndexFailure> {
        let refused = |why: String| Err(IndexFailure::NotTrusted(why));
        if index.id != PROJECT {
            return refused(format!(
                "the index at the project's releases has the id {}, not {PROJECT}",
                index.id
            ));
        }
        let release = index.release.as_deref().unwrap_or_default();
        let checked = match Tag::parse(release) {
            Some(Tag::Release(version)) => self.releases.checked(&version).await,
            // One program alone: its release carries the whole index too.
            Some(Tag::Program { .. }) => self.releases.checked_program(release).await,
            None => {
                return refused(format!(
                    "the project's index names the release \"{release}\", which is not v<version>: no signature can be checked"
                ))
            }
        };
        let checked = match checked {
            Ok(checked) => checked,
            Err(error) => {
                return refused(format!(
                    "the project's index says it is of the release {release}, which cannot be checked: {error}"
                ))
            }
        };
        let Some(sum) = checked.sums.iter().find(|sum| sum.name == FILE) else {
            return refused(format!(
                "the signed sums of the release {release} do not list {FILE}"
            ));
        };
        let found = hex(&Sha256::digest(bytes));
        if found != sum.sha256 {
            return refused(format!(
                "the project's index has the SHA-256 {found}, and the signed sums of the release {release} give {}",
                sum.sha256
            ));
        }
        Ok(Trust::Signed {
            signer: checked.signer,
            release: release.to_string(),
        })
    }

    /// Makes every file address of `index`, read from `base`, absolute.
    fn resolve(&self, index: &mut Index, base: &Url, project: bool) -> Result<(), IndexFailure> {
        for (at, entry) in index.entries.iter_mut().enumerate() {
            for (number, file) in entry.files.iter_mut().enumerate() {
                let url = match file.url.strip_prefix(&self.published) {
                    Some(rest) if project => Url::parse(&format!("{}{rest}", self.source)),
                    _ => base.join(&file.url),
                };
                // `http` to this computer means something only in an index
                // that this computer, or a plain mirror, serves: another
                // machine may not make the server call its own services.
                let url = url.ok().filter(|url| {
                    self.allowed(url) && (url.scheme() == "https" || base.scheme() == "http")
                });
                let Some(url) = url else {
                    return Err(IndexFailure::Invalid(format!(
                        "index field entries[{at}].files[{number}].url is not an address this index may name: https without credentials, or http to this computer when the index is read that way too"
                    )));
                };
                file.url = url.into();
            }
        }
        Ok(())
    }

    /// Begins to read `file`, refusing at once what cannot be it.
    async fn download(&self, file: &FileAt, max: u64) -> Result<Download, IndexFailure> {
        let url = Url::parse(&file.address)
            .ok()
            .filter(|url| self.allowed(url))
            .ok_or_else(|| {
                IndexFailure::Invalid(
                    "the file's address is not https (http only to this computer) without credentials"
                        .to_string(),
                )
            })?;
        let name = shown(&url);
        if file.size > max {
            return Err(IndexFailure::TooLarge(format!(
                "{name}: it has {} bytes, and at most {max} are downloaded",
                file.size
            )));
        }
        let timeout = self.timeout + Duration::from_secs(file.size / SLOWEST);
        let response = self.get(url, timeout).await?;
        if let Some(length) = response.content_length().filter(|n| *n != file.size) {
            return Err(IndexFailure::Mismatch(format!(
                "{name}: it has {length} bytes, and the index gives {}",
                file.size
            )));
        }
        Ok(Download {
            response,
            name,
            hash: Sha256::new(),
            seen: 0,
            size: file.size,
            sha256: file.sha256.clone(),
        })
    }
}

/// A file on its way.
struct Download {
    response: Response,
    name: String,
    hash: Sha256,
    seen: u64,
    size: u64,
    sha256: String,
}

impl Download {
    /// The next piece. `None` says that the whole file came and that its
    /// size and SHA-256 are the ones of the index; until then nothing read
    /// may be used.
    async fn next(&mut self) -> Result<Option<impl AsRef<[u8]>>, IndexFailure> {
        let name = &self.name;
        let piece = self.response.chunk().await.map_err(|error| {
            let why = if error.is_timeout() {
                "it took too long"
            } else {
                "the connection broke off"
            };
            IndexFailure::Unreachable(format!(
                "{name}: {why} after {} of {} bytes",
                self.seen, self.size
            ))
        })?;
        if let Some(piece) = piece {
            self.seen += piece.len() as u64;
            if self.seen > self.size {
                return Err(IndexFailure::Mismatch(format!(
                    "{name}: it is longer than the {} bytes the index gives",
                    self.size
                )));
            }
            self.hash.update(&piece);
            return Ok(Some(piece));
        }
        if self.seen != self.size {
            return Err(IndexFailure::Mismatch(format!(
                "{name}: it has {} bytes, and the index gives {}",
                self.seen, self.size
            )));
        }
        let found = hex(&self.hash.finalize_reset());
        if found != self.sha256 {
            return Err(IndexFailure::Mismatch(format!(
                "{name}: its SHA-256 is {found}, and the index gives {}",
                self.sha256
            )));
        }
        Ok(None)
    }
}

/// The part of a file being written, removed however the writing ends (the
/// caller giving up included). Once renamed there is nothing left to remove.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[paapeos_core::async_trait]
impl Indexes for HttpIndexes {
    async fn read(&self, place: &IndexPlace) -> Result<ReadIndex, IndexFailure> {
        let (address, base) = match place {
            IndexPlace::Project => (self.project.to_string(), self.project.clone()),
            // Told by the address of every release's: what is kept from one
            // is updated from the next.
            IndexPlace::Release { version } => (
                self.project.to_string(),
                self.source
                    .join(&format!("v{version}/{FILE}"))
                    .map_err(|_| IndexFailure::Invalid("that is no version".to_string()))?,
            ),
            IndexPlace::Other { address } => {
                // Not repeated in the reason: it may hold a password.
                let base = Url::parse(address)
                    .ok()
                    .filter(|url| is_index_address(address) && is_index_address(url.as_str()))
                    .ok_or_else(|| {
                        IndexFailure::Invalid(
                            "an index is read from an https address (http only to this computer) without credentials"
                                .to_string(),
                        )
                    })?;
                (address.clone(), base)
            }
        };
        let response = self.get(base.clone(), self.timeout).await?;
        let bytes = capped_body(response, &shown(&base), INDEX_MAX_BYTES)
            .await
            .map_err(|error| match error {
                // The only thing it finds invalid is the length.
                ProviderError::Invalid(why) => IndexFailure::TooLarge(why),
                other => IndexFailure::Unreachable(other.to_string()),
            })?;
        let mut index = Index::from_json(&bytes)?;
        let project = !matches!(place, IndexPlace::Other { .. });
        if let IndexPlace::Release { version } = place {
            if index.release.as_deref() != Some(format!("v{version}").as_str()) {
                return Err(IndexFailure::NotTrusted(format!(
                    "the index of the release {version} says it is of another"
                )));
            }
        }
        let trust = if project {
            self.signed(&index, &bytes).await?
        } else if index.id == PROJECT {
            return Err(IndexFailure::NotTrusted(format!(
                "the index says it is {PROJECT}, the project's own, which is read only from the project's releases"
            )));
        } else {
            Trust::Unsigned
        };
        self.resolve(&mut index, &base, project)?;
        Ok(ReadIndex {
            index,
            address,
            trust,
        })
    }

    async fn bytes(&self, file: &FileAt) -> Result<Vec<u8>, IndexFailure> {
        let max = self.file_max.min(INDEX_MAX_BYTES as u64);
        let mut download = self.download(file, max).await?;
        let mut bytes = Vec::new();
        while let Some(piece) = download.next().await? {
            bytes.extend_from_slice(piece.as_ref());
        }
        Ok(bytes)
    }

    async fn save(&self, file: &FileAt, to: &Path) -> Result<(), IndexFailure> {
        let _one = self.saving.lock().await;
        let mut download = self.download(file, self.file_max).await?;
        let name = download.name.clone();
        let written = |error: std::io::Error| {
            IndexFailure::Unreachable(format!("{name}: it cannot be written: {}", error.kind()))
        };
        let mut part = to.as_os_str().to_owned();
        part.push(".part");
        let part = Part(part.into());
        let mut out = tokio::fs::File::create(&part.0).await.map_err(written)?;
        while let Some(piece) = download.next().await? {
            out.write_all(piece.as_ref()).await.map_err(written)?;
        }
        out.flush().await.map_err(written)?;
        out.sync_all().await.map_err(written)?;
        drop(out);
        tokio::fs::rename(&part.0, to).await.map_err(written)
    }
}

/// The client of indexes and files. A request has its own limit, longer for
/// a large file; `stalled` is how long a server may send nothing before the
/// request is given up.
fn client(stalled: Duration, extra_cas: &[PathBuf]) -> Result<reqwest::Client, String> {
    // Release files are often served from another host (a CDN) after a
    // redirect, and nothing secret goes along.
    let builder = reqwest::Client::builder()
        .read_timeout(stalled)
        .referer(false)
        .redirect(redirect::Policy::custom(|attempt| {
            let previous = attempt.previous();
            let follow = previous.len() <= MAX_REDIRECTS
                && previous
                    .last()
                    .is_some_and(|from| may_follow(from, attempt.url()));
            if follow {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .user_agent(concat!("paapeos/", env!("CARGO_PKG_VERSION")));
    trust_extra_cas(builder, extra_cas)
        .map_err(|error| error.to_string())?
        .build()
        .map_err(|error| format!("cannot build the HTTP client: {error}"))
}

/// Whether a redirect from `from` to `to` may be followed: always to
/// `https`; to `http` only from `http`, and never between this computer and
/// another machine.
fn may_follow(from: &Url, to: &Url) -> bool {
    to.scheme() == "https"
        || (to.scheme() == "http"
            && from.scheme() == "http"
            && is_index_address(from.as_str()) == is_index_address(to.as_str()))
}

/// `url` as a reason shows it: without its query, which may hold a key.
fn shown(url: &Url) -> String {
    let mut url = url.clone();
    url.set_query(None);
    url.set_fragment(None);
    url.into()
}

#[cfg(test)]
mod tests;
