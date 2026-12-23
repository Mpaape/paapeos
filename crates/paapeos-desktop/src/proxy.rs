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
//!
//! A film or any other large file is never held whole: what a page asks with
//! a `Range` is forwarded a piece of at most [`PIECE`] at a time, and the
//! engine asks for the next one by itself.

use crate::links::{own_step, Destination};
use crate::page::escape;
use paapeos_client::Url;
use paapeos_core::presentation::i18n::{I18n, Lang};
use reqwest::header::{HeaderName, HeaderValue, AUTHORIZATION};
use std::sync::{OnceLock, RwLock};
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
const FORWARDED: [&str; 5] = [
    "accept",
    "content-type",
    "accept-language",
    "range",
    "if-range",
];

/// The largest body forwarded either way, by default: far above any page,
/// script, image or answer of the shell, and a bound on what a page or the
/// server can make the program hold in memory.
pub const DEFAULT_LIMIT: usize = 64 * 1024 * 1024;

/// The most bytes of a file asked for, and held, by one request with a
/// `Range`.
pub const PIECE: u64 = 8 * 1024 * 1024;

/// Whether the answer to `/shell` with this `status` says that the server
/// does not serve the visual shell (`[server] shell` is off), and not that
/// something else went wrong.
#[must_use]
pub fn shell_is_off(status: u16) -> bool {
    status == 404
}

/// The first and the last byte a `Range` of one part names, either of which
/// may be missing (`bytes=N-`, `bytes=-N`). `None` for anything else.
fn single_range(range: &str) -> Option<(Option<u64>, Option<u64>)> {
    let (first, last) = range.trim().strip_prefix("bytes=")?.split_once('-')?;
    let number = |text: &str| -> Option<Option<u64>> {
        let text = text.trim();
        if text.is_empty() {
            return Some(None);
        }
        let digits = text.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| text.parse().ok().map(Some)).flatten()
    };
    match (number(first)?, number(last)?) {
        (None, None) => None,
        (Some(first), Some(last)) if first > last => None,
        range => Some(range),
    }
}

/// The `Range` to forward for the `range` a page asked, so that the answer
/// holds at most `piece` bytes: an open one, as a media element asks, gets an
/// end, and one that is too long a nearer end. The server answers with the
/// file's real size, and the engine asks for what follows. `None` when none
/// can be forwarded (several ranges, more than `piece` bytes counted from the
/// file's end, or not a range of bytes): the server then answers the whole
/// file, within the limit of any other answer.
///
/// # Examples
///
/// ```
/// use paapeos_desktop::proxy::bounded;
///
/// assert_eq!(bounded("bytes=100-", 50).as_deref(), Some("bytes=100-149"));
/// assert_eq!(bounded("bytes=0-9", 50).as_deref(), Some("bytes=0-9"));
/// assert_eq!(bounded("bytes=0-9,20-29", 50), None);
/// ```
#[must_use]
pub fn bounded(range: &str, piece: u64) -> Option<String> {
    match single_range(range)? {
        (Some(first), last) => {
            let end = first.saturating_add(piece.saturating_sub(1));
            let last = last.map_or(end, |last| last.min(end));
            Some(format!("bytes={first}-{last}"))
        }
        (None, Some(count)) if count <= piece => Some(format!("bytes=-{count}")),
        _ => None,
    }
}

/// How many bytes a `206` with these `Content-Range` headers carries, when
/// it is an answer to `asked`, a range [`bounded`] gave: one part, that
/// starts where it was asked, holds no more, and lies in the file it names.
fn answered(asked: &str, content_ranges: &[&str]) -> Option<u64> {
    let [content_range] = content_ranges else {
        return None;
    };
    let (part, total) = content_range
        .trim()
        .strip_prefix("bytes ")?
        .split_once('/')?;
    let (Some(start), Some(end)) = single_range(&format!("bytes={}", part.trim()))? else {
        return None;
    };
    let total = match total.trim() {
        "*" => None,
        total => Some(total.parse::<u64>().ok()?),
    };
    if total.is_some_and(|total| end >= total) {
        return None;
    }
    let length = (end - start).checked_add(1)?;
    let fits = match single_range(asked)? {
        (Some(first), Some(last)) => start == first && end <= last,
        (None, Some(count)) => length <= count && total.is_none_or(|total| end + 1 == total),
        _ => false,
    };
    fits.then_some(length)
}

