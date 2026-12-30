//! How a request reached this server, and what is done about one that came
//! over plain http (ADR 33, ADR 86): a person who opens a page is taken to
//! https, everything else is refused, and a server that has no https says
//! so instead of losing its cookie in silence.

use crate::auth::{Caller, CODE_COOKIE, DEVICE_LOGIN_COOKIE, DEVICE_LOGIN_PATH};
use crate::controllers::device::{base_url, ADMINISTRATOR_PATH, ENROL_PATH};
use crate::controllers::second_factor::CODE_PATH;
use crate::reach_view::{self, Trusting};
use crate::{cookie_value, safe_local_path, session_cookie, Shared};
use axum::extract::{ConnectInfo, Query, Request};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Json;
use paapeos_app::screens::security::{CERTIFICATE_PATH, PROFILE_PATH};
use paapeos_core::exposure::certs::System;
use serde::Deserialize;
use serde_json::json;
use std::net::{IpAddr, SocketAddr};

/// How a request reached this server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arrival {
    /// Over https, as the reverse proxy that ended it says.
    Https,
    /// In clear: the proxy says so, or nobody forwarded it.
    Http,
    /// From this very computer, which a browser counts as secure.
    Local,
    /// A proxy forwarded it, or is one of `[server] trusted_proxies`, and did
    /// not say; or what it says cannot be: it is never redirected, or it would
    /// go round for ever.
    Unknown,
}

/// How the request with these `headers` from `peer` arrived; `ours` says that
/// `peer` is a proxy of this server's.
pub(crate) fn arrival(headers: &HeaderMap, peer: Option<IpAddr>, ours: bool) -> Arrival {
    let says = |scheme: &str| {
        headers.get("x-forwarded-proto").map(|value| {
            value.to_str().is_ok_and(|value| {
                let first = value.split(',').next().unwrap_or_default();
                first.trim().eq_ignore_ascii_case(scheme)
            })
        })
    };
    match (says("https"), says("http")) {
        (Some(true), _) => Arrival::Https,
        // A chain of proxies whose last one overwrote what the first said.
        (_, Some(true)) if from_a_secure_page(headers) => Arrival::Unknown,
        (_, Some(true)) => Arrival::Http,
        (Some(_), _) | (_, Some(_)) => Arrival::Unknown,
        (None, None) => {
            let forwarded =
                headers.contains_key("forwarded") || headers.contains_key("x-forwarded-for");
            match peer {
                _ if forwarded || ours => Arrival::Unknown,
                None => Arrival::Unknown,
                Some(peer) if peer.to_canonical().is_loopback() => Arrival::Local,
                // A proxy that says nothing at all of itself.
                Some(_) if from_a_secure_page(headers) => Arrival::Unknown,
                Some(_) => Arrival::Http,
            }
        }
    }
}

/// Whether the browser itself shows that it is not on plain http: it sends
/// `Sec-Fetch-*` and a cookie with the `__Host-` prefix only to an address
/// it counts as secure.
fn from_a_secure_page(headers: &HeaderMap) -> bool {
    headers
        .keys()
        .any(|name| name.as_str().starts_with("sec-fetch-"))
        || headers
            .get_all(header::COOKIE)
            .iter()
            .any(|value| value.as_bytes().windows(7).any(|part| part == b"__Host-"))
}

/// Whether a person is opening a page: a browser's navigation, and never a
/// form, a file of a page or a program.
fn opens_a_page(method: &Method, headers: &HeaderMap) -> bool {
    let says = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    matches!(*method, Method::GET | Method::HEAD)
        && match says("sec-fetch-mode") {
            Some(mode) => mode == "navigate",
            None => says("accept").is_some_and(|accept| {
                accept
                    .split(',')
                    .any(|kind| kind.trim().to_ascii_lowercase().starts_with("text/html"))
            }),
        }
}

/// Whether nobody on the way can have read or changed a request that came
/// in as `arrived`, as far as the proxy or the browser says: only then is a
/// file of an application the server's own copy.
pub(crate) fn is_secure(arrived: Arrival, headers: &HeaderMap) -> bool {
    match arrived {
        Arrival::Https | Arrival::Local => true,
        Arrival::Http => false,
        Arrival::Unknown => from_a_secure_page(headers),
    }
}

/// Says once in the log which proxy says that its clients come over http, as
/// one that came back from https showed, or a program that was refused.
fn mistaken_proxy(peer: Option<IpAddr>) {
    static SAID: std::sync::Once = std::sync::Once::new();
    let Some(peer) = peer else { return };
    SAID.call_once(|| {
        eprintln!(
            "paapeos-web: {peer} says that a request came over http, with the header X-Forwarded-Proto: http. If its clients use https, it must send X-Forwarded-Proto: https (the second of two proxies has to keep what the first one said): until then programs, applications and agents are refused there"
        );
    });
}

