//! The two channels that speak HTTP: an ntfy-style push server and a
//! generic webhook signed with HMAC-SHA256.
//!
//! Both build their own client: no redirect is followed, the environment's
//! proxy settings are ignored, names are resolved through the address
//! guard (see the `guard` module), and at most 64 KiB of an answer is read.
//! [`prepare`](Channel::prepare) builds the request; the hand-over is the
//! request itself. An answer that never came after the request went out
//! (a timeout that is not a connection timeout) may mean the other end
//! took it, so it is [`Reason::Interrupted`].

use super::guard::{GuardedResolver, TargetRules};
use super::{roots, Secret};
use crate::http::HttpSettings;
use paapeos_core::async_trait;
use paapeos_core::comms::{validate_topic, AddressKind, Envelope, Outcome, Priority, Reason};
use paapeos_core::model::time;
use paapeos_core::ports::{Channel, PreparedDelivery};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER};
use reqwest::{redirect, Client, StatusCode, Url};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// The most bytes read of an answer.
const ANSWER_MAX: usize = 64 * 1024;
/// The header a webhook's signature is sent in.
pub const SIGNATURE_HEADER: &str = "X-Paapeos-Signature";

fn ten() -> u64 {
    10
}

/// HMAC-SHA256 of `data` with `key` (RFC 2104).
///
/// # Examples
///
/// ```
/// use paapeos_providers::comms::hmac_sha256;
///
/// // RFC 4231, test case 2.
/// let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
/// assert_eq!(
///     mac.iter().map(|b| format!("{b:02x}")).collect::<String>(),
///     "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
/// );
/// ```
#[must_use]
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| -> [u8; BLOCK] { block.map(|k| k ^ byte) };
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(data)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A client for one channel: the guard's resolver, no redirects, no proxy.
fn client(
    rules: TargetRules,
    timeout: Duration,
    http: &HttpSettings,
    ca_file: Option<&std::path::Path>,
) -> Result<Client, String> {
    // Checked here so a broken CA file is found by `paaped --check`.
    roots(http, ca_file)?;
    // Let the connection give up a little before the whole request does,
    // so a connection that never opens is reported as unreachable (nothing
    // went) instead of a request that timed out after it was sent. Some
    // systems take seconds to refuse a closed port, longer than a short
    // per-channel timeout.
    let connect = timeout.saturating_sub(Duration::from_millis(100));
    let mut builder = Client::builder()
        .timeout(timeout)
        .connect_timeout(connect)
        .redirect(redirect::Policy::none())
        .no_proxy()
        .dns_resolver(Arc::new(GuardedResolver(rules)))
        .user_agent(concat!("paapeos/", env!("CARGO_PKG_VERSION")));
    for path in http
        .extra_ca_files
        .iter()
        .map(|p| p.as_path())
        .chain(ca_file)
    {
        let pem = std::fs::read(path)
            .map_err(|error| format!("cannot read CA file {}: {error}", path.display()))?;
        for certificate in reqwest::Certificate::from_pem_bundle(&pem)
            .map_err(|error| format!("invalid CA file {}: {error}", path.display()))?
        {
            builder = builder.add_root_certificate(certificate);
        }
    }
    builder.build().map_err(|error| error.to_string())
}

fn url(name: &str, text: &str, rules: TargetRules) -> Result<Url, String> {
    let url = Url::parse(text).map_err(|error| format!("[comms.channels.{name}] url: {error}"))?;
    rules
        .check_url(&url)
        .map_err(|error| format!("[comms.channels.{name}] url: {error}"))?;
    Ok(url)
}

/// The URL for people: its scheme, host and port only. The path, query
/// and fragment are hidden, since many services carry their credential
/// in them (`/services/<id>/<token>`, `?token=`); `/…` says there was a
/// path.
fn shown(url: &Url) -> String {
    let origin = url.origin().ascii_serialization();
    if url.path() == "/" && url.query().is_none() && url.fragment().is_none() {
        format!("{origin}/")
    } else {
        format!("{origin}/…")
    }
}

/// A request ready to go.
struct ReadyRequest {
    request: reqwest::RequestBuilder,
}

/// Reads at most [`ANSWER_MAX`] bytes of an answer, as text.
async fn bounded(mut response: reqwest::Response) -> String {
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        let room = ANSWER_MAX.saturating_sub(body.len());
        body.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if body.len() >= ANSWER_MAX {
            break;
        }
    }
    String::from_utf8_lossy(&body).into_owned()
}

