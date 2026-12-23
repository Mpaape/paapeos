//! The HTTP client every adapter shares, and the `[http]` section of the
//! configuration file that tunes it.

use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::studio::photos::{Thumbnail, THUMBNAIL_MAX, THUMBNAIL_TYPES};
use reqwest::header::HeaderMap;
use reqwest::{redirect, Client, RequestBuilder, Url};
use serde::Deserialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How the adapters talk to the services: the `[http]` section.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct HttpSettings {
    /// Time limit for each request to a provider.
    pub timeout_seconds: u64,
    /// Extra certificate authorities (PEM) to trust, e.g. an internal CA.
    pub extra_ca_files: Vec<PathBuf>,
}

impl Default for HttpSettings {
    fn default() -> Self {
        HttpSettings {
            timeout_seconds: 5,
            extra_ca_files: Vec::new(),
        }
    }
}

/// Most redirects followed for one request.
const MAX_REDIRECTS: usize = 10;

/// Builds the HTTP client shared by the providers.
///
/// It follows a redirect only to the same scheme, host and port (see
/// [`redirect_allowed`]): adapters send tokens in custom
/// headers (`X-Plex-Token`, `X-Api-Key`) that would otherwise go along to
/// whatever host a redirect names. A redirect that is not followed comes back
/// as the `3xx` response itself.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when a certificate file cannot be read or
/// parsed, or the client cannot be built.
///
/// # Examples
///
/// ```
/// use paapeos_providers::http::{client, HttpSettings};
///
/// let http = client(&HttpSettings::default(), None)?;
/// # let _ = http;
/// # Ok::<(), paapeos_core::ports::ProviderError>(())
/// ```
pub fn client(config: &HttpSettings, extra_ca: Option<&PathBuf>) -> ProviderResult<Client> {
    let policy = redirect::Policy::custom(|attempt| {
        let previous = attempt.previous();
        if previous.len() > MAX_REDIRECTS {
            return attempt.error("too many redirects");
        }
        match previous.last() {
            Some(from) if !redirect_allowed(from, attempt.url()) => attempt.stop(),
            _ => attempt.follow(),
        }
    });
    let mut builder = Client::builder()
        .timeout(Duration::from_secs(config.timeout_seconds.max(1)))
        .redirect(policy)
        .user_agent(concat!("paapeos/", env!("CARGO_PKG_VERSION")));
    builder = trust_extra_cas(builder, config.extra_ca_files.iter().chain(extra_ca))?;
    builder
        .build()
        .map_err(|error| ProviderError::Invalid(format!("cannot build HTTP client: {error}")))
}

/// `builder`, trusting the certificate authorities in the PEM files of
/// `paths` too.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when a file cannot be read or parsed.
pub(crate) fn trust_extra_cas<'a>(
    mut builder: reqwest::ClientBuilder,
    paths: impl IntoIterator<Item = &'a PathBuf>,
) -> ProviderResult<reqwest::ClientBuilder> {
    for path in paths {
        let pem = std::fs::read(path).map_err(|error| {
            ProviderError::Invalid(format!("cannot read CA file {}: {error}", path.display()))
        })?;
        let certificates = reqwest::Certificate::from_pem_bundle(&pem).map_err(|error| {
            ProviderError::Invalid(format!("invalid CA file {}: {error}", path.display()))
        })?;
        for certificate in certificates {
            builder = builder.add_root_certificate(certificate);
        }
    }
    Ok(builder)
}

/// Whether a redirect from `from` to `to` may be followed: the same
/// scheme, host and port, a port left out being the scheme's own. Another
/// port of a machine is another service, and `http` and `https` are
/// different ports: a token in a header follows to neither.
#[must_use]
pub fn redirect_allowed(from: &Url, to: &Url) -> bool {
    let same_host = match (from.host_str(), to.host_str()) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        _ => false,
    };
    same_host
        && from.scheme() == to.scheme()
        && from.port_or_known_default() == to.port_or_known_default()
}