/// The cookie that goes with the way to https, for some seconds: whoever comes
/// back with it over http was there, and a proxy hides it.
const WENT: &str = "paapeos_went_to_https";

/// Says once in the log which proxy does not say how its clients came.
fn silent_proxy(peer: Option<IpAddr>) {
    static SAID: std::sync::Once = std::sync::Once::new();
    let Some(peer) = peer else { return };
    SAID.call_once(|| {
        eprintln!(
            "paapeos-web: {peer} forwards requests and does not say whether they came over https: set the header X-Forwarded-Proto to https there, or http is not redirected"
        );
    });
}

/// What is answered to `request` before anybody asks who is calling: over
/// plain http to a server whose address is https, a page is redirected there
/// and everything else is refused, its body unread; on a server with no
/// https, a page that would lose its cookie says so; and so does the page a
/// browser was sent to with a cookie it did not keep. `None` lets it
/// through. How it arrived goes on with it.
pub(crate) async fn before(state: &Shared, request: &mut Request) -> Option<Response> {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip());
    let ours = peer.is_some_and(|peer| {
        let peer = peer.to_canonical();
        let mut proxies = state.server.trusted_proxies.iter();
        proxies.any(|proxy| proxy.contains(peer))
    });
    let arrived = arrival(request.headers(), peer, ours);
    request.extensions_mut().insert(arrived);
    let public = state.server.public_base().ok().flatten();
    let path = request.uri().path();
    match (arrived, public.filter(|base| base.starts_with("https://"))) {
        (Arrival::Unknown, Some(_)) => silent_proxy(peer),
        (Arrival::Http, Some(base)) if path != "/healthz" => {
            let opened = opens_a_page(request.method(), request.headers());
            // Behind a certificate the device may not know yet, https is the
            // browser's warning: the page before it says what to do.
            let held = held_in_clear(request);
            let authority = if opened || held {
                state.service.house_authority().await
            } else {
                None
            };
            return match authority {
                Some(_) if held => None,
                Some(authority) => {
                    let (uri, headers) = (request.uri().clone(), request.headers().clone());
                    Some(certificate(state, &uri, &headers, &base, &authority.subject).await)
                }
                // Sent there a moment ago and here again: once more would be
                // for ever.
                None if opened && cookie_value(request.headers(), WENT).is_some() => {
                    mistaken_proxy(peer);
                    cookie_kept(state, request)
                }
                None if opened => Some(to_https(&base, request)),
                None => {
                    let forwarded = ours || request.headers().contains_key("x-forwarded-proto");
                    if forwarded {
                        mistaken_proxy(peer);
                    }
                    Some(refused(state, &base, request.headers(), forwarded))
                }
            };
        }
        (Arrival::Http, None) if needs_the_cookie(path) => {
            let opened = matches!(*request.method(), Method::GET | Method::HEAD);
            return Some(no_https(state, request.headers(), opened).await);
        }
        _ => {}
    }
    cookie_kept(state, request)
}

/// Whether `request` is for a file the certificate's page is made of, or for
/// the certificate itself: public, the same for everybody, and asked for
/// with nothing of the caller's.
fn held_in_clear(request: &Request) -> bool {
    let path = request.uri().path();
    matches!(*request.method(), Method::GET | Method::HEAD)
        && !request.headers().contains_key(header::AUTHORIZATION)
        && (path.starts_with("/assets/")
            || path.starts_with("/shell/wallpapers/")
            || matches!(path, CERTIFICATE_PATH | PROFILE_PATH)
            // The server's theme alone: a person's is asked for with a cookie.
            || (path == "/theme.css" && session_cookie(request.headers()).is_none()))
}

/// What the page of the certificate is asked for.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Asked {
    step: String,
    system: String,
    /// `1` starts the download, `0` says that it started.
    start: Option<String>,
    to: Option<String>,
}