/// The headers of the server's answer that never reach the webview.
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
/// referrer. A `Range` asks for at most [`PIECE`] bytes ([`bounded`]); one
/// that cannot be bounded is left out, with its `If-Range`.
#[must_use]
pub fn request_headers(headers: &[(String, String)]) -> Vec<(String, String)> {
    let mut kept: Vec<(String, String)> = headers
        .iter()
        .filter_map(|(name, value)| {
            let name = name.to_ascii_lowercase();
            FORWARDED
                .contains(&name.as_str())
                .then(|| (name, value.clone()))
        })
        .collect();
    let mut ranges = kept.iter().filter(|(name, _)| name == "range");
    let range = match (ranges.next(), ranges.next()) {
        (Some((_, range)), None) => bounded(range, PIECE),
        _ => None,
    };
    kept.retain(|(name, _)| name != "range" && (name != "if-range" || range.is_some()));
    kept.extend(range.map(|range| ("range".to_string(), range)));
    kept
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
    /// The server refused the request (`401`): the device's credential was
    /// revoked or has expired, or, when none was sent, the server may ask for
    /// a sign-in now. `signin::confirm_revoked` finds out.
    pub refused: bool,
}

/// What the program itself answers a page, in the person's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Texts {
    lang: &'static str,
    request: String,
    address: String,
    method: String,
    unreachable: String,
    large: String,
    cut: String,
    odd: String,
    back: String,
}

impl Texts {
    /// The texts in `lang`.
    #[must_use]
    pub fn new(i18n: &I18n, lang: Lang) -> Texts {
        let t = |key: &str| i18n.t(lang, key).to_string();
        Texts {
            lang: lang.code(),
            request: t("desktop.forward.request"),
            address: t("desktop.forward.address"),
            method: t("desktop.forward.method"),
            unreachable: t("desktop.unreachable"),
            large: t("desktop.forward.large"),
            cut: t("desktop.forward.cut"),
            odd: t("desktop.forward.odd"),
            back: t("desktop.play.back"),
        }
    }
}