fn retry_after(headers: &HeaderMap) -> Option<u64> {
    headers
        .get(RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(|seconds| seconds.min(86_400))
}

/// What an answer's status means.
fn judge(status: StatusCode, headers: &HeaderMap, body: &str) -> Outcome {
    let detail = format!("HTTP {}: {}", status.as_u16(), body.trim());
    if status.is_success() {
        return Outcome::delivered(format!("HTTP {}", status.as_u16()));
    }
    if status.is_redirection() {
        return Outcome::failed(
            Reason::Policy,
            format!("{detail} (redirects are not followed)"),
        );
    }
    match status.as_u16() {
        429 | 503 => Outcome::Deferred {
            reason: Reason::Throttled,
            detail: Outcome::deferred(Reason::Throttled, detail)
                .detail()
                .to_string(),
            retry_after: retry_after(headers),
        },
        401 | 403 => Outcome::failed(Reason::Auth, detail),
        408 | 500..=599 => Outcome::deferred(Reason::Rejected, detail),
        _ => Outcome::failed(Reason::Rejected, detail),
    }
}

#[async_trait]
impl PreparedDelivery for ReadyRequest {
    async fn commit(self: Box<Self>) -> Outcome {
        match self.request.send().await {
            Ok(response) => {
                let status = response.status();
                let headers = response.headers().clone();
                let body = bounded(response).await;
                judge(status, &headers, &body)
            }
            Err(error) if error.is_connect() => Outcome::deferred(
                Reason::Unreachable,
                format!("cannot connect: {}", error_chain(&error)),
            ),
            Err(error) if error.is_timeout() => Outcome::deferred(
                Reason::Interrupted,
                "no answer in time; the other end may have taken it",
            ),
            Err(error) => Outcome::deferred(
                Reason::Interrupted,
                format!(
                    "the request broke off ({}); the other end may have taken it",
                    error_chain(&error)
                ),
            ),
        }
    }
}

/// An error with its causes, without the URL (which may carry a token in
/// its query).
fn error_chain(error: &reqwest::Error) -> String {
    let mut text = error.without_url_ref().to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

trait WithoutUrl {
    fn without_url_ref(&self) -> String;
}

impl WithoutUrl for reqwest::Error {
    fn without_url_ref(&self) -> String {
        let mut text = self.to_string();
        if let Some(url) = self.url() {
            text = text.replace(url.as_str(), &shown(url));
        }
        text
    }
}

// --------------------------------------------------------------------- push

/// `[comms.channels.<name>]` with `adapter = "push"`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PushOptions {
    url: String,
    topic: Option<String>,
    token_file: Option<PathBuf>,
    #[serde(default = "ten")]
    timeout_seconds: u64,
    #[serde(default)]
    allow_private: bool,
    #[serde(default)]
    allow_http: bool,
    ca_file: Option<PathBuf>,
}

/// Push to phones through an ntfy-style server: one JSON `POST` to the
/// server's root with the topic, title, message and priority.
pub struct PushChannel {
    url: Url,
    topic: Option<String>,
    token: Option<Secret>,
    client: Client,
}

impl std::fmt::Debug for PushChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushChannel")
            .field("url", &shown(&self.url))
            .field("topic", &self.topic)
            .finish_non_exhaustive()
    }
}

impl PushChannel {
    pub(crate) fn new(
        name: &str,
        options: PushOptions,
        http: &HttpSettings,
    ) -> Result<PushChannel, String> {
        let rules = TargetRules {
            allow_private: options.allow_private,
            allow_http: options.allow_http,
        };
        let url = url(name, &options.url, rules)?;
        if let Some(topic) = &options.topic {
            validate_topic(topic)
                .map_err(|error| format!("[comms.channels.{name}] topic: {error}"))?;
        }
        let token = options
            .token_file
            .as_deref()
            .map(Secret::from_file)
            .transpose()
            .map_err(|error| format!("[comms.channels.{name}] token_file: {error}"))?;
        if options.timeout_seconds == 0 || options.timeout_seconds > 300 {
            return Err(format!(
                "[comms.channels.{name}] timeout_seconds must be between 1 and 300"
            ));
        }
        let client = client(
            rules,
            Duration::from_secs(options.timeout_seconds),
            http,
            options.ca_file.as_deref(),
        )
        .map_err(|error| format!("[comms.channels.{name}]: {error}"))?;
        Ok(PushChannel {
            url,
            topic: options.topic,
            token,
            client,
        })
    }
}

fn push_priority(priority: Priority) -> u8 {
    match priority {
        Priority::Low => 2,
        Priority::Normal => 3,
        Priority::High => 4,
        Priority::Urgent => 5,
    }
}