/// The page of a server whose certificate the device may not know, before
/// the browser's own warning (ADR 86). In clear, so it sets no cookie, has
/// no form and says nothing of a user, of the certificate's fingerprint or
/// of where an application's file is.
async fn certificate(
    state: &Shared,
    uri: &Uri,
    headers: &HeaderMap,
    base: &str,
    subject: &str,
) -> Response {
    let own = uri.path() == "/trust";
    let asked = Query::<Asked>::try_from_uri(uri)
        .ok()
        .filter(|_| own)
        .map(|Query(asked)| asked)
        .unwrap_or_default();
    let next = match (own, &asked.to) {
        (true, to) => safe_local_path(to.as_deref().unwrap_or("/")),
        (false, _) => uri
            .path_and_query()
            .map_or("/", |at| at.as_str())
            .to_string(),
    };
    let agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let system = System::from_slug(&asked.system)
        .or_else(|| System::from_user_agent(agent))
        // What has no name of its own opens files as a computer does.
        .unwrap_or(System::Windows);
    let started = asked.start.as_deref();
    let at = match asked.step.as_str() {
        "install" => Trusting::Install(started.is_some()),
        "check" => Trusting::Check,
        "differs" => Trusting::Differs,
        _ => Trusting::Unknown,
    };
    let nobody = Caller::nobody(state.auth.mode());
    let cx = state.ctx(headers, &nobody, None);
    let tx = state.texts(cx.lang, None);
    let guide = state
        .service
        .trust_guide(&tx, Some(system), Some(base))
        .await;
    let page = reach_view::Certificate {
        at,
        system,
        mac: system == System::Apple && !agent.contains("iPhone"),
        guides: &guide.guides,
        name: common_name(subject),
        to: &format!("{base}{next}"),
        probe: &format!("{base}/healthz"),
        here: &crate::percent_encode(&next),
    };
    let mut response = crate::page(reach_view::certificate(&cx, &page));
    let answer = response.headers_mut();
    // Its script asks whether https answers yet.
    let policy = format!(
        "{}; connect-src 'self' {}",
        crate::CONTENT_SECURITY_POLICY,
        origin(base)
    );
    if let Ok(policy) = HeaderValue::from_str(&policy) {
        answer.insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    if at == Trusting::Install(true) && started == Some("1") {
        let file = match system {
            System::Apple => PROFILE_PATH,
            _ => CERTIFICATE_PATH,
        };
        download(answer, file);
    }
    response
}

/// Has the browser download `file` while the page that says so stays.
pub(crate) fn download(headers: &mut HeaderMap, file: &str) {
    if let Ok(value) = HeaderValue::from_str(&format!("0;url={file}")) {
        headers.insert("refresh", value);
    }
}

/// The common name in `subject`, else all of it.
fn common_name(subject: &str) -> &str {
    subject
        .split(',')
        .find_map(|part| part.trim().strip_prefix("CN="))
        .unwrap_or(subject)
}

/// The scheme, the host and the port of `base`.
fn origin(base: &str) -> &str {
    let host = base.find("://").map_or(0, |at| at + 3);
    let end = base[host..].find('/').map_or(base.len(), |at| host + at);
    &base[..end]
}

/// Whether `path` sets the cookie of a session, or of a browser that waits.
fn needs_the_cookie(path: &str) -> bool {
    matches!(
        path,
        "/login"
            | CODE_PATH
            | DEVICE_LOGIN_PATH
            | ADMINISTRATOR_PATH
            | "/login/sso"
            | "/login/sso/callback"
            | ENROL_PATH
    )
}

/// Drawn for nobody: no page here says who is calling.
fn drawn(
    state: &Shared,
    headers: &HeaderMap,
    markup: impl FnOnce(&crate::views::Ctx) -> maud::Html,
) -> Response {
    let nobody = Caller::nobody(state.auth.mode());
    crate::page(markup(&state.ctx(headers, &nobody, None)))
}

/// The page of a server that has no https yet, in place of a form whose
/// cookie the browser would drop.
async fn no_https(state: &Shared, headers: &HeaderMap, opened: bool) -> Response {
    let authority = crate::controllers::device::own_authority(state).await;
    let base = base_url(state, headers);
    let host = host_of(&base);
    // An address is no name a certificate is given for.
    let name = if host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok() {
        "paapeos.example.org"
    } else {
        host
    };
    let mut response = drawn(state, headers, |cx| {
        reach_view::no_https(cx, name, authority)
    });
    if !opened {
        *response.status_mut() = StatusCode::BAD_REQUEST;
    }
    response
}

/// The name or address in `base`, without its port.
fn host_of(base: &str) -> &str {
    let host = base.split_once("://").map_or(base, |(_, rest)| rest);
    let host = host.split('/').next().unwrap_or_default();
    match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    }
}

/// What an address says when the answer that led to it set a cookie.
const SENT: &str = "sent=1";