/// Sends a request and reads a JSON body, naming the provider in any error.
/// Public for adapters built outside this crate, such as the example of the
/// native widget guide.
///
/// # Errors
///
/// A [`ProviderError`] for each way the call can fail: a timeout, no
/// connection, a status that is not a success, a body that is not JSON.
pub async fn json(request: RequestBuilder, provider: &str) -> ProviderResult<Value> {
    json_with_headers(request, provider)
        .await
        .map(|(_, body)| body)
}

/// Like [`json`], and also returns the response headers, for the APIs that
/// page through them (`Link`, `X-Total-Count`).
pub(crate) async fn json_with_headers(
    request: RequestBuilder,
    provider: &str,
) -> ProviderResult<(HeaderMap, Value)> {
    let response = request.send().await.map_err(|error| {
        let message = format!("{provider}: {}", describe(&error));
        if error.is_timeout() {
            ProviderError::Timeout(message)
        } else {
            ProviderError::Unreachable(message)
        }
    })?;
    let status = response.status();
    if !status.is_success() {
        return Err(status_error(provider, status.as_u16()));
    }
    let headers = response.headers().clone();
    let body = response
        .json::<Value>()
        .await
        .map_err(|error| ProviderError::Invalid(format!("{provider}: {}", describe(&error))))?;
    Ok((headers, body))
}

/// Like [`json`], but refuses a body longer than `max` bytes without
/// reading the rest of it: for a peer that is not trusted to keep its
/// answers small (an identity provider, whose keys and tokens are read by
/// unauthenticated routes).
pub(crate) async fn json_capped(
    request: RequestBuilder,
    provider: &str,
    max: usize,
) -> ProviderResult<Value> {
    let response = send(request, provider).await?;
    let body = capped_body(response, provider, max).await?;
    serde_json::from_slice(&body)
        .map_err(|_| ProviderError::Invalid(format!("{provider}: response is not valid JSON")))
}

/// Sends a request; the answer, whatever its status.
pub(crate) async fn answer(
    request: RequestBuilder,
    provider: &str,
) -> ProviderResult<reqwest::Response> {
    request.send().await.map_err(|error| {
        let message = format!("{provider}: {}", describe(&error));
        if error.is_timeout() {
            ProviderError::Timeout(message)
        } else {
            ProviderError::Unreachable(message)
        }
    })
}

/// Sends a request; the answer, when its status is a success.
pub(crate) async fn send(
    request: RequestBuilder,
    provider: &str,
) -> ProviderResult<reqwest::Response> {
    let response = answer(request, provider).await?;
    let status = response.status();
    if !status.is_success() {
        return Err(status_error(provider, status.as_u16()));
    }
    Ok(response)
}

/// The small image `response` carries, refused when its type is not one of
/// [`THUMBNAIL_TYPES`] or it is longer than [`THUMBNAIL_MAX`].
pub(crate) async fn image(
    response: reqwest::Response,
    provider: &str,
) -> ProviderResult<Thumbnail> {
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .map(|value| value.trim().to_ascii_lowercase())
        .unwrap_or_default();
    if !THUMBNAIL_TYPES.contains(&content_type.as_str()) {
        return Err(ProviderError::Invalid(format!(
            "{provider}: the thumbnail is not an image"
        )));
    }
    let bytes = capped_body(response, provider, THUMBNAIL_MAX).await?;
    Ok(Thumbnail {
        content_type,
        bytes,
    })
}

