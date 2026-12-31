//! The client of container registries, over the OCI distribution API: names,
//! tags, digests, manifests and blobs, with pull tokens, `ETag` caching and
//! respect for rate limits. The updates (ADR 34) and the packages (ADR 91)
//! read registries through it.

use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::updates::settings::RegistryEntry;
use paapeos_core::updates::{ImageRef, Registry};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, ETAG, IF_NONE_MATCH};
use reqwest::{Client, Method, Response, StatusCode};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The manifests asked for, newest kinds first.
pub(crate) const MANIFESTS: &str = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";
/// The largest answer of a token realm.
const TOKEN_ANSWER_MAX: usize = 64 * 1024;
/// Most pages of tags read.
const MAX_PAGES: usize = 20;
/// Most tags kept of one repository.
const MAX_TAGS: usize = 20_000;
/// The longest manifest read.
const MANIFEST_MAX: usize = 4 * 1024 * 1024;
/// How long a rate limit stops a registry when it gives no time.
const DEFAULT_PAUSE: Duration = Duration::from_secs(15 * 60);

/// How one registry is asked.
#[derive(Clone, Default)]
pub(crate) struct Host {
    /// Who the secret of `token_file` belongs to; without it the file says
    /// `user:password`, or holds a bearer token.
    pub(crate) user: Option<String>,
    pub(crate) token_file: Option<PathBuf>,
    pub(crate) allow_http: bool,
}

/// The registry adapter.
pub struct OciRegistry {
    client: Client,
    /// The limit on one whole answer that is not a blob.
    timeout: Duration,
    hosts: HashMap<String, Host>,
    /// Bearer tokens by host and scope, with when they expire.
    tokens: Mutex<HashMap<(String, String), (String, Instant)>>,
    /// The last answer of each URL with an `ETag`.
    cache: Mutex<HashMap<String, Cached>>,
    /// Registries stopped by a rate limit, until when.
    paused: Mutex<HashMap<String, Instant>>,
}

/// An answer kept with its `ETag`: the tag, the body and the headers.
type Cached = (String, Vec<u8>, HeaderMap);

/// An answer, from the registry or the cache.
pub(crate) struct Answer {
    pub(crate) headers: HeaderMap,
    pub(crate) body: Vec<u8>,
}

fn unreachable(text: impl Into<String>) -> ProviderError {
    ProviderError::Unreachable(text.into())
}

/// Bytes in lowercase hexadecimal.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The parameters of a `WWW-Authenticate: Bearer ...` challenge.
#[must_use]
pub fn challenge(header: &str) -> Option<HashMap<String, String>> {
    let rest = header.trim().strip_prefix("Bearer ")?;
    let mut params = HashMap::new();
    let mut rest = rest.trim();
    while !rest.is_empty() {
        let (key, after) = rest.split_once('=')?;
        let after = after.trim_start();
        let (value, tail) = if let Some(quoted) = after.strip_prefix('"') {
            let end = quoted.find('"')?;
            (&quoted[..end], &quoted[end + 1..])
        } else {
            match after.find(',') {
                Some(end) => (&after[..end], &after[end..]),
                None => (after, ""),
            }
        };
        params.insert(key.trim().to_ascii_lowercase(), value.to_string());
        rest = tail.trim_start_matches([',', ' ']);
    }
    Some(params)
}

/// Seconds to wait from a `Retry-After` or `RateLimit-Remaining: 0;w=N`.
fn pause_of(headers: &HeaderMap) -> Option<Duration> {
    if let Some(after) = headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
    {
        return Some(Duration::from_secs(after.min(86_400)));
    }
    let remaining = headers.get("ratelimit-remaining")?.to_str().ok()?;
    let (count, rest) = remaining.split_once(';').unwrap_or((remaining, ""));
    if count.trim() != "0" {
        return None;
    }
    let window = rest
        .split(';')
        .find_map(|p| p.trim().strip_prefix("w="))
        .and_then(|w| w.parse::<u64>().ok())
        .unwrap_or(DEFAULT_PAUSE.as_secs());
    Some(Duration::from_secs(window.min(86_400)))
}