/// `to`, a page of this site, asked to find out whether the browser kept
/// the cookie that goes with the redirect.
pub(crate) fn sent(to: &str) -> String {
    let (page, fragment) = match to.split_once('#') {
        Some((page, fragment)) => (page, format!("#{fragment}")),
        None => (to, String::new()),
    };
    let join = if page.contains('?') { '&' } else { '?' };
    format!("{page}{join}{SENT}{fragment}")
}

/// `path_and_query` without that mark; `None` when it has none.
fn unmarked(path_and_query: &str) -> Option<String> {
    let (path, query) = path_and_query.split_once('?')?;
    let kept: Vec<&str> = query.split('&').filter(|pair| *pair != SENT).collect();
    if kept.len() == query.split('&').count() {
        return None;
    }
    Some(if kept.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", kept.join("&"))
    })
}

/// A page a browser was sent to with a cookie: with it, the same page
/// without the mark; without it, the page that says it was refused, and
/// never the start again.
fn cookie_kept(state: &Shared, request: &Request) -> Option<Response> {
    let (uri, headers) = (request.uri(), request.headers());
    if !matches!(*request.method(), Method::GET | Method::HEAD) || uri.path().starts_with("/api/") {
        return None;
    }
    let plain = unmarked(uri.path_and_query()?.as_str())?;
    let kept = match uri.path() {
        DEVICE_LOGIN_PATH => cookie_value(headers, DEVICE_LOGIN_COOKIE).is_some(),
        CODE_PATH => cookie_value(headers, CODE_COOKIE).is_some(),
        _ => session_cookie(headers).is_some(),
    };
    if kept {
        // The address is whoever wrote the link's: it stays on this site.
        return Some(Redirect::to(&safe_local_path(&plain)).into_response());
    }
    let base = base_url(state, headers);
    Some(drawn(state, headers, |cx| {
        reach_view::cookies_blocked(cx, host_of(&base))
    }))
}

/// The same page over https. No `Strict-Transport-Security`: a browser
/// ignores it over http, and whoever is on the way could have written it.
fn to_https(base: &str, request: &Request) -> Response {
    let path = request
        .uri()
        .path_and_query()
        .map_or("/", |path| path.as_str());
    match HeaderValue::from_str(&format!("{base}{path}")) {
        Ok(to) => {
            let went = format!("{WENT}=1; Path=/; Max-Age=10; HttpOnly; SameSite=Lax");
            let mut response =
                (StatusCode::PERMANENT_REDIRECT, [(header::LOCATION, to)]).into_response();
            let headers = response.headers_mut();
            // Kept by the browser it would go round without asking again.
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            if let Ok(went) = went.parse() {
                headers.insert(header::SET_COOKIE, went);
            }
            response
        }
        Err(_) => StatusCode::BAD_REQUEST.into_response(),
    }
}

