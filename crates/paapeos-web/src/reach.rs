//! How a request reached this server, and what is done about one that came
//! over plain http (ADR 33, ADR 86): a person who opens a page is taken to
//! https, everything else is refused, and a server that has no https says
//! so instead of losing its cookie in silence.

use crate::Shared;
use axum::extract::{ConnectInfo, Request};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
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
    /// A proxy forwarded it and did not say, or what it says cannot be: it
    /// is never redirected, or it would go round for ever.
    Unknown,
}

/// How the request with these `headers` from `peer` arrived.
pub(crate) fn arrival(headers: &HeaderMap, peer: Option<IpAddr>) -> Arrival {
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
                _ if forwarded => Arrival::Unknown,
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
/// and everything else is refused, its body unread. `None` lets it through.
/// How it arrived goes on with it.
pub(crate) fn before(state: &Shared, request: &mut Request) -> Option<Response> {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip());
    let arrived = arrival(request.headers(), peer);
    request.extensions_mut().insert(arrived);
    let public = state.server.public_base().ok().flatten();
    let base = public.filter(|base| base.starts_with("https://"))?;
    match arrived {
        Arrival::Unknown => silent_proxy(peer),
        Arrival::Http if request.uri().path() != "/healthz" => {
            return Some(if opens_a_page(request.method(), request.headers()) {
                to_https(&base, request)
            } else {
                refused(state, &base, request.headers())
            });
        }
        _ => {}
    }
    None
}

/// The same page over https. No `Strict-Transport-Security`: a browser
/// ignores it over http, and whoever is on the way could have written it.
fn to_https(base: &str, request: &Request) -> Response {
    let path = request
        .uri()
        .path_and_query()
        .map_or("/", |path| path.as_str());
    match HeaderValue::from_str(&format!("{base}{path}")) {
        Ok(to) => (StatusCode::PERMANENT_REDIRECT, [(header::LOCATION, to)]).into_response(),
        Err(_) => StatusCode::BAD_REQUEST.into_response(),
    }
}

/// The envelope of `docs/reference/errors.md`, for a form, the API and a
/// program: never a redirect, which would send the same again.
fn refused(state: &Shared, base: &str, headers: &HeaderMap) -> Response {
    let lang = crate::lang_from(headers, state.server.default_lang);
    let message = state
        .i18n
        .t(lang, "connect.https_required")
        .replace("{url}", base);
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
            assert_eq!(arrival(&headers(sent), peer), arrived, "{sent:?} {peer:?}");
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
