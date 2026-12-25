//! The transport of the paapeOS app protocol, `paapeos-app/1` (ADR 14):
//! the [`AppClient`] port over HTTP.
//!
//! Every call is bounded:
//!
//! - a time limit for the whole call (`[http] timeout_seconds`) and for
//!   connecting;
//! - an answer of at most [`ANSWER_MAX_BYTES`], read in pieces and dropped
//!   the moment it grows past the limit, whatever `Content-Length` says;
//! - `application/json` only, but for a picture, whose type is not believed;
//! - a redirect is followed only to the same scheme, host and port, at
//!   most three times; any other comes back as an error;
//! - no cookies are kept, and the app's secret goes only to the address the
//!   operator installed it at.
//!
//! A file is sent as it comes, a piece at a time, within
//! [`FILE_TIME`]; one that ends before its end breaks the call, so an app
//! never takes a part for the whole.
//!
//! The answer's bytes are returned unread: the use cases parse them as
//! untrusted data.

use crate::http::HttpSettings;
use futures::{SinkExt as _, StreamExt as _};
use paapeos_core::apps::HealthCheck;
use paapeos_core::async_trait;
use paapeos_core::ports::{
    AppCall, AppClient, AppRequest, FileGoing, Pieces, ProviderError, ProviderResult,
};
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT, ACCEPT_LANGUAGE, AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE,
};
use reqwest::{redirect, Client, Response, StatusCode, Url};
use std::time::Duration;

/// The most bytes read of any answer of an app.
pub const ANSWER_MAX_BYTES: usize = 256 * 1024;
/// The longest a file may take to reach an app.
pub const FILE_TIME: Duration = Duration::from_secs(120);
/// Most redirects followed, all on the same origin.
const REDIRECTS_MAX: usize = 3;

/// Resolves an app's host name and refuses the addresses no app of the
/// homelab lives at: loopback, unspecified, link-local (cloud metadata
/// services among them), multicast and broadcast. A name whose DNS was
/// turned to point there (DNS rebinding) cannot reach the server's own
/// services that way. An address written in `[app_platform] allowed_hosts`
/// as an IP is not resolved, so an owner may still allow one on purpose.
struct AppResolver;

/// Whether no app may be reached at `ip` through a name.
fn refused_address(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_unspecified()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_broadcast()
        }
        std::net::IpAddr::V6(v6) => {
            let mapped = v6.to_ipv4_mapped();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xffc0) == 0xfe80
                || mapped.is_some_and(|v4| refused_address(std::net::IpAddr::V4(v4)))
        }
    }
}