/// The body of `response`, refused as soon as it passes `max` bytes.
pub(crate) async fn capped_body(
    mut response: reqwest::Response,
    provider: &str,
    max: usize,
) -> ProviderResult<Vec<u8>> {
    let too_long =
        || ProviderError::Invalid(format!("{provider}: the answer is longer than {max} bytes"));
    if response
        .content_length()
        .is_some_and(|length| length > max as u64)
    {
        return Err(too_long());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        let message = format!("{provider}: {}", describe(&error));
        if error.is_timeout() {
            ProviderError::Timeout(message)
        } else {
            ProviderError::Unreachable(message)
        }
    })? {
        if body.len() + chunk.len() > max {
            return Err(too_long());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Sends a request and reads at most `max` bytes of its body, cut on a
/// character boundary; also says whether the body went on. For text that
/// may be long, such as logs, where the newest part is still worth showing.
pub(crate) async fn text_upto(
    request: RequestBuilder,
    provider: &str,
    max: usize,
) -> ProviderResult<(String, bool)> {
    let (body, cut) = bytes_upto(request, provider, max).await?;
    Ok((String::from_utf8_lossy(&body).into_owned(), cut))
}

/// Sends a request and reads at most `max` bytes of its body, and whether
/// the body went on.
pub(crate) async fn bytes_upto(
    request: RequestBuilder,
    provider: &str,
    max: usize,
) -> ProviderResult<(Vec<u8>, bool)> {
    let mut response = request.send().await.map_err(|error| {
        let message = format!("{provider}: {}", describe(&error));
        if error.is_timeout() {
            ProviderError::Timeout(message)
        } else {
            ProviderError::Unreachable(message)
        }
    })?;
    let status = response.status();
    if !status.is_success() {
        return Err(status_error(provider, status.as_u16()));
    }
    let mut body = Vec::new();
    let mut cut = false;
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        let message = format!("{provider}: {}", describe(&error));
        if error.is_timeout() {
            ProviderError::Timeout(message)
        } else {
            ProviderError::Unreachable(message)
        }
    })? {
        let room = max.saturating_sub(body.len());
        if chunk.len() > room {
            body.extend_from_slice(&chunk[..room]);
            cut = true;
            break;
        }
        body.extend_from_slice(&chunk);
    }
    Ok((body, cut))
}

/// The error for an HTTP status that is not a success.
pub(crate) fn status_error(provider: &str, status: u16) -> ProviderError {
    let message = format!("{provider}: HTTP {status}");
    match status {
        401 | 403 => ProviderError::Unauthorized(message),
        404 | 410 => ProviderError::NotFound(message),
        405 | 501 => ProviderError::Unsupported(message),
        408 | 504 => ProviderError::Timeout(message),
        300..=399 => ProviderError::Invalid(format!(
            "{message}: a redirect to another host, port or scheme was not followed; give the service the address it redirects to"
        )),
        _ => ProviderError::Unreachable(message),
    }
}

/// A short reason, without the URL (which may carry credentials in its query).
pub(crate) fn describe(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "timed out".to_string()
    } else if error.is_connect() {
        "connection failed".to_string()
    } else if error.is_decode() {
        "response is not valid JSON".to_string()
    } else {
        "request failed".to_string()
    }
}

/// Reads a token from a file, on every request, so a rotated token is picked up.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the file cannot be read; the error says
/// what the file holds, never its path or its content.
pub async fn secret(path: &Path, what: &str) -> ProviderResult<String> {
    let raw = tokio::fs::read_to_string(path).await.map_err(|error| {
        // Never the path: this sentence reaches whoever reads the section,
        // members included. The service it belongs to says which file.
        ProviderError::Invalid(format!("cannot read the {what} file: {}", error.kind()))
    })?;
    Ok(raw.trim().to_string())
}

/// Adds `Authorization: Bearer` with the token read from `token_file`, when
/// one is configured.
pub(crate) async fn bearer(
    request: RequestBuilder,
    token_file: Option<&Path>,
    what: &str,
) -> ProviderResult<RequestBuilder> {
    match token_file {
        Some(path) => Ok(request.bearer_auth(secret(path, what).await?)),
        None => Ok(request),
    }
}

/// The container a response must have, or an error that says the response
/// is not what the API should answer. An API that changed, or an error page
/// served with status 200, must not read as "nothing there".
pub(crate) fn expect<'a>(
    value: Option<&'a Value>,
    provider: &str,
    what: &str,
) -> ProviderResult<&'a Vec<Value>> {
    value.and_then(Value::as_array).ok_or_else(|| {
        ProviderError::Invalid(format!("{provider}: unexpected response, no {what} list"))
    })
}