/// The envelope of `docs/reference/errors.md`, for a form, the API and a
/// program: never a redirect, which would send the same again. `forwarded` by
/// a proxy, it may have come over https after all: the message says what the
/// proxy has to do, since a program may show nothing else.
fn refused(state: &Shared, base: &str, headers: &HeaderMap, forwarded: bool) -> Response {
    let lang = crate::lang_from(headers, state.server.default_lang);
    let key = if forwarded {
        "connect.https_by_proxy"
    } else {
        "connect.https_required"
    };
    let message = state.i18n.t(lang, key).replace("{url}", base);
    (
        StatusCode::BAD_REQUEST,
        Json(json!({
            "kind": "https_required",
            "message": message,
            "hint": "send it to the https address; behind a proxy that ends TLS, have it set X-Forwarded-Proto",
            "docs": "docs/reference/errors.md#https_required",
            "error": message,
        })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(of: &[(&str, &str)]) -> HeaderMap {
        of.iter()
            .map(|(name, value)| {
                (
                    header::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                    HeaderValue::from_str(value).unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn how_a_request_arrived_is_what_the_proxy_says_or_that_there_is_none() {
        let away = Some("192.0.2.20".parse().unwrap());
        let here = Some("127.0.0.1".parse().unwrap());
        let mapped = Some("::ffff:127.0.0.1".parse().unwrap());
        for (sent, peer, arrived) in [
            (&[("x-forwarded-proto", "https")][..], away, Arrival::Https),
            (
                &[("x-forwarded-proto", "HTTPS, http")],
                away,
                Arrival::Https,
            ),
            (&[("x-forwarded-proto", "https")], here, Arrival::Https),
            (&[("x-forwarded-proto", "http")], away, Arrival::Http),
            (&[("x-forwarded-proto", "http")], here, Arrival::Http),
            (&[("x-forwarded-proto", "gopher")], away, Arrival::Unknown),
            (&[], away, Arrival::Http),
            (&[], here, Arrival::Local),
            (&[], mapped, Arrival::Local),
            (&[], Some("::1".parse().unwrap()), Arrival::Local),
            (&[], None, Arrival::Unknown),
            (&[("x-forwarded-for", "192.0.2.9")], away, Arrival::Unknown),
            (&[("x-forwarded-for", "192.0.2.9")], here, Arrival::Unknown),
            (&[("forwarded", "for=192.0.2.9")], away, Arrival::Unknown),
            // What only a browser on a secure address sends: the proxy is
            // silent, or the last of a chain wrote over what the first said.
            (&[("sec-fetch-mode", "navigate")], away, Arrival::Unknown),
            (
                &[("sec-fetch-site", "none"), ("x-forwarded-proto", "http")],
                away,
                Arrival::Unknown,
            ),
            (&[("cookie", "a=b; __Host-x=1")], away, Arrival::Unknown),
            (&[("cookie", "a=b")], away, Arrival::Http),
        ] {
            assert_eq!(
                arrival(&headers(sent), peer, false),
                arrived,
                "{sent:?} {peer:?}"
            );
        }
        // A proxy of ours that says nothing hides how its clients came.
        assert_eq!(arrival(&headers(&[]), away, true), Arrival::Unknown);
        let says = headers(&[("x-forwarded-proto", "http")]);
        assert_eq!(arrival(&says, away, true), Arrival::Http);
    }

    #[test]
    fn the_mark_of_a_cookie_goes_into_an_address_and_out_of_it() {
        for (to, marked) in [
            ("/", "/?sent=1"),
            ("/apps?a=1", "/apps?a=1&sent=1"),
            ("/apps#top", "/apps?sent=1#top"),
        ] {
            assert_eq!(sent(to), marked);
            let asked = marked.split('#').next().unwrap();
            assert_eq!(unmarked(asked).as_deref(), to.split('#').next());
        }
        assert_eq!(unmarked("/apps?sent=1&b=2&sent=1").unwrap(), "/apps?b=2");
        for plain in ["/apps", "/apps?sent=10", "/apps?a=sent=1", "/apps?"] {
            assert_eq!(unmarked(plain), None, "{plain}");
        }
    }

    #[test]
    fn the_parts_of_a_certificates_page_are_read_from_what_is_known() {
        assert_eq!(common_name("CN=Lab CA, O=Lab"), "Lab CA");
        assert_eq!(common_name("O=Lab, CN=Lab CA"), "Lab CA");
        assert_eq!(common_name("Lab"), "Lab");
        for base in ["https://lab.example.org:8443", "https://lab.example.org"] {
            assert_eq!(origin(base), base);
            assert_eq!(origin(&format!("{base}/under/it")), base);
        }
    }

    #[test]
    fn a_file_is_handed_over_only_where_nobody_can_change_it() {
        let none = headers(&[]);
        let browser = headers(&[("sec-fetch-mode", "navigate")]);
        for (arrived, of, secure) in [
            (Arrival::Https, &none, true),
            (Arrival::Local, &none, true),
            (Arrival::Http, &none, false),
            (Arrival::Unknown, &none, false),
            (Arrival::Unknown, &browser, true),
        ] {
            assert_eq!(is_secure(arrived, of), secure, "{arrived:?}");
        }
    }

    #[test]
    fn a_host_is_told_without_its_port() {
        for (base, host) in [
            ("https://lab.example.org/x", "lab.example.org"),
            ("http://192.0.2.10:8080", "192.0.2.10"),
            ("http://[2001:db8::1]:8080", "[2001:db8::1]"),
            ("http://[2001:db8::1]", "[2001:db8::1]"),
        ] {
            assert_eq!(host_of(base), host);
        }
    }

    #[test]
    fn a_page_being_opened_is_a_browsers_navigation() {
        let html = ("accept", "text/html,application/xhtml+xml;q=0.9");
        for (method, sent, opens) in [
            (Method::GET, &[html][..], true),
            (Method::HEAD, &[html], true),
            (Method::GET, &[("sec-fetch-mode", "navigate")], true),
            (Method::GET, &[("sec-fetch-mode", "cors"), html], false),
            (Method::GET, &[("accept", "*/*")], false),
            (Method::GET, &[], false),
            (Method::POST, &[html], false),
            (Method::POST, &[("sec-fetch-mode", "navigate")], false),
        ] {
            assert_eq!(opens_a_page(&method, &headers(sent)), opens, "{sent:?}");
        }
    }
}