impl reqwest::dns::Resolve for AppResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let found = tokio::net::lookup_host((host.as_str(), 0)).await?;
            let allowed: Vec<std::net::SocketAddr> = found
                .filter(|address| !refused_address(address.ip()))
                .collect();
            if allowed.is_empty() {
                return Err(
                    format!("{host} resolves only to addresses no app may be reached at").into(),
                );
            }
            Ok(Box::new(allowed.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// The app protocol over HTTP.
#[derive(Clone)]
pub struct HttpAppClient {
    client: Client,
    version: &'static str,
}

impl HttpAppClient {
    /// A client with the time limit and the extra certificate authorities
    /// of `[http]`, announcing the core's `version` to apps.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Invalid`] when a certificate file cannot be read or
    /// parsed, or the client cannot be built.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_providers::app_protocol::HttpAppClient;
    /// use paapeos_providers::http::HttpSettings;
    ///
    /// let client = HttpAppClient::new(&HttpSettings::default(), "0.10.0")?;
    /// # let _ = client;
    /// # Ok::<(), paapeos_core::ports::ProviderError>(())
    /// ```
    pub fn new(settings: &HttpSettings, version: &'static str) -> ProviderResult<HttpAppClient> {
        let policy = redirect::Policy::custom(|attempt| {
            if attempt.previous().len() > REDIRECTS_MAX {
                return attempt.error("too many redirects");
            }
            let same_origin = attempt
                .previous()
                .last()
                .is_some_and(|from| from.origin() == attempt.url().origin());
            if same_origin {
                attempt.follow()
            } else {
                attempt.stop()
            }
        });
        let timeout = Duration::from_secs(settings.timeout_seconds.max(1));
        // The same extra certificate authorities as every adapter: an app
        // on an internal CA is reached as a service on it is.
        let builder = crate::http::trust_extra_cas(Client::builder(), &settings.extra_ca_files)?;
        let client = builder
            .timeout(timeout)
            .connect_timeout(timeout)
            .redirect(policy)
            .dns_resolver(std::sync::Arc::new(AppResolver))
            .user_agent(concat!("paapeos/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| {
                ProviderError::Invalid(format!("cannot build the app client: {error}"))
            })?;
        Ok(HttpAppClient { client, version })
    }

    fn url(endpoint: &str, path: &str) -> ProviderResult<Url> {
        if !path.starts_with('/') || path.starts_with("//") {
            return Err(ProviderError::Invalid(format!("app: {path} is not a path")));
        }
        let url = Url::parse(&format!("{}{path}", endpoint.trim_end_matches('/')))
            .map_err(|error| ProviderError::Invalid(format!("app: {error}")))?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err(ProviderError::Invalid(
                "app: not an http or https address".into(),
            ));
        }
        Ok(url)
    }

    fn headers(&self, call: AppCall<'_>) -> ProviderResult<HeaderMap> {
        let value = |text: &str| {
            HeaderValue::from_str(text)
                .map_err(|_| ProviderError::Invalid("app: a header value is not valid".into()))
        };
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(ACCEPT_LANGUAGE, value(call.lang)?);
        headers.insert("x-paapeos-version", value(self.version)?);
        headers.insert("x-paapeos-request", value(call.request_id)?);
        if let Some(secret) = call.secret {
            let mut bearer = value(&format!("Bearer {secret}"))?;
            bearer.set_sensitive(true);
            headers.insert(AUTHORIZATION, bearer);
        }
        if let Some(actor) = call.actor {
            // A name that is not a valid header value is not sent: it is
            // for the app's own records only.
            if let Ok(name) = HeaderValue::from_str(&actor.name) {
                headers.insert("x-paapeos-actor", name);
            }
            let role = serde_json::to_value(actor.role)
                .ok()
                .and_then(|role| role.as_str().map(str::to_string))
                .unwrap_or_default();
            headers.insert("x-paapeos-role", value(&role)?);
        }
        if let Some(person) = call.person {
            if let Ok(mut person) = HeaderValue::from_str(person) {
                person.set_sensitive(true);
                headers.insert("x-paapeos-person", person);
            }
        }
        Ok(headers)
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> ProviderResult<Vec<u8>> {
        read(request.send().await.map_err(transport)?).await
    }
}

fn transport(error: reqwest::Error) -> ProviderError {
    if error.is_timeout() {
        ProviderError::Timeout("app: timed out".into())
    } else if error.is_redirect() {
        ProviderError::Invalid("app: too many redirects".into())
    } else {
        ProviderError::Unreachable("app: could not be reached".into())
    }
}

/// `pieces` as the body of a request, and what fills it. The body fails when
/// the filling stops before the last piece, whatever stopped it.
fn body_of(
    pieces: &mut dyn Pieces,
) -> (
    reqwest::Body,
    impl std::future::Future<Output = ProviderResult<()>> + Send + '_,
) {
    let (mut sender, receiver) = futures::channel::mpsc::channel::<Option<Vec<u8>>>(0);
    let body = futures::stream::unfold(Some(receiver), |receiver| async move {
        let mut receiver = receiver?;
        match receiver.next().await {
            Some(Some(piece)) => Some((Ok(piece), Some(receiver))),
            Some(None) => None,
            None => Some((Err(std::io::Error::other("the file was cut")), None)),
        }
    });
    let filling = async move {
        loop {
            let piece = pieces.next().await?;
            let last = piece.is_none();
            // An app that reads no more has answered already.
            if sender.send(piece).await.is_err() || last {
                return Ok(());
            }
        }
    };
    (reqwest::Body::wrap_stream(body), filling)
}

/// The body of a `2xx` JSON answer, at most [`ANSWER_MAX_BYTES`].
async fn read(response: Response) -> ProviderResult<Vec<u8>> {
    let response = good(response)?;
    let json = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"));
    if !json {
        return Err(ProviderError::Invalid(
            "app: the answer is not application/json".into(),
        ));
    }
    bytes_of(response, ANSWER_MAX_BYTES).await
}

/// The answer, when its status is `2xx`.
fn good(response: Response) -> ProviderResult<Response> {
    let status = response.status();
    if status.is_redirection() {
        return Err(ProviderError::Invalid(format!(
            "app: HTTP {} redirects to another place, which is not followed",
            status.as_u16()
        )));
    }
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            return Err(ProviderError::Unauthorized(format!(
                "app: HTTP {}: the app refused the secret",
                status.as_u16()
            )))
        }
        StatusCode::NOT_FOUND => return Err(ProviderError::NotFound("app: HTTP 404".into())),
        status if !status.is_success() => {
            return Err(ProviderError::Invalid(format!(
                "app: HTTP {}",
                status.as_u16()
            )))
        }
        _ => {}
    }
    Ok(response)
}

