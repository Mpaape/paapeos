//! The shell is drawn from a local origin of the program
//! (`paapeos://localhost`, `http://paapeos.localhost` on Windows), never
//! from the server directly: every request the page makes there is
//! forwarded to the server by [`Proxy`], which adds the device's
//! credential and trusts the configured certificate authority (ADR 42).
//!
//! The webview never holds the credential, and never gets a cookie: only
//! the headers a page needs go out, cookies and strict transport rules do
//! not come back, and a redirect to the server is turned back into the
//! local origin.

use paapeos_client::Url;
use reqwest::header::{HeaderName, HeaderValue, AUTHORIZATION};
use std::sync::RwLock;
use std::time::Duration;

/// The scheme of the local origin, where the system's webview lets a
/// program answer requests itself.
pub const SCHEME: &str = "paapeos";

/// The id of the shell's web view: the only one whose requests the
/// program forwards.
pub const SHELL_WEBVIEW: &str = "shell";

/// Why a request to the local origin was not forwarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// It came from another web view than the shell's (a service's window).
    NotTheShell,
    /// It is not addressed to the local origin itself (on Windows the
    /// engine hands the program every `http://paapeos.*` host).
    NotTheLocalOrigin,
    /// Its `Origin` or `Referer` is not the local origin.
    ForeignOrigin,
    /// A request that may change something (not `GET` or `HEAD`) without
    /// an `Origin` naming the local origin.
    NoOrigin,
}

/// Whether a request to the local origin may be forwarded with the
/// device's credential: only from the shell's own web view, only when it is
/// addressed to the local origin exactly (`address` is the request's full
/// address), only when neither its `Origin` nor its `Referer`, when
/// present, names another origin, and, for any method but `GET` and
/// `HEAD`, only with an `Origin` that names the local origin.
///
/// # Errors
///
/// The [`Refusal`]; the program answers it with `403`.
///
/// # Examples
///
/// ```
/// use paapeos_client::Url;
/// use paapeos_desktop::proxy::{admit, Refusal, SHELL_WEBVIEW};
///
/// let local = Url::parse("http://paapeos.localhost/")?;
/// let page = [("Origin".to_string(), "http://paapeos.localhost".to_string())];
/// let here = "http://paapeos.localhost/api/v1/prefs";
/// assert_eq!(admit(SHELL_WEBVIEW, "POST", here, &page, &local), Ok(()));
/// assert_eq!(admit(SHELL_WEBVIEW, "POST", here, &[], &local), Err(Refusal::NoOrigin));
/// let elsewhere = "http://paapeos.example.org/api/v1/prefs";
/// assert_eq!(
///     admit(SHELL_WEBVIEW, "GET", elsewhere, &[], &local),
///     Err(Refusal::NotTheLocalOrigin),
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn admit(
    webview: &str,
    method: &str,
    address: &str,
    headers: &[(String, String)],
    local: &Url,
) -> Result<(), Refusal> {
    if webview != SHELL_WEBVIEW {
        return Err(Refusal::NotTheShell);
    }
    if !Url::parse(address.trim()).is_ok_and(|url| addressed_to_local(&url, local)) {
        return Err(Refusal::NotTheLocalOrigin);
    }
    let mut origin = false;
    for (name, value) in headers {
        let name = name.to_ascii_lowercase();
        if name != "origin" && name != "referer" {
            continue;
        }
        if !Url::parse(value.trim()).is_ok_and(|url| same_origin(&url, local)) {
            return Err(Refusal::ForeignOrigin);
        }
        origin |= name == "origin";
    }
    let reads = method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD");
    if !reads && !origin {
        return Err(Refusal::NoOrigin);
    }
    Ok(())
}

/// The Windows custom-protocol handler receives the original scheme and
/// authority, with the browser's HTTP prefix removed by wry. Its headers
/// still identify the browser's actual HTTP origin.
fn addressed_to_local(address: &Url, local: &Url) -> bool {
    if !address.username().is_empty() || address.password().is_some() {
        return false;
    }
    same_origin(address, local)
        || (local.as_str() == "http://paapeos.localhost/"
            && address.scheme() == SCHEME
            && address
                .host_str()
                .is_some_and(|host| host.eq_ignore_ascii_case("localhost"))
            && address.port().is_none())
}
/// Same scheme, host (as the engine compares it, case aside) and port.
fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str().map(str::to_ascii_lowercase) == b.host_str().map(str::to_ascii_lowercase)
        && a.port_or_known_default() == b.port_or_known_default()
}

/// The headers of a page's request that are forwarded to the server.
const FORWARDED: [&str; 3] = ["accept", "content-type", "accept-language"];

/// The headers of the server's answer that never reach the webview.
/// The largest body forwarded either way, by default: far above any page,
/// script, image or answer of the shell, and a bound on what a page or the
/// server can make the program hold in memory.
pub const DEFAULT_LIMIT: usize = 64 * 1024 * 1024;