#[async_trait]
impl Channel for PushChannel {
    fn adapter(&self) -> &'static str {
        "push"
    }

    fn address_kind(&self) -> AddressKind {
        AddressKind::Topic
    }

    fn default_address(&self) -> Option<String> {
        self.topic.clone()
    }

    fn target(&self) -> String {
        format!("push {}", shown(&self.url))
    }

    async fn prepare(&self, envelope: &Envelope) -> Result<Box<dyn PreparedDelivery>, Outcome> {
        validate_topic(&envelope.address)
            .map_err(|error| Outcome::failed(Reason::Policy, error))?;
        let message = &envelope.message;
        let body = json!({
            "topic": envelope.address,
            "title": message.subject,
            "message": message.text,
            "priority": push_priority(message.priority),
            "tags": [message.kind.slug()],
        });
        let mut request = self
            .client
            .post(self.url.clone())
            .header(CONTENT_TYPE, "application/json")
            .header("X-Paapeos-Delivery", envelope.delivery.to_string())
            .body(body.to_string());
        if let Some(token) = &self.token {
            let mut value = HeaderValue::from_str(&format!("Bearer {}", token.expose()))
                .map_err(|_| Outcome::failed(Reason::Invalid, "the token is not a header value"))?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        Ok(Box::new(ReadyRequest { request }))
    }
}

// ------------------------------------------------------------------ webhook

/// `[comms.channels.<name>]` with `adapter = "webhook"`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WebhookOptions {
    url: String,
    secret_file: PathBuf,
    #[serde(default = "ten")]
    timeout_seconds: u64,
    #[serde(default)]
    allow_private: bool,
    #[serde(default)]
    allow_http: bool,
    ca_file: Option<PathBuf>,
}

/// A JSON `POST` to one URL, signed: `X-Paapeos-Signature: v1=<hex>` is
/// HMAC-SHA256, keyed with the secret file, of the timestamp
/// (`X-Paapeos-Timestamp`), a dot and the body. `X-Paapeos-Delivery` and
/// `Idempotency-Key` are the same for every attempt of a delivery, so the
/// receiver can drop a copy.
pub struct WebhookChannel {
    url: Url,
    secret: Secret,
    client: Client,
}

impl std::fmt::Debug for WebhookChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookChannel")
            .field("url", &shown(&self.url))
            .finish_non_exhaustive()
    }
}

impl WebhookChannel {
    pub(crate) fn new(
        name: &str,
        options: WebhookOptions,
        http: &HttpSettings,
    ) -> Result<WebhookChannel, String> {
        let rules = TargetRules {
            allow_private: options.allow_private,
            allow_http: options.allow_http,
        };
        let url = url(name, &options.url, rules)?;
        let secret = Secret::from_file(&options.secret_file)
            .map_err(|error| format!("[comms.channels.{name}] secret_file: {error}"))?;
        if secret.expose().len() < 16 {
            return Err(format!(
                "[comms.channels.{name}] secret_file: the secret must be at least 16 characters"
            ));
        }
        if options.timeout_seconds == 0 || options.timeout_seconds > 300 {
            return Err(format!(
                "[comms.channels.{name}] timeout_seconds must be between 1 and 300"
            ));
        }
        let client = client(
            rules,
            Duration::from_secs(options.timeout_seconds),
            http,
            options.ca_file.as_deref(),
        )
        .map_err(|error| format!("[comms.channels.{name}]: {error}"))?;
        Ok(WebhookChannel {
            url,
            secret,
            client,
        })
    }

    /// The signature of `body` sent at `timestamp`: `v1=<hex>`.
    #[must_use]
    pub fn sign(&self, timestamp: u64, body: &str) -> String {
        signature(self.secret.expose(), timestamp, body)
    }
}

fn signature(secret: &str, timestamp: u64, body: &str) -> String {
    let signed = format!("{timestamp}.{body}");
    format!(
        "v1={}",
        hex(&hmac_sha256(secret.as_bytes(), signed.as_bytes()))
    )
}

#[async_trait]
impl Channel for WebhookChannel {
    fn adapter(&self) -> &'static str {
        "webhook"
    }

    fn address_kind(&self) -> AddressKind {
        AddressKind::Fixed
    }

    fn target(&self) -> String {
        format!("webhook {}", shown(&self.url))
    }

    async fn prepare(&self, envelope: &Envelope) -> Result<Box<dyn PreparedDelivery>, Outcome> {
        let message = &envelope.message;
        let body = json!({
            "delivery": envelope.delivery,
            "message": envelope.message_id,
            "attempt": envelope.attempt,
            "kind": message.kind,
            "priority": message.priority,
            "recipient": envelope.address,
            "subject": message.subject,
            "text": message.text,
            "html": message.html,
            "source": envelope.source,
            "created_at": time::rfc3339(envelope.created_at),
        })
        .to_string();
        let timestamp = time::now_unix();
        let request = self
            .client
            .post(self.url.clone())
            .header(CONTENT_TYPE, "application/json")
            .header("X-Paapeos-Delivery", envelope.delivery.to_string())
            .header("Idempotency-Key", format!("paapeos-{}", envelope.delivery))
            .header("X-Paapeos-Timestamp", timestamp.to_string())
            .header(SIGNATURE_HEADER, self.sign(timestamp, &body))
            .body(body);
        Ok(Box::new(ReadyRequest { request }))
    }
}

#[cfg(test)]
mod tests;