impl OciRegistry {
    /// The adapter, with the registries that need more than anonymous pulls
    /// over HTTPS.
    ///
    /// # Errors
    ///
    /// When the HTTP client cannot be built.
    pub fn new(entries: &[RegistryEntry], timeout: Duration) -> ProviderResult<OciRegistry> {
        let hosts = entries.iter().map(|e| {
            let host = Host {
                user: None,
                token_file: e.token_file.clone(),
                allow_http: e.allow_http,
            };
            (e.host.clone(), host)
        });
        OciRegistry::with(hosts.collect(), timeout, &[])
    }

    /// The adapter for the one registry `name`, asked as `host` says, that
    /// trusts the certificate authorities of `http` too.
    pub(crate) fn one(
        name: &str,
        host: Host,
        http: &crate::http::HttpSettings,
    ) -> ProviderResult<OciRegistry> {
        let timeout = Duration::from_secs(http.timeout_seconds.max(10));
        let hosts = HashMap::from([(name.to_string(), host)]);
        OciRegistry::with(hosts, timeout, &http.extra_ca_files)
    }

    fn with(
        hosts: HashMap<String, Host>,
        timeout: Duration,
        authorities: &[PathBuf],
    ) -> ProviderResult<OciRegistry> {
        // Registries send blobs from another host (a storage bucket):
        // redirects are followed, to HTTPS only; reqwest drops the
        // `Authorization` header when the host changes.
        let policy = reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() > 5 {
                attempt.error("too many redirects")
            } else if attempt.url().scheme() != "https"
                && attempt
                    .previous()
                    .first()
                    .is_some_and(|first| first.scheme() == "https")
            {
                attempt.error("a redirect from https to http")
            } else {
                attempt.follow()
            }
        });
        // No limit on a whole answer, which a large layer would pass: a
        // limit on connecting and on each read, and the requests that are
        // not blobs get a whole limit of their own (`send`).
        let client = Client::builder()
            .connect_timeout(timeout)
            .read_timeout(timeout)
            .redirect(policy)
            .user_agent(concat!("paapeos/", env!("CARGO_PKG_VERSION")))
            .no_proxy();
        let client = crate::http::trust_extra_cas(client, authorities)?
            .build()
            .map_err(|e| ProviderError::Invalid(format!("registry client: {e}")))?;
        Ok(OciRegistry {
            client,
            timeout,
            hosts,
            tokens: Mutex::new(HashMap::new()),
            cache: Mutex::new(HashMap::new()),
            paused: Mutex::new(HashMap::new()),
        })
    }

    fn host(&self, registry: &str) -> Host {
        self.hosts.get(registry).cloned().unwrap_or_default()
    }

    /// The base URL of a registry's API.
    fn base(&self, registry: &str) -> String {
        let api = if registry == "docker.io" {
            "registry-1.docker.io"
        } else {
            registry
        };
        let scheme = if self.host(registry).allow_http {
            "http"
        } else {
            "https"
        };
        format!("{scheme}://{api}")
    }

    /// The operator's credential for a registry: a secret with its user, or
    /// `user:password`, is sent as basic authentication, anything else as a
    /// bearer token.
    async fn credential(&self, registry: &str) -> ProviderResult<Option<String>> {
        let host = self.host(registry);
        match &host.token_file {
            Some(path) => {
                let secret = crate::http::secret(path, "registry token").await?;
                let secret = match &host.user {
                    Some(user) => format!("{user}:{secret}"),
                    None => secret,
                };
                Ok(Some(if secret.contains(':') {
                    use base64::Engine;
                    format!(
                        "Basic {}",
                        base64::engine::general_purpose::STANDARD.encode(secret)
                    )
                } else {
                    format!("Bearer {secret}")
                }))
            }
            None => Ok(None),
        }
    }

    fn check_paused(&self, registry: &str) -> ProviderResult<()> {
        let paused = self
            .paused
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(until) = paused.get(registry) {
            let now = Instant::now();
            if *until > now {
                return Err(unreachable(format!(
                    "registry {registry} limited the rate: try again in {} s",
                    (*until - now).as_secs().max(1)
                )));
            }
        }
        Ok(())
    }

    fn pause(&self, registry: &str, pause: Duration) {
        self.paused
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(registry.to_string(), Instant::now() + pause);
    }

    /// Asks the challenge's realm for a pull token.
    async fn fetch_token(
        &self,
        registry: &str,
        params: &HashMap<String, String>,
        scope: &str,
    ) -> ProviderResult<String> {
        let realm = params.get("realm").ok_or_else(|| {
            unreachable(format!("registry {registry}: a challenge with no realm"))
        })?;
        let realm_url = reqwest::Url::parse(realm)
            .map_err(|_| unreachable(format!("registry {registry}: a bad token realm")))?;
        if realm_url.scheme() != "https" && !self.host(registry).allow_http {
            return Err(unreachable(format!(
                "registry {registry}: a token realm that is not https"
            )));
        }
        let mut request = self
            .client
            .get(realm_url)
            .timeout(self.timeout)
            .query(&[("scope", scope)]);
        if let Some(service) = params.get("service") {
            request = request.query(&[("service", service)]);
        }
        if let Some(credential) = self.credential(registry).await? {
            if credential.starts_with("Basic ") {
                request = request.header(AUTHORIZATION, credential);
            }
        }
        let response = request
            .send()
            .await
            .map_err(|e| unreachable(format!("registry {registry} token: {e}")))?;
        if !response.status().is_success() {
            return Err(ProviderError::Unauthorized(format!(
                "registry {registry} refused a pull token: {}",
                response.status()
            )));
        }
        let body: Value = serde_json::from_slice(
            &crate::http::capped_body(response, "registry token", TOKEN_ANSWER_MAX).await?,
        )
        .map_err(|e| unreachable(format!("registry {registry} token: {e}")))?;
        let token = body
            .get("token")
            .or_else(|| body.get("access_token"))
            .and_then(Value::as_str)
            .ok_or_else(|| unreachable(format!("registry {registry}: no token in the answer")))?
            .to_string();
        let lifetime = body
            .get("expires_in")
            .and_then(Value::as_u64)
            .unwrap_or(60)
            .clamp(30, 3600);
        self.tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                (registry.to_string(), scope.to_string()),
                (
                    token.clone(),
                    Instant::now() + Duration::from_secs(lifetime - 10),
                ),
            );
        Ok(token)
    }

    async fn send(
        &self,
        method: &Method,
        url: &str,
        accept: &str,
        authorization: Option<&str>,
        etag: Option<&str>,
    ) -> ProviderResult<Response> {
        let mut request = self
            .client
            .request(method.clone(), url)
            .header(ACCEPT, accept);
        // A blob is read in pieces, each under the read limit; anything
        // else must come whole in time.
        if !url.contains("/blobs/") {
            request = request.timeout(self.timeout);
        }
        if let Some(authorization) = authorization {
            let mut value = HeaderValue::from_str(authorization).map_err(|_| {
                ProviderError::Invalid("a registry credential is not a header".into())
            })?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        if let Some(etag) = etag {
            request = request.header(IF_NONE_MATCH, etag);
        }
        request.send().await.map_err(|e| {
            if e.is_timeout() {
                ProviderError::Timeout(format!("registry: {e}"))
            } else {
                unreachable(format!("registry: {e}"))
            }
        })
    }

    /// One request to `registry` for `repository`, with a pull token when the
    /// registry asks for one, and the cached answer when it did not change.
    pub(crate) async fn request(
        &self,
        method: Method,
        registry: &str,
        repository: &str,
        path: &str,
        accept: &str,
        limit: usize,
    ) -> ProviderResult<Answer> {
        let scope = format!("repository:{repository}:pull");
        let about = (repository, scope.as_str());
        self.scoped(method, registry, about, path, accept, limit)
            .await
    }

    /// A page of the names of the registry's repositories, those after
    /// `after`, and whether there are more.
    ///
    /// `/v2/_catalog` is older than the distribution specification and not in
    /// it: a registry may refuse it, or not have it.
    pub(crate) async fn catalog(
        &self,
        registry: &str,
        after: Option<&str>,
        count: usize,
    ) -> ProviderResult<(Vec<String>, bool)> {
        #[derive(serde::Deserialize)]
        struct Catalog {
            repositories: Option<Vec<String>>,
        }
        let mut path = format!("/v2/_catalog?n={count}");
        if let Some(after) = after {
            path.push_str("&last=");
            path.extend(url::form_urlencoded::byte_serialize(after.as_bytes()));
        }
        let about = ("the list of its repositories", "registry:catalog:*");
        let json = "application/json";
        let answer = self
            .scoped(Method::GET, registry, about, &path, json, MANIFEST_MAX)
            .await?;
        let body: Catalog = serde_json::from_slice(&answer.body)
            .map_err(|e| ProviderError::Invalid(format!("registry {registry}: its list: {e}")))?;
        let more = crate::http::next_link(&answer.headers).is_some();
        Ok((body.repositories.unwrap_or_default(), more))
    }

    /// One request to `registry` under a scope, which is about `what`.
    async fn scoped(
        &self,
        method: Method,
        registry: &str,
        (what, scope): (&str, &str),
        path: &str,
        accept: &str,
        limit: usize,
    ) -> ProviderResult<Answer> {
        self.check_paused(registry)?;
        let url = format!("{}{path}", self.base(registry));
        let cached_token = {
            let tokens = self
                .tokens
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            tokens
                .get(&(registry.to_string(), scope.to_string()))
                .filter(|(_, until)| *until > Instant::now())
                .map(|(token, _)| format!("Bearer {token}"))
        };
        let mut authorization = match cached_token {
            Some(token) => Some(token),
            None => self.credential(registry).await?,
        };
        let cached = (method == Method::GET)
            .then(|| {
                self.cache
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(&url)
                    .cloned()
            })
            .flatten();
        let etag = cached.as_ref().map(|(etag, _, _)| etag.as_str());
        let mut response = self
            .send(&method, &url, accept, authorization.as_deref(), etag)
            .await?;
        if response.status() == StatusCode::UNAUTHORIZED {
            let header = response
                .headers()
                .get("www-authenticate")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            if let Some(params) = challenge(header) {
                let token = self.fetch_token(registry, &params, scope).await?;
                authorization = Some(format!("Bearer {token}"));
                response = self
                    .send(&method, &url, accept, authorization.as_deref(), etag)
                    .await?;
            }
        }
        let status = response.status();
        let headers = response.headers().clone();
        if let Some(pause) = pause_of(&headers) {
            self.pause(registry, pause);
        }
        if status == StatusCode::TOO_MANY_REQUESTS {
            if pause_of(&headers).is_none() {
                self.pause(registry, DEFAULT_PAUSE);
            }
            return Err(unreachable(format!("registry {registry} limited the rate")));
        }
        if status == StatusCode::NOT_MODIFIED {
            if let Some((_, body, headers)) = cached {
                return Ok(Answer { headers, body });
            }
        }
        if status == StatusCode::NOT_FOUND {
            return Err(ProviderError::NotFound(format!(
                "registry {registry}: {what} has nothing there"
            )));
        }
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(ProviderError::Unauthorized(format!(
                "registry {registry} refused {what}: {status}"
            )));
        }
        if !status.is_success() {
            return Err(unreachable(format!("registry {registry}: {status}")));
        }
        let mut body = Vec::new();
        if method != Method::HEAD {
            let mut response = response;
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|e| unreachable(format!("registry {registry}: {e}")))?
            {
                if body.len() + chunk.len() > limit {
                    return Err(ProviderError::Invalid(format!(
                        "registry {registry}: an answer larger than {limit} bytes"
                    )));
                }
                body.extend_from_slice(&chunk);
            }
        }
        if let Some(etag) = headers.get(ETAG).and_then(|v| v.to_str().ok()) {
            if method == Method::GET {
                self.cache
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(url, (etag.to_string(), body.clone(), headers.clone()));
            }
        }
        Ok(Answer { headers, body })
    }

    /// A manifest (or index) of `image` at `reference`, with its digest.
    pub(crate) async fn manifest(
        &self,
        image: &ImageRef,
        reference: &str,
    ) -> ProviderResult<(Value, String)> {
        let (body, digest) = self.manifest_bytes(image, reference).await?;
        let value = serde_json::from_slice(&body)
            .map_err(|e| ProviderError::Invalid(format!("registry: a manifest: {e}")))?;
        Ok((value, digest))
    }

    /// The same as the registry keeps it, byte for byte.
    pub(crate) async fn manifest_bytes(
        &self,
        image: &ImageRef,
        reference: &str,
    ) -> ProviderResult<(Vec<u8>, String)> {
        let answer = self
            .request(
                Method::GET,
                &image.registry,
                &image.repository,
                &format!("/v2/{}/manifests/{reference}", image.repository),
                MANIFESTS,
                MANIFEST_MAX,
            )
            .await?;
        let digest = format!("sha256:{}", hex(&Sha256::digest(&answer.body)));
        if reference.starts_with("sha256:") && digest != reference {
            return Err(ProviderError::Invalid(format!(
                "registry {}: a manifest that does not match its digest",
                image.registry
            )));
        }
        Ok((answer.body, digest))
    }

    /// The URL and authorization to read a blob, for the reader of layers.
    pub(crate) fn blob_url(&self, image: &ImageRef, digest: &str) -> String {
        format!(
            "{}/v2/{}/blobs/{digest}",
            self.base(&image.registry),
            image.repository
        )
    }

    /// A blob, as a response to read in pieces.
    pub(crate) async fn blob(&self, image: &ImageRef, digest: &str) -> ProviderResult<Response> {
        self.check_paused(&image.registry)?;
        let scope = format!("repository:{}:pull", image.repository);
        let url = self.blob_url(image, digest);
        let token = self
            .tokens
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&(image.registry.clone(), scope))
            .map(|(token, _)| format!("Bearer {token}"));
        let authorization = match token {
            Some(token) => Some(token),
            None => self.credential(&image.registry).await?,
        };
        let response = self
            .send(&Method::GET, &url, "*/*", authorization.as_deref(), None)
            .await?;
        if !response.status().is_success() {
            return Err(unreachable(format!(
                "registry {}: a layer: {}",
                image.registry,
                response.status()
            )));
        }
        Ok(response)
    }
}