/// The body of an answer, at most `most` bytes, whatever its length says.
async fn bytes_of(mut response: Response, most: usize) -> ProviderResult<Vec<u8>> {
    let too_large =
        || ProviderError::Invalid(format!("app: the answer is larger than {most} bytes"));
    if response
        .content_length()
        .is_some_and(|length| length > most as u64)
    {
        return Err(too_large());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        if body.len() + chunk.len() > most {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Percent-encodes everything but unreserved characters.
fn encode(text: &str) -> String {
    const RESERVED: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');
    utf8_percent_encode(text, RESERVED).to_string()
}

/// The protocol's route of a request, and its JSON body when it has one.
fn route<'a>(request: AppRequest<'a>) -> (String, Option<&'a [u8]>) {
    match request {
        AppRequest::Manifest => ("/.well-known/paapeos/manifest".to_string(), None),
        AppRequest::Screen { screen, item } => {
            let mut path = format!("/paapeos/v1/screens/{}", encode(screen));
            if let Some(item) = item {
                path.push_str(&format!("?item={}", encode(item)));
            }
            (path, None)
        }
        AppRequest::Action { action, body } => (
            format!("/paapeos/v1/actions/{}", encode(action)),
            Some(body),
        ),
        AppRequest::Events { after } => {
            (format!("/paapeos/v1/events?after={}", encode(after)), None)
        }
        AppRequest::Search { query, limit } => (
            format!("/paapeos/v1/search?q={}&limit={limit}", encode(query)),
            None,
        ),
    }
}

#[async_trait]
impl AppClient for HttpAppClient {
    async fn ask(&self, call: AppCall<'_>, request: AppRequest<'_>) -> ProviderResult<Vec<u8>> {
        let (path, body) = route(request);
        let url = HttpAppClient::url(call.endpoint, &path)?;
        let headers = self.headers(call)?;
        let request = match body {
            None => self.client.get(url).headers(headers),
            Some(body) => self
                .client
                .post(url)
                .headers(headers)
                .header(CONTENT_TYPE, "application/json")
                .body(body.to_vec()),
        };
        self.send(request).await
    }

    async fn send_file(
        &self,
        call: AppCall<'_>,
        file: FileGoing<'_>,
        pieces: &mut dyn Pieces,
    ) -> ProviderResult<Vec<u8>> {
        let path = format!(
            "/paapeos/v1/files/{}/{}",
            encode(file.action),
            encode(file.param)
        );
        let (body, filling) = body_of(pieces);
        let mut request = self
            .client
            .post(HttpAppClient::url(call.endpoint, &path)?)
            .timeout(FILE_TIME)
            .headers(self.headers(call)?)
            .header(CONTENT_TYPE, file.content_type)
            .body(body);
        if let Some(length) = file.length {
            request = request.header(CONTENT_LENGTH, length);
        }
        let sending = self.send(request);
        tokio::pin!(sending, filling);
        tokio::select! {
            biased;
            filled = &mut filling => {
                filled?;
                sending.await
            }
            // It answered before the last piece: that is the answer.
            answer = &mut sending => answer,
        }
    }

    async fn picture(&self, call: AppCall<'_>, id: &str, most: usize) -> ProviderResult<Vec<u8>> {
        let path = format!("/paapeos/v1/pictures/{}", encode(id));
        let mut headers = self.headers(call)?;
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("image/jpeg, image/png, image/webp"),
        );
        let request = self
            .client
            .get(HttpAppClient::url(call.endpoint, &path)?)
            .headers(headers);
        let response = request.send().await.map_err(transport)?;
        bytes_of(good(response)?, most).await
    }

    async fn is_up(&self, address: &str, check: &HealthCheck) -> ProviderResult<bool> {
        let url =
            Url::parse(address).map_err(|error| ProviderError::Invalid(format!("app: {error}")))?;
        let timeout = Duration::from_secs(u64::from(check.timeout()));
        let Ok(response) = self.client.get(url).timeout(timeout).send().await else {
            return Ok(false);
        };
        let status = response.status().as_u16();
        Ok(if check.expect_status.is_empty() {
            response.status().is_success()
        } else {
            check.expect_status.contains(&status)
        })
    }
}

#[cfg(test)]
mod tests;