const DROPPED: [&str; 8] = [
    "set-cookie",
    "set-cookie2",
    "strict-transport-security",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "alt-svc",
];

/// The local origin the shell is drawn from: `paapeos://localhost/`, or
/// `http://paapeos.localhost/` on Windows, where `WebView2` serves a custom
/// scheme so.
#[must_use]
pub fn local_origin() -> Url {
    let origin = if cfg!(windows) {
        "http://paapeos.localhost/"
    } else {
        "paapeos://localhost/"
    };
    Url::parse(origin).unwrap_or_else(|_| unreachable!("a fixed, valid address"))
}

/// The server's address for `path`, the path and query a page asked the
/// local origin for. `None` for a path that does not start with one `/`,
/// or that would leave the server's own path.
///
/// # Examples
///
/// ```
/// use paapeos_client::Url;
/// use paapeos_desktop::proxy::target;
///
/// let server = Url::parse("https://paapeos.homelab.example/")?;
/// assert_eq!(
///     target(&server, "/shell").map(String::from).as_deref(),
///     Some("https://paapeos.homelab.example/shell"),
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn target(server: &Url, path: &str) -> Option<Url> {
    let rest = path.strip_prefix('/')?;
    if rest.starts_with('/') || rest.starts_with('\\') {
        return None;
    }
    let lowered = rest.to_ascii_lowercase();
    if lowered
        .split(['/', '?', '#'])
        .any(|segment| matches!(segment, ".." | "%2e%2e" | ".%2e" | "%2e."))
    {
        return None;
    }
    let base = server.as_str();
    let joined = Url::parse(&format!("{base}{rest}")).ok()?;
    let same = joined.scheme() == server.scheme()
        && joined.host_str() == server.host_str()
        && joined.port_or_known_default() == server.port_or_known_default()
        && joined.path().starts_with(server.path());
    same.then_some(joined)
}

/// The headers of a page's request to forward, by lower-case name: only
/// what a page needs, never a cookie, an authorisation, an origin or a
/// referrer.
#[must_use]
pub fn request_headers(headers: &[(String, String)]) -> Vec<(String, String)> {
    headers
        .iter()
        .filter_map(|(name, value)| {
            let name = name.to_ascii_lowercase();
            FORWARDED
                .contains(&name.as_str())
                .then(|| (name, value.clone()))
        })
        .collect()
}

/// The headers of the server's answer to give the webview, by lower-case
/// name: no cookie, no transport rule, and a `Location` on the server
/// turned into the local origin.
#[must_use]
pub fn response_headers(
    headers: &[(String, String)],
    server: &Url,
    local: &Url,
) -> Vec<(String, String)> {
    headers
        .iter()
        .filter_map(|(name, value)| {
            let name = name.to_ascii_lowercase();
            if DROPPED.contains(&name.as_str()) {
                return None;
            }
            if name == "location" {
                return Some((name, local_location(value, server, local)));
            }
            Some((name, value.clone()))
        })
        .collect()
}

fn local_location(value: &str, server: &Url, local: &Url) -> String {
    let Ok(resolved) = server.join(value) else {
        return value.to_string();
    };
    let on_server = resolved.scheme() == server.scheme()
        && resolved.host_str() == server.host_str()
        && resolved.port_or_known_default() == server.port_or_known_default()
        && resolved.path().starts_with(server.path());
    if !on_server {
        return value.to_string();
    }
    let rest = &resolved.path()[server.path().len()..];
    let mut mapped = format!("{}{rest}", local.as_str());
    if let Some(query) = resolved.query() {
        mapped.push('?');
        mapped.push_str(query);
    }
    mapped
}

/// A request the page made to the local origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    /// `GET`, `POST`, …
    pub method: String,
    /// The path and query, such as `/api/v1/sections`.
    pub path: String,
    /// The page's headers, as sent.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
}

impl Incoming {
    /// The request a web view handed the program: its method, the path and
    /// query of its address, its headers, and its body.
    #[must_use]
    pub fn from_http(request: http::Request<Vec<u8>>) -> Incoming {
        let path = request
            .uri()
            .path_and_query()
            .map_or("/", http::uri::PathAndQuery::as_str)
            .to_string();
        let headers = request
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|value| (name.as_str().to_string(), value.to_string()))
            })
            .collect();
        Incoming {
            method: request.method().as_str().to_string(),
            path,
            headers,
            body: request.into_body(),
        }
    }
}

/// The answer to give the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The HTTP status.
    pub status: u16,
    /// The headers, by lower-case name.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
    /// The server refused the device's credential (`401` with one sent):
    /// it was revoked or has expired.
    pub revoked: bool,
}

impl Answer {
    fn plain(status: u16, text: &str) -> Answer {
        Answer {
            status,
            headers: vec![("content-type".into(), "text/plain; charset=utf-8".into())],
            body: text.as_bytes().to_vec(),
            revoked: false,
        }
    }
}