#[paapeos_core::async_trait]
impl Registry for OciRegistry {
    async fn tags(&self, image: &ImageRef) -> ProviderResult<Vec<String>> {
        let mut tags = Vec::new();
        let mut path = format!("/v2/{}/tags/list?n=1000", image.repository);
        for _ in 0..MAX_PAGES {
            let answer = self
                .request(
                    Method::GET,
                    &image.registry,
                    &image.repository,
                    &path,
                    "application/json",
                    MANIFEST_MAX,
                )
                .await?;
            let body: Value = serde_json::from_slice(&answer.body)
                .map_err(|e| ProviderError::Invalid(format!("registry tags: {e}")))?;
            let page = body
                .get("tags")
                .and_then(Value::as_array)
                .map(|tags| {
                    tags.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            tags.extend(page);
            if tags.len() >= MAX_TAGS {
                tags.truncate(MAX_TAGS);
                break;
            }
            match crate::http::next_link(&answer.headers) {
                // The next page is on the same registry: only its path is kept.
                Some(next) => {
                    let next = match reqwest::Url::parse(&next) {
                        Ok(url) => format!(
                            "{}{}",
                            url.path(),
                            url.query().map(|q| format!("?{q}")).unwrap_or_default()
                        ),
                        Err(_) => next,
                    };
                    if !next.starts_with("/v2/") {
                        break;
                    }
                    path = next;
                }
                None => break,
            }
        }
        Ok(tags)
    }

    async fn digest(&self, image: &ImageRef, tag: &str) -> ProviderResult<String> {
        let answer = self
            .request(
                Method::HEAD,
                &image.registry,
                &image.repository,
                &format!("/v2/{}/manifests/{tag}", image.repository),
                MANIFESTS,
                0,
            )
            .await?;
        if let Some(digest) = answer
            .headers
            .get("docker-content-digest")
            .and_then(|v| v.to_str().ok())
            .filter(|d| paapeos_core::updates::is_digest(d))
        {
            return Ok(digest.to_string());
        }
        // No digest header: the manifest itself, hashed.
        Ok(self.manifest(image, tag).await?.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenges_are_read() {
        let params = challenge(
            "Bearer realm=\"https://auth.example.org/token\",service=\"registry.example.org\",scope=\"repository:lab/site:pull\"",
        )
        .unwrap();
        assert_eq!(params["realm"], "https://auth.example.org/token");
        assert_eq!(params["service"], "registry.example.org");
        assert!(challenge("Basic realm=\"x\"").is_none());
    }

    #[test]
    fn rate_limits_are_read() {
        let mut headers = HeaderMap::new();
        headers.insert("ratelimit-remaining", "0;w=21600".parse().unwrap());
        assert_eq!(pause_of(&headers), Some(Duration::from_secs(21600)));
        headers.insert("ratelimit-remaining", "76;w=21600".parse().unwrap());
        assert_eq!(pause_of(&headers), None);
        headers.insert("retry-after", "30".parse().unwrap());
        assert_eq!(pause_of(&headers), Some(Duration::from_secs(30)));
    }
}