/// The URL of the `rel="next"` entry of a `Link` header (RFC 8288), the way
/// GitHub-style APIs page.
#[must_use]
pub fn next_link(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(reqwest::header::LINK)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .find_map(|entry| {
            let (target, params) = entry.split_once(';')?;
            let is_next = params.split(';').any(|param| {
                let param = param.trim().replace(' ', "");
                param == "rel=\"next\"" || param == "rel=next"
            });
            let target = target.trim();
            (is_next && target.starts_with('<') && target.ends_with('>'))
                .then(|| target[1..target.len() - 1].to_string())
        })
}

/// The address without a trailing `/`, to append paths to.
#[must_use]
pub fn base(url: &str) -> String {
    url.trim_end_matches('/').to_string()
}

/// The string at a JSON pointer, `None` when missing or not a string.
#[must_use]
pub fn text(value: &Value, pointer: &str) -> Option<String> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn an_unreadable_credential_file_is_named_by_what_it_holds_never_by_its_path() {
        let path = std::path::Path::new("/run/secrets/paapeos/nowhere-to-be-found");
        let error = secret(path, "smb password").await.unwrap_err();
        let message = error.to_string();
        assert!(message.contains("smb password"), "{message}");
        assert!(!message.contains("/run/secrets"), "{message}");
        assert!(!message.contains("nowhere"), "{message}");
    }

    #[test]
    fn statuses_map_to_typed_errors() {
        assert!(matches!(
            status_error("x", 401),
            ProviderError::Unauthorized(_)
        ));
        assert!(matches!(
            status_error("x", 403),
            ProviderError::Unauthorized(_)
        ));
        assert!(matches!(status_error("x", 404), ProviderError::NotFound(_)));
        assert!(matches!(status_error("x", 504), ProviderError::Timeout(_)));
        assert!(matches!(
            status_error("x", 501),
            ProviderError::Unsupported(_)
        ));
        assert!(matches!(status_error("x", 302), ProviderError::Invalid(_)));
        let error = status_error("gatus", 500);
        assert!(matches!(error, ProviderError::Unreachable(_)));
        assert_eq!(error.to_string(), "gatus: HTTP 500");
    }

    #[test]
    fn redirects_stay_on_the_same_scheme_host_and_port() {
        let url = |text: &str| Url::parse(text).unwrap();
        let from = url("http://media.homelab.example:32400/library");
        assert!(redirect_allowed(
            &from,
            &url("http://MEDIA.homelab.example:32400/web")
        ));
        // Another port of the same machine is another service: a token in
        // a header must not follow there.
        assert!(!redirect_allowed(
            &from,
            &url("http://media.homelab.example:8080/library")
        ));
        assert!(!redirect_allowed(
            &from,
            &url("https://media.homelab.example/library")
        ));
        assert!(!redirect_allowed(
            &from,
            &url("http://elsewhere.example.com:32400/")
        ));
        assert!(!redirect_allowed(
            &url("https://media.homelab.example/"),
            &url("http://media.homelab.example/")
        ));
        // A port written out is the same as the scheme's own.
        assert!(redirect_allowed(
            &url("https://git.example.org/a"),
            &url("https://git.example.org:443/b")
        ));
    }

    #[test]
    fn the_next_page_is_read_from_the_link_header() {
        let mut headers = HeaderMap::new();
        headers.insert(
            reqwest::header::LINK,
            "<https://hub.example.com/api/models?cursor=abc>; rel=\"next\", <https://hub.example.com/api/models>; rel=\"first\""
                .parse()
                .unwrap(),
        );
        assert_eq!(
            next_link(&headers).as_deref(),
            Some("https://hub.example.com/api/models?cursor=abc")
        );
        assert_eq!(next_link(&HeaderMap::new()), None);
    }

    #[test]
    fn a_missing_list_is_an_error_not_an_empty_list() {
        let body = serde_json::json!({ "error": "x" });
        assert!(matches!(
            expect(body.get("data"), "forgejo", "repository"),
            Err(ProviderError::Invalid(_))
        ));
        let body = serde_json::json!({ "data": [] });
        assert!(expect(body.get("data"), "forgejo", "repository")
            .unwrap()
            .is_empty());
    }
}