/// A page that plays the film or the sound at `path`, a path of the local
/// origin. An engine that is sent to such a file asks for it whole, and its
/// own player then speaks for a page with no origin (the server puts its
/// files in a sandbox), which the program refuses: this page is the local
/// origin's, and asks for the file piece by piece.
fn player(path: &str, texts: &Texts) -> Answer {
    const POLICY: &str = "default-src 'none'; media-src 'self'; style-src 'unsafe-inline'; \
                          base-uri 'none'; form-action 'none'";
    let html = format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>paapeOS</title><style>html,body{{margin:0;height:100%;background:#000}}\
         body{{display:flex;flex-direction:column;font:16px/1.5 system-ui,sans-serif}}\
         a{{color:#fff;padding:.75rem 1rem}}video{{flex:1;min-height:0;width:100%}}</style></head>\
         <body><a href=\"/shell\">{}</a>\
         <video controls autoplay playsinline src=\"{}\"></video></body></html>",
        texts.lang,
        escape(&texts.back),
        escape(path),
    );
    Answer {
        status: 200,
        headers: [
            ("content-type", "text/html; charset=utf-8"),
            ("content-security-policy", POLICY),
            ("x-content-type-options", "nosniff"),
            ("cache-control", "no-store"),
        ]
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .to_vec(),
        body: html.into_bytes(),
        refused: false,
    }
}

/// The values of the header `name` (in lower case) among `headers`.
fn values<'a>(headers: &'a [(String, String)], name: &str) -> Vec<&'a str> {
    headers
        .iter()
        .filter(|(header, _)| header.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
        .collect()
}

impl Answer {
    fn plain(status: u16, text: &str) -> Answer {
        Answer {
            status,
            headers: vec![("content-type".into(), "text/plain; charset=utf-8".into())],
            body: text.as_bytes().to_vec(),
            refused: false,
        }
    }
}

/// The header of an answer the program made because the server gave none
/// (`away`, or `slow`): the shell then says so, as it does in a browser,
/// instead of taking the `502` for a service behind paapeOS (ADR 60).
pub const SERVER_HEADER: &str = "x-paapeos-server";

/// Forwards the page's requests to the server.
pub struct Proxy {
    http: reqwest::Client,
    server: Url,
    local: Url,
    credential: RwLock<Option<String>>,
    ca_pem: Option<Vec<u8>>,
    timeout: Duration,
    limit: usize,
    /// English when nobody said.
    texts: OnceLock<Texts>,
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
            texts: OnceLock::new(),
        })
    }

    /// This proxy, telling a page what went wrong with `texts`.
    #[must_use]
    pub fn with_texts(mut self, texts: Texts) -> Proxy {
        self.texts = OnceLock::from(texts);
        self
    }

    fn texts(&self) -> &Texts {
        self.texts.get_or_init(|| {
            let i18n = I18n::load().expect("the embedded translations");
            Texts::new(&i18n, Lang::En)
        })
    }

    /// Asks the server whether it leaves its visual shell off
    /// ([`shell_is_off`]). Any other failure is not that, and the shell's
    /// own page then says it.
    pub async fn shell_is_off(&self) -> bool {
        let probe = self
            .forward(Incoming {
                method: "HEAD".into(),
                path: "/shell".into(),
                headers: Vec::new(),
                body: Vec::new(),
            })
            .await;
        shell_is_off(probe.status)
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
    /// that cannot be reached is a `502` that says so. An answer to a `Range`
    /// holds at most [`PIECE`] bytes; a film or a sound the web view is sent
    /// to is answered with a page that plays it.
    pub async fn forward(&self, incoming: Incoming) -> Answer {
        if incoming.body.len() > self.limit {
            return Answer::plain(413, &self.texts().request);
        }
        let clients = matches!(
            own_step(&incoming.path),
            Some(Destination::SignOut | Destination::ChangeServer)
        );
        let Some(url) = target(&self.server, &incoming.path).filter(|_| !clients) else {
            return Answer::plain(404, &self.texts().address);
        };
        let Ok(method) = reqwest::Method::from_bytes(incoming.method.as_bytes()) else {
            return Answer::plain(405, &self.texts().method);
        };
        let reads = method == reqwest::Method::GET;
        let mut request = self.http.request(method, url);
        let mut asked = None;
        for (name, value) in request_headers(&incoming.headers) {
            if name.ends_with("range") {
                if !reads {
                    continue;
                }
                if name == "range" {
                    asked = Some(value.clone());
                }
            }
            if let (Ok(name), Ok(value)) = (
                HeaderName::from_bytes(name.as_bytes()),
                HeaderValue::from_str(&value),
            ) {
                request = request.header(name, value);
            }
        }
        if let Some(credential) = self.credential() {
            if let Ok(mut value) = HeaderValue::from_str(&format!("Bearer {credential}")) {
                value.set_sensitive(true);
                request = request.header(AUTHORIZATION, value);
            }
        }
        if !incoming.body.is_empty() {
            request = request.body(incoming.body);
        }
        let mut response = match request.send().await {
            Ok(response) => response,
            Err(error) => {
                let error = error.without_url();
                let reason = error.to_string();
                let text = self
                    .texts()
                    .unreachable
                    .replace("{url}", &crate::links::shown(&self.server))
                    .replace("{reason}", &reason);
                let mut answer = Answer::plain(502, &text);
                let how = if error.is_timeout() { "slow" } else { "away" };
                answer.headers.push((SERVER_HEADER.into(), how.into()));
                return answer;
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
        let navigates = asked.is_none()
            && values(&incoming.headers, "accept")
                .iter()
                .any(|accept| accept.contains("text/html"));
        let plays = values(&headers, "content-type")
            .iter()
            .any(|kind| kind.starts_with("video/") || kind.starts_with("audio/"));
        if reads && status == 200 && navigates && plays {
            return player(&incoming.path, self.texts());
        }
        // A piece is exactly what it says it is, or it is refused.
        let piece = if status == 206 {
            let ranges = values(&headers, "content-range");
            match asked.as_deref().and_then(|asked| answered(asked, &ranges)) {
                Some(length) => Some(length),
                None => return Answer::plain(502, &self.texts().odd),
            }
        } else {
            None
        };
        let most = piece.unwrap_or(self.limit as u64);
        let too_much = || {
            let texts = self.texts();
            let text = if piece.is_some() {
                &texts.odd
            } else {
                &texts.large
            };
            Answer::plain(502, text)
        };
        let announced = response.content_length();
        if announced.is_some_and(|length| length > most) {
            return too_much();
        }
        let expected = piece.or(announced).unwrap_or_default();
        let mut body = Vec::with_capacity(usize::try_from(expected).unwrap_or_default());
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    if (body.len() + chunk.len()) as u64 > most {
                        return too_much();
                    }
                    body.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                Err(error) => {
                    let reason = error.without_url().to_string();
                    let text = self.texts().cut.replace("{reason}", &reason);
                    return Answer::plain(502, &text);
                }
            }
        }
        if piece.is_some_and(|length| length != body.len() as u64) {
            return Answer::plain(502, &self.texts().odd);
        }
        let mut headers = response_headers(&headers, &self.server, &self.local);
        if piece.is_some() {
            headers.push(("content-length".into(), body.len().to_string()));
        } else if status != 416 {
            headers.retain(|(name, _)| name != "content-range");
        }
        Answer {
            status,
            headers,
            body,
            refused: status == 401,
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