/// Forwards the page's requests to the server.
pub struct Proxy {
    http: reqwest::Client,
    server: Url,
    local: Url,
    credential: RwLock<Option<String>>,
    ca_pem: Option<Vec<u8>>,
    timeout: Duration,
    limit: usize,
}

impl std::fmt::Debug for Proxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Proxy")
            .field("server", &self.server.as_str())
            .field("local", &self.local.as_str())
            .finish_non_exhaustive()
    }
}

impl Proxy {
    /// A proxy to `server`, answering for `local`, trusting the
    /// certificate authorities in `ca_pem` too.
    ///
    /// # Errors
    ///
    /// A sentence when the bundle holds no valid certificate or the HTTP
    /// stack cannot start.
    pub fn new(
        server: Url,
        local: Url,
        ca_pem: Option<Vec<u8>>,
        timeout: Duration,
    ) -> Result<Proxy, String> {
        let http = build(ca_pem.as_deref(), timeout, true)?;
        Ok(Proxy {
            http,
            server,
            local,
            credential: RwLock::new(None),
            ca_pem,
            timeout,
            limit: DEFAULT_LIMIT,
        })
    }

    /// This proxy, forwarding bodies of at most `limit` bytes either way.
    #[must_use]
    pub fn with_limit(mut self, limit: usize) -> Proxy {
        self.limit = limit;
        self
    }

    /// This proxy, connecting directly even when `HTTPS_PROXY` and the like
    /// are set.
    #[must_use]
    pub fn without_system_proxy(mut self) -> Proxy {
        if let Ok(http) = build(self.ca_pem.as_deref(), self.timeout, false) {
            self.http = http;
        }
        self
    }

    /// The credential sent from now on; `None` sends none.
    pub fn set_credential(&self, credential: Option<String>) {
        let mut slot = self
            .credential
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *slot = credential.filter(|c| !c.trim().is_empty());
    }

    fn credential(&self) -> Option<String> {
        self.credential
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Forwards one request and returns the answer for the page. A server
    /// that cannot be reached is a `502` that says so.
    pub async fn forward(&self, incoming: Incoming) -> Answer {
        if incoming.body.len() > self.limit {
            return Answer::plain(413, "this request is larger than the program forwards");
        }
        let Some(url) = target(&self.server, &incoming.path) else {
            return Answer::plain(404, "not an address of this server");
        };
        let Ok(method) = reqwest::Method::from_bytes(incoming.method.as_bytes()) else {
            return Answer::plain(405, "not a method this program forwards");
        };
        let mut request = self.http.request(method, url);
        for (name, value) in request_headers(&incoming.headers) {
            if let (Ok(name), Ok(value)) = (
                HeaderName::from_bytes(name.as_bytes()),
                HeaderValue::from_str(&value),
            ) {
                request = request.header(name, value);
            }
        }
        let credential = self.credential();
        if let Some(credential) = &credential {
            if let Ok(mut value) = HeaderValue::from_str(&format!("Bearer {credential}")) {
                value.set_sensitive(true);
                request = request.header(AUTHORIZATION, value);
            }
        }
        if !incoming.body.is_empty() {
            request = request.body(incoming.body);
        }
        let response = match request.send().await {
            Ok(response) => response,
            Err(error) => {
                return Answer::plain(
                    502,
                    &format!(
                        "paapeOS cannot reach {}: {}",
                        crate::links::shown(&self.server),
                        error.without_url()
                    ),
                )
            }
        };
        let status = response.status().as_u16();
        let headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|value| (name.as_str().to_string(), value.to_string()))
            })
            .collect();
        let too_large = || {
            Answer::plain(
                502,
                "the server's answer is larger than the program forwards",
            )
        };
        if response
            .content_length()
            .is_some_and(|length| length > self.limit as u64)
        {
            return too_large();
        }
        let mut response = response;
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    if body.len() + chunk.len() > self.limit {
                        return too_large();
                    }
                    body.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(error) => {
                    return Answer::plain(
                        502,
                        &format!("the server's answer was cut: {}", error.without_url()),
                    )
                }
            }
        }
        Answer {
            status,
            headers: response_headers(&headers, &self.server, &self.local),
            body,
            revoked: status == 401 && credential.is_some(),
        }
    }
}

fn build(
    ca_pem: Option<&[u8]>,
    timeout: Duration,
    system_proxy: bool,
) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("paapeos-desktop/", env!("CARGO_PKG_VERSION")));
    if !system_proxy {
        builder = builder.no_proxy();
    }
    if let Some(pem) = ca_pem {
        let certificates = reqwest::Certificate::from_pem_bundle(pem)
            .map_err(|error| format!("invalid certificate authority: {error}"))?;
        if certificates.is_empty() {
            return Err("the certificate authority file holds no certificate".into());
        }
        for certificate in certificates {
            builder = builder.add_root_certificate(certificate);
        }
    }
    builder
        .build()
        .map_err(|error| format!("cannot start HTTP: {error}"))
}

#[cfg(test)]
mod tests;
