//! Signing in on a new device without typing a token: the device asks for a
//! code, a person approves it from a device that is already signed in, and
//! the new device collects a session of its own. The steps and the names
//! are those of the OAuth 2.0 device authorization grant (RFC 8628); the
//! rules are in `paapeos_app::device_login` and ADR 12.
//!
//! - A program (the command line) asks with `POST /api/v1/device/code` and
//!   polls `POST /api/v1/device/token` with its device code, which travels
//!   only in request bodies, never in an address.
//! - A browser asks with the button of `/login/device`; its device code is
//!   kept in an `HttpOnly` cookie sent only to that page, which looks again
//!   every few seconds and, once approved, sets the session cookie.
//! - A signed-in person approves on `/device`: a `GET` only shows what asks;
//!   approving or denying is a `POST` with the session's CSRF token.

pub(crate) mod home;

use crate::auth::{
    device_hint, device_label, Caller, Collected, DeviceCode, DeviceLoginError, LetIn, LostWhat,
    NewAsk, ProviderSession, SessionCookie, Via, DEVICE_LOGIN_COOKIE,
};
use crate::controllers::password::{tell_of_password, Changed};
use crate::controllers::second_factor::{tell_of_second_factor, Done};
use crate::controllers::session::{entrance, Entrance};
use crate::gate_view::known::{self, EnrolView};
use crate::gate_view::{self, Access, Answered, Ended, For, Over, Wait, With};
use crate::views::{self, InviteView};
use crate::{cookie_value, page, qr, same_origin, Shared};
use axum::extract::{ConnectInfo, FromRequest, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Form, Json};
use paapeos_app::device_login::{
    may_choose, request_name, AdmissionNotice, Answer, Asking, Decision, DeviceError, Redeemer,
    Waiting, Whom,
};
use paapeos_app::people::Directory;
use paapeos_app::screens::programs::{Reader, ANDROID_KEY, ANDROID_PLATFORMS};
use paapeos_app::sessions::{FirstDay, SessionError};
use paapeos_core::events::EventKind;
use paapeos_core::model::{time, Principal, Role};
use paapeos_core::people::Own;
use paapeos_core::session::{
    DeviceAsking, DeviceAuthorization, DeviceRefusal, DeviceRefusalBody, SessionKind, PHONE_CLIENT,
};
use serde::Deserialize;
use std::net::{IpAddr, SocketAddr};

/// The grant type a device sends to collect its credential (RFC 8628 §3.4).
pub(crate) const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// Where a signed-in person approves a device.
pub(crate) const APPROVE_PATH: &str = "/device";

/// Seconds added to the poll interval of the waiting page, so a browser
/// that reloads a little early is not slowed down.
const PAGE_MARGIN: u64 = 1;

/// The address people reach this server at: `[server] public_url`, else
/// what the request says (its `Host`, and `X-Forwarded-Proto` from a
/// reverse proxy, else `http`).
pub(crate) fn base_url(state: &Shared, headers: &HeaderMap) -> String {
    if let Ok(Some(base)) = state.server.public_base() {
        return base;
    }
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .filter(|host| !host.is_empty() && !host.contains(['/', '?', '#', ' ', '@']))
        .unwrap_or("localhost");
    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(',').next().unwrap_or_default().trim())
        .filter(|scheme| scheme.eq_ignore_ascii_case("https"))
        .map_or("http", |_| "https");
    format!("{scheme}://{host}")
}

/// Where a request came from: what the approval screen shows, and the
/// place the limits count. Both are the address of the peer, the program
/// that opened the connection. Only when the peer is one of
/// `[server] trusted_proxies` is `X-Forwarded-For` read, from the right,
/// up to the first address that is not one of them: what a client writes
/// in that header itself is never taken for where it is.
pub(crate) fn origin_of(state: &Shared, request: &Request) -> (String, String) {
    place_of(state, request.headers(), peer_in(request))
}

/// The address of the program that opened the connection, when the server
/// knows it.
fn peer_in(request: &Request) -> Option<SocketAddr> {
    request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0)
}

/// [`origin_of`], from the parts a handler already has: the headers and the
/// peer's address, when the server knows it. Behind a proxy whose client
/// cannot be told, it says so: never the proxy's own address alone, which
/// is one of the house.
pub(crate) fn place_of(
    state: &Shared,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
) -> (String, String) {
    let Some(peer) = peer.map(|peer| peer.ip().to_canonical()) else {
        return (String::new(), String::new());
    };
    let proxies = &state.server.trusted_proxies;
    if !proxies.iter().any(|proxy| proxy.contains(peer)) {
        if headers.contains_key("x-forwarded-for") {
            unlisted_proxy(peer);
        }
        return (peer.to_string(), counted(peer));
    }
    match forwarded_client(headers, proxies) {
        Forwarded::For(client) => (format!("{client} (via {peer})"), counted(client)),
        Forwarded::Unreadable => (format!("unknown, through {peer}"), counted(peer)),
        Forwarded::Nobody => (peer.to_string(), counted(peer)),
    }
}

/// Whether a request certainly comes from `[server] local_networks`: what
/// decides how long its verification code is. When it cannot be told, it does
/// not: nobody knows the peer; it forwards for others and is not one of the
/// `trusted_proxies`; or some header of a proxy names an address elsewhere.
/// A client that writes such a header itself only makes its own code longer.
pub(crate) fn inside_of(state: &Shared, headers: &HeaderMap, peer: Option<SocketAddr>) -> bool {
    let Some(peer) = peer.map(|peer| peer.ip().to_canonical()) else {
        return false;
    };
    let proxies = &state.server.trusted_proxies;
    let is_proxy = |address: IpAddr| proxies.iter().any(|proxy| proxy.contains(address));
    // Any header of a proxy's, also one that names no client.
    let forwarded = headers.keys().any(|name| {
        let name = name.as_str();
        name == "forwarded" || name == "via" || name.starts_with("x-forwarded-")
    });
    let client = match (is_proxy(peer), forwarded) {
        (true, _) => match forwarded_client(headers, proxies) {
            Forwarded::For(client) => client,
            Forwarded::Unreadable | Forwarded::Nobody => return false,
        },
        (false, true) => return false,
        (false, false) => peer,
    };
    state.server.is_local(client)
        && named_addresses(headers)
            .into_iter()
            .all(|address| is_proxy(address) || state.server.is_local(address))
}

/// Every address the headers a proxy may add say a client has:
/// `X-Forwarded-For`, `Forwarded`, and those whose name ends in `-ip`.
fn named_addresses(headers: &HeaderMap) -> Vec<IpAddr> {
    headers
        .iter()
        .filter(|(name, _)| {
            let name = name.as_str();
            name == "x-forwarded-for" || name == "forwarded" || name.ends_with("-ip")
        })
        .filter_map(|(_, value)| value.to_str().ok())
        .flat_map(|value| value.split([',', ';', '=', ' ', '"']))
        .filter_map(|word| {
            let bare = word.trim_matches(['[', ']']);
            bare.parse::<IpAddr>()
                .or_else(|_| word.parse::<SocketAddr>().map(|address| address.ip()))
                .ok()
        })
        .map(|address| address.to_canonical())
        .collect()
}

/// What the limits count `address` as: itself, or the /64 network of an
/// IPv6 address, the least one client is given to choose addresses from.
fn counted(address: IpAddr) -> String {
    match address {
        IpAddr::V4(_) => address.to_string(),
        IpAddr::V6(_) => paapeos_core::exposure::Network::parse(&format!("{address}/64"))
            .map_or_else(|| address.to_string(), |network| network.to_string()),
    }
}

/// Says once in the log that `peer` forwards for others and is not listed:
/// everybody behind it counts as one place and is shown with its address.
fn unlisted_proxy(peer: IpAddr) {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        eprintln!(
            "paapeos-web: {peer} sends X-Forwarded-For and is not in [server] trusted_proxies: whoever comes through it is shown, and counted, as {peer}. List it there if it is your reverse proxy"
        );
    });
}

/// Whom a chain of trusted reverse proxies names in `X-Forwarded-For`.
#[derive(Debug, PartialEq, Eq)]
enum Forwarded {
    /// The rightmost entry that is not one of the proxies: what the first of
    /// them saw. What is further left was written by the client itself.
    For(IpAddr),
    /// That entry is not an address.
    Unreadable,
    /// The proxies name nobody but themselves.
    Nobody,
}

fn forwarded_client(headers: &HeaderMap, proxies: &[paapeos_core::exposure::Network]) -> Forwarded {
    let values: Vec<_> = headers.get_all("x-forwarded-for").iter().collect();
    for value in values.into_iter().rev() {
        let Ok(value) = value.to_str() else {
            return Forwarded::Unreadable;
        };
        for entry in value.rsplit(',') {
            let Ok(address) = entry.trim().parse::<IpAddr>() else {
                return Forwarded::Unreadable;
            };
            let address = address.to_canonical();
            if !proxies.iter().any(|proxy| proxy.contains(address)) {
                return Forwarded::For(address);
            }
        }
    }
    Forwarded::Nobody
}

fn user_agent(headers: &HeaderMap) -> &str {
    headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

/// Whether the page is read in the browser of a phone with Android, and not in
/// a window that an application there holds (`wv`).
pub(crate) fn phone_browser(headers: &HeaderMap) -> bool {
    let agent = user_agent(headers);
    reader(headers) == Some(Reader::Android) && agent.contains("Mobile") && !agent.contains("; wv")
}

/// What a page is read on, as far as its browser says: `None` when that is
/// no device an application is made for. A new iPad says it is a Mac.
pub(crate) fn reader(headers: &HeaderMap) -> Option<Reader> {
    let agent = user_agent(headers);
    let says = |word: &str| agent.contains(word);
    if says("Android") {
        Some(Reader::Android)
    } else if says("iPad") {
        Some(Reader::IPad)
    } else if says("iPhone") || says("iPod") {
        Some(Reader::IPhone)
    } else if says("Macintosh") {
        Some(Reader::Mac)
    } else if says("Windows NT") {
        Some(Reader::Windows)
    } else if says("Tizen") || says("Web0S") || says("SMART-TV") {
        // Televisions, which run Linux and install nothing of these.
        None
    } else if says("Linux") {
        Some(if says("aarch64") || says("armv") {
            Reader::LinuxArm
        } else {
            Reader::Linux
        })
    } else {
        None
    }
}

/// Whether `base` is an address only this computer reaches itself at.
pub(crate) fn is_this_computer(base: &str) -> bool {
    base.parse::<axum::http::Uri>().is_ok_and(|uri| {
        uri.host().is_some_and(|host| {
            host == "localhost"
                || host
                    .trim_matches(['[', ']'])
                    .parse::<IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        })
    })
}

/// The approval link, with the user code in it for a link or a QR code.
fn approval_links(base: &str, user_code: &str) -> (String, String) {
    let uri = format!("{base}{APPROVE_PATH}");
    let complete = format!("{uri}?code={user_code}");
    (uri, complete)
}

// ---------------------------------------------------------------- the API

/// What a program sends to ask for a code. A `client_id` (RFC 8628 §3.1)
/// is accepted and ignored: every client is public.
#[derive(Deserialize)]
pub(crate) struct CodeForm {
    /// The program's own short name for the device, such as
    /// `paapeos 0.10 · linux`; kept to 40 plain characters.
    #[serde(default)]
    device_name: String,
    /// The name a person typed on the device, for whom it asks; nothing for
    /// a program that acts for whoever approves it. It proves nothing.
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
pub(crate) struct TokenForm {
    #[serde(default)]
    grant_type: String,
    #[serde(default)]
    device_code: String,
}

/// A refusal as RFC 8628 and RFC 6749 §5.2 write it.
fn refusal(status: StatusCode, error: DeviceRefusal, description: &str) -> Response {
    let body = DeviceRefusalBody {
        error,
        error_description: description.to_string(),
        mismatch: false,
    };
    (status, Json(body)).into_response()
}

fn refusal_of(error: &DeviceLoginError) -> Response {
    match error {
        DeviceLoginError::Refused(DeviceError::NotAllowed(_)) => refusal(
            StatusCode::FORBIDDEN,
            DeviceRefusal::AccessDenied,
            &error.to_string(),
        ),
        DeviceLoginError::Refused(DeviceError::NotFound) => refusal(
            StatusCode::NOT_FOUND,
            DeviceRefusal::InvalidGrant,
            "no matching device request",
        ),
        DeviceLoginError::Refused(DeviceError::TooMany { retry_after }) => {
            let mut response = refusal(
                StatusCode::TOO_MANY_REQUESTS,
                DeviceRefusal::TooManyRequests,
                &error.to_string(),
            );
            if let Ok(value) = HeaderValue::from_str(&retry_after.as_secs().max(1).to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
            response
        }
        DeviceLoginError::Refused(DeviceError::Full)
        | DeviceLoginError::Sessions(SessionError::TooMany { .. }) => refusal(
            StatusCode::TOO_MANY_REQUESTS,
            DeviceRefusal::TooManyRequests,
            &error.to_string(),
        ),
        _ => refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            DeviceRefusal::TemporarilyUnavailable,
            &error.to_string(),
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Invite {
    /// With `role`, a device of the operator's own.
    name: Option<String>,
    role: Option<Role>,
    /// A person of the roster instead: the device signs in as them, with
    /// their role (ADR 44).
    person: Option<String>,
}

/// The address an invitation's link starts with, or the key of the text
/// that says why none can be made: devices must be remembered, and the
/// link must reach this server over HTTPS (or this computer).
fn invitation_base(state: &Shared, headers: &HeaderMap) -> Result<String, &'static str> {
    if !state.auth.remembers() {
        return Err("device.invite_unremembered");
    }
    let base = base_url(state, headers);
    let https = base
        .parse::<axum::http::Uri>()
        .is_ok_and(|uri| uri.scheme_str() == Some("https"));
    if https || is_this_computer(&base) {
        Ok(base)
    } else {
        Err("device.invite_needs_https")
    }
}

/// `POST /api/v1/device/invite`: an operator, with their own token, makes
/// a single-use link for one device. The ticket goes in the link's
/// fragment (`/device/enrol#<ticket>`), which a browser keeps to itself:
/// it reaches no server, proxy log or `Referer`.
pub(crate) async fn api_invite(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    request: Request,
) -> Response {
    let (from, _) = origin_of(&state, &request);
    let headers = request.headers().clone();
    let Some(token) = crate::bearer_token(&headers) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let invalid = |description: &str| {
        refusal(
            StatusCode::BAD_REQUEST,
            DeviceRefusal::InvalidRequest,
            description,
        )
    };
    let shape = "send {\"name\": ..., \"role\": ...} or {\"person\": ...}";
    let Ok(Json(form)) = Json::<Invite>::from_request(request, &state).await else {
        return invalid(shape);
    };
    let own = match (&form.person, &form.name, form.role) {
        (Some(_), None, None) => None,
        (None, Some(name), Some(role)) => {
            let device = device_hint(name);
            if device.is_empty() || device != name.trim() || !role.for_people() {
                return invalid(
                    "choose a plain device name of up to 40 characters and a human role",
                );
            }
            Some((device, role))
        }
        _ => return invalid(shape),
    };
    let base = match invitation_base(&state, &headers) {
        Ok(base) => base,
        Err("device.invite_unremembered") => {
            return refusal(
                StatusCode::SERVICE_UNAVAILABLE,
                DeviceRefusal::TemporarilyUnavailable,
                "remembered devices require a configured state path",
            )
        }
        Err(_) => return invalid("set server.public_url to the HTTPS address used by the device"),
    };
    let made = match own {
        Some((device, role)) => state.auth.invite_device(&token, &from, device, role).await,
        None => {
            let person = form.person.as_deref().unwrap_or_default().trim();
            let made = state
                .auth
                .invite_person_with_token(&token, &from, person)
                .await;
            if let Err(error) = &made {
                let actor = caller.principal.as_ref();
                let actor = actor.map_or("unknown", |principal| principal.name.as_str());
                state.auth.admit_refused(actor, person, error).await;
            }
            made
        }
    };
    match made {
        Ok((ticket, id, lifetime)) => Json(paapeos_core::session::DeviceInvitation {
            url: format!("{base}{ENROL_PATH}#{ticket}"),
            id,
            expires_in: lifetime,
        })
        .into_response(),
        Err(error) => refusal_of(&error),
    }
}

/// Where an operator invites a person's device by QR code.
pub(crate) const INVITE_PATH: &str = "/device/invite";

#[derive(Deserialize)]
pub(crate) struct InviteQuery {
    #[serde(default, rename = "for")]
    person: String,
}

#[derive(Deserialize)]
pub(crate) struct InviteForm {
    #[serde(default)]
    person: String,
    #[serde(default)]
    csrf: String,
}

/// The person of the roster named `name`, with their role.
fn roster_person(state: &Shared, name: &str) -> Option<Principal> {
    state.auth.roster().role(name).map(|role| Principal {
        name: name.to_string(),
        role,
    })
}

/// The approver's provider session, when theirs is a browser's one.
pub(super) async fn provider_of(
    state: &Shared,
    caller: &Caller,
) -> Option<(String, ProviderSession)> {
    match (&caller.session, state.auth.sso_name()) {
        (Some(id), Some(name)) if caller.via == Via::Session => state
            .auth
            .provider_session(id, time::now_unix())
            .await
            .map(|session| (name.to_string(), session)),
        _ => None,
    }
}

fn invite_view(cx: &views::Ctx<'_>, status: StatusCode, view: &InviteView) -> Response {
    (status, page(views::device_invite(cx, view))).into_response()
}

/// `GET /device/invite?for=<name>`: what inviting that person's device
/// does, and its button. It makes nothing.
pub(crate) async fn invite_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(query): Query<InviteQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let Some(principal) = &caller.principal else {
        return Redirect::to("/login?next=/device/invite").into_response();
    };
    if !principal.role.may_act() {
        return invite_view(
            &cx,
            StatusCode::FORBIDDEN,
            &InviteView::Problem("device.invite_operator_only"),
        );
    }
    let Some(person) = roster_person(&state, query.person.trim()) else {
        return invite_view(
            &cx,
            StatusCode::NOT_FOUND,
            &InviteView::Problem("device.invite_no_person"),
        );
    };
    if let Err(key) = invitation_base(&state, &headers) {
        return invite_view(&cx, StatusCode::OK, &InviteView::Problem(key));
    }
    invite_view(
        &cx,
        StatusCode::OK,
        &InviteView::Ask {
            person: &person,
            may_invite: caller.via == Via::Session,
        },
    )
}

/// `POST /device/invite`: makes the invitation, for a browser session that
/// sends its CSRF token, and shows its QR code once, with its link when it is
/// a member's (ADR 86). The page is never stored.
pub(crate) async fn invite_make(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(form): Form<InviteForm>,
) -> Response {
    let session_ok =
        caller.via == Via::Session && same_origin(&headers) && caller.csrf_matches(&form.csrf);
    let (Some(principal), Some(session), true) =
        (caller.principal.clone(), caller.session.clone(), session_ok)
    else {
        // Without its person the page has no form to try again with.
        let back = format!(
            "{INVITE_PATH}?for={}",
            crate::percent_encode(form.person.trim())
        );
        return crate::controllers::pages::expired(&state, &caller, &headers, &back);
    };
    let cx = state.ctx(&headers, &caller, None);
    let problem = |status, key| invite_view(&cx, status, &InviteView::Problem(key));
    if !principal.role.may_act() {
        return problem(StatusCode::FORBIDDEN, "device.invite_operator_only");
    }
    let Some(person) = roster_person(&state, form.person.trim()) else {
        return problem(StatusCode::NOT_FOUND, "device.invite_no_person");
    };
    let base = match invitation_base(&state, &headers) {
        Ok(base) => base,
        Err(key) => return problem(StatusCode::SERVICE_UNAVAILABLE, key),
    };
    let made = state
        .auth
        .invite_person_with_session(&principal, &session, &person.name, false)
        .await;
    if let Err(error) = &made {
        state
            .auth
            .admit_refused(&principal.name, &person.name, error)
            .await;
    }
    match made {
        Ok((ticket, _, lifetime)) => invite_view(
            &cx,
            StatusCode::OK,
            &InviteView::Made {
                person: &person,
                link: format!("{base}{ENROL_PATH}#{ticket}"),
                lifetime,
                trust: own_authority(&state).await.then(|| format!("{base}/trust")),
            },
        ),
        Err(DeviceLoginError::Refused(DeviceError::FirstDay(day))) => invite_view(
            &cx,
            StatusCode::FORBIDDEN,
            &InviteView::Said(first_day_words(&cx, day)),
        ),
        Err(DeviceLoginError::Refused(DeviceError::NotAllowed(_))) => {
            problem(StatusCode::FORBIDDEN, "device.invite_operator_only")
        }
        Err(DeviceLoginError::Refused(DeviceError::Full)) => {
            problem(StatusCode::TOO_MANY_REQUESTS, "device.invite_full")
        }
        Err(_) => problem(StatusCode::SERVICE_UNAVAILABLE, "device.unavailable"),
    }
}

/// The page an invitation's link opens.
pub(crate) const ENROL_PATH: &str = "/device/enrol";

/// What redeems an invitation: its ticket, in the body only.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Redemption {
    #[serde(default)]
    ticket: String,
}

/// Who is redeeming, for the audit log: what will hold the session, the
/// rough name of the device and its address (the trusted-proxy rule).
fn redeemer(state: &Shared, request: &Request, kind: SessionKind) -> Redeemer {
    Redeemer {
        kind,
        device: device_label(user_agent(request.headers())),
        from: origin_of(state, request).0,
    }
}

/// `POST /api/v1/device/enrol`: a program redeems an invitation for a
/// credential of its own.
pub(crate) async fn api_enrol(State(state): State<Shared>, request: Request) -> Response {
    let by = redeemer(&state, &request, SessionKind::Device);
    let Ok(Json(form)) = Json::<Redemption>::from_request(request, &state).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let notice = admission_notice(&state);
    match state
        .auth
        .enrol_device(&form.ticket, &by, notice.as_ref())
        .await
    {
        Ok((Collected::Credential(credential), let_in)) => {
            tell_of_enrolment(&state, let_in.as_ref()).await;
            Json(credential).into_response()
        }
        Err(DeviceLoginError::Refused(DeviceError::NotFound)) | Ok(_) => refusal(
            StatusCode::GONE,
            DeviceRefusal::InvalidGrant,
            "invitation invalid or expired",
        ),
        Err(error) => refusal_of(&error),
    }
}

#[derive(Deserialize)]
pub(crate) struct EnrolQuery {
    /// Present when the page's script found the invitation over.
    #[serde(default)]
    over: Option<String>,
}

/// `GET /device/enrol`: the page an invitation's link opens. The server
/// never sees the ticket here: it is in the link's fragment. The page is
/// the same for every invitation, so it spends nothing and tells nothing,
/// and a link preview, a mail scanner or a browser's prefetch that fetches
/// it leaves the invitation for the person. Its script copies the fragment
/// into the form and takes it off the address; the button posts it.
pub(crate) async fn enrol(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(query): Query<EnrolQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    if caller.principal.is_some() {
        return enrol_page(&state, &cx, StatusCode::CONFLICT, &EnrolView::SignedIn);
    }
    // The script comes back here when the ticket is no longer good.
    let view = if query.over.is_some() {
        EnrolView::Gone
    } else {
        EnrolView::Offer
    };
    page(known::enrol(
        &cx,
        &view,
        own_authority(&state).await,
        state.auth.ways(false),
    ))
}

/// Whether the house has a certificate authority of its own: a device that
/// does not know it warns before every page (ADR 33). Public already, on
/// `/trust`.
pub(crate) async fn own_authority(state: &Shared) -> bool {
    state.service.house_authority().await.is_some()
}

fn enrol_page(
    state: &Shared,
    cx: &views::Ctx<'_>,
    status: StatusCode,
    view: &EnrolView,
) -> Response {
    let ways = state.auth.ways(false);
    (status, page(known::enrol(cx, view, false, ways))).into_response()
}

/// Whether a browser's request comes from a page of this site: its
/// `Origin`, when it sends one, names this host, and its
/// `Sec-Fetch-Site`, when it sends one, says `same-origin`.
pub(crate) fn from_this_site(headers: &HeaderMap) -> bool {
    same_origin(headers)
        && headers
            .get("sec-fetch-site")
            .and_then(|value| value.to_str().ok())
            .is_none_or(|site| site == "same-origin")
}

/// `POST /device/enrol`: the button of that page, from this site, with the
/// ticket in its body. It spends the invitation and signs this browser
/// in. An unknown, spent or expired ticket gets the same answer.
pub(crate) async fn enrol_redeem(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    if !from_this_site(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let cx = state.ctx(&headers, &caller, None);
    if caller.principal.is_some() {
        return enrol_page(&state, &cx, StatusCode::CONFLICT, &EnrolView::SignedIn);
    }
    let by = redeemer(&state, &request, SessionKind::Browser);
    let ticket = match Form::<Redemption>::from_request(request, &state).await {
        Ok(Form(form)) => form.ticket,
        Err(_) => String::new(),
    };
    let notice = admission_notice(&state);
    match state
        .auth
        .enrol_device(ticket.trim(), &by, notice.as_ref())
        .await
    {
        Ok((Collected::Cookie(cookie), let_in)) => {
            tell_of_enrolment(&state, let_in.as_ref()).await;
            let old = crate::session_cookie(&headers);
            state.auth.replace_session(&caller, old).await;
            let to = crate::reach::sent(&landing_of(&state, &cookie, "/").await);
            with_cookie(Redirect::to(&to).into_response(), &cookie.header())
        }
        Err(DeviceLoginError::Refused(DeviceError::NotFound)) | Ok(_) => {
            enrol_page(&state, &cx, StatusCode::GONE, &EnrolView::Gone)
        }
        Err(_) => enrol_page(
            &state,
            &cx,
            StatusCode::SERVICE_UNAVAILABLE,
            &EnrolView::Unavailable,
        ),
    }
}

/// Where a live invitation downloads the Android application.
pub(crate) const ENROL_APP_PATH: &str = "/device/enrol/app";

/// What asks for the application: the ticket, in the body only, and which
/// of the Android files.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ApplicationForm {
    #[serde(default)]
    ticket: String,
    #[serde(default)]
    platform: String,
}

/// `POST /device/enrol/app`: the kept Android application, for whoever
/// holds a live invitation (ADR 59), who is not signed in yet. It spends
/// and records nothing: the invitation still signs the phone in. A ticket
/// that is not live, a request from another site, another file and a house
/// that keeps none all get the same page, so it tells nothing. Too many
/// tries from one address are refused before the ticket is looked at.
pub(crate) async fn enrol_app(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    let cx = state.ctx(&headers, &caller, None);
    let refused = || enrol_page(&state, &cx, StatusCode::GONE, &EnrolView::NoApplication);
    if !from_this_site(&headers) {
        return refused();
    }
    let place = origin_of(&state, &request).1;
    let form = match Form::<ApplicationForm>::from_request(request, &state).await {
        Ok(Form(form)) => form,
        Err(_) => ApplicationForm::default(),
    };
    match state.auth.invited(form.ticket.trim(), &place).await {
        Some(true) if form.platform.starts_with(ANDROID_PLATFORMS) => {
            super::updates::send_program(&state, ANDROID_KEY, &form.platform)
                .await
                .unwrap_or_else(|_| refused())
        }
        Some(_) => refused(),
        None => enrol_page(&state, &cx, StatusCode::TOO_MANY_REQUESTS, &EnrolView::Busy),
    }
}

/// Where whoever a browser session just opened belongs to goes: `next`, or
/// their home; first to choose a password, when they have none (ADR 89).
async fn landing_of(state: &Shared, cookie: &SessionCookie, next: &str) -> String {
    match state.auth.resume(&cookie.value, time::now_unix()).await {
        Some(session) => {
            let home = crate::landing(state, session.principal.clone(), "/");
            let to = crate::landing(state, session.principal.clone(), next);
            let first_day = session.first_day;
            crate::controllers::password::first(state, &session.principal, first_day, &home, to)
                .await
        }
        None => next.to_string(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Approval {
    code: String,
    role: Option<Role>,
    #[serde(default)]
    remember: bool,
    name: Option<String>,
    /// A person of the roster to let the device in for (ADR 44): it then
    /// signs in as them, with their role, and `role` and `name` are not
    /// read.
    person: Option<String>,
    /// What a program reads of the approver's own things (ADR 52); nothing
    /// when absent.
    #[serde(default)]
    reads: Vec<Own>,
}

/// `POST /api/v1/device/approve`: a person approves a waiting device with
/// their personal token; where they approved from is their address. With
/// `person`, an operator lets it in for that person of the roster.
pub(crate) async fn api_approve(State(state): State<Shared>, request: Request) -> Response {
    let (from, _) = origin_of(&state, &request);
    let Some(token) = crate::bearer_token(request.headers()) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let Ok(Json(form)) = Json::<Approval>::from_request(request, &state).await else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let decided = match form.person.as_deref().map(str::trim) {
        Some(person) if !person.is_empty() => {
            let notice = admission_notice(&state);
            let admitted = if form.reads.is_empty() {
                state
                    .auth
                    .admit_with_token(
                        &token,
                        &from,
                        person,
                        &form.code,
                        form.remember,
                        notice.as_ref(),
                    )
                    .await
            } else {
                Err(DeviceLoginError::Refused(DeviceError::NotAllowed(
                    crate::auth::NOT_ANOTHERS.to_string(),
                )))
            };
            match admitted {
                Ok(admitted) => Ok(Some(admitted)),
                Err(error) => {
                    let actor = state.auth.verify(&token).or(state
                        .auth
                        .verify_credential(&token, time::now_unix())
                        .await
                        .ok()
                        .flatten()
                        .map(|verified| verified.principal));
                    state
                        .auth
                        .admit_refused(
                            actor
                                .as_ref()
                                .map_or("unknown", |principal| principal.name.as_str()),
                            person,
                            &error,
                        )
                        .await;
                    Err(error)
                }
            }
        }
        _ => {
            state
                .auth
                .approve_with_token(
                    &token,
                    &from,
                    &form.code,
                    crate::auth::Asked {
                        role: form.role,
                        remember: form.remember,
                        name: form.name.as_deref(),
                        reads: form.reads,
                    },
                )
                .await
        }
    };
    match decided {
        Ok(admitted) => {
            if let Some(one) = admitted {
                let shown = state
                    .auth
                    .shown_name(paapeos_core::credentials::holder(&one.person));
                tell_of_admission(&state, &shown, &one.by, &one.device, &one.approval).await;
            }
            Json(serde_json::json!({"approved":true})).into_response()
        }
        Err(error) => refusal_of(&error),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Lookup {
    code: String,
}

/// `POST /api/v1/device/lookup`: what waits with a user code (what asks,
/// from where and when), for a person with their personal token to see
/// before approving it, as the page `/device` shows it. The code travels
/// in the body; a lookup counts against the same limit as on the page.
pub(crate) async fn api_lookup(
    State(state): State<Shared>,
    headers: HeaderMap,
    body: Result<Json<Lookup>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Some(token) = crate::bearer_token(&headers) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let Ok(Json(form)) = body else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match state.auth.lookup_with_token(&token, &form.code).await {
        Ok(Some(waiting)) => Json(DeviceAsking {
            user_code: paapeos_app::device_login::normalize_user_code(&form.code)
                .map(|code| paapeos_app::device_login::format_user_code(&code))
                .unwrap_or_default(),
            kind: waiting.kind,
            device: waiting.device,
            from: waiting.from,
            requested_at: time::rfc3339(waiting.requested_at),
            expires_at: time::rfc3339(waiting.expires_at),
        })
        .into_response(),
        Ok(None) => refusal(
            StatusCode::NOT_FOUND,
            DeviceRefusal::InvalidGrant,
            "no matching device request",
        ),
        Err(error) => refusal_of(&error),
    }
}

/// `POST /api/v1/device/code`: a program asks to sign in.
pub(crate) async fn api_code(State(state): State<Shared>, request: Request) -> Response {
    let (from, place) = origin_of(&state, &request);
    let inside = inside_of(&state, request.headers(), peer_in(&request));
    let headers = request.headers().clone();
    let form = match Form::<CodeForm>::from_request(request, &state).await {
        Ok(Form(form)) => form,
        Err(rejection) => {
            return refusal(
                StatusCode::BAD_REQUEST,
                DeviceRefusal::InvalidRequest,
                &rejection.body_text(),
            )
        }
    };
    let name = request_name(&form.name).unwrap_or_default();
    let mut device = device_hint(&form.device_name);
    if device.is_empty() {
        device = device_label(user_agent(&headers));
    }
    let now = time::now_unix();
    let code = match state
        .auth
        .request_device(
            NewAsk {
                kind: SessionKind::Device,
                device: device.clone(),
                from: from.clone(),
                place,
                inside,
                name: name.clone(),
                by_server: false,
                marker: None,
            },
            now,
        )
        .await
    {
        Ok(code) => code,
        Err(error) => return refusal_of(&error),
    };
    let id = code.device_code.split('.').next().unwrap_or_default();
    tell_of_request(&state, id, &device, &from, &name).await;
    let (verification_uri, complete) = approval_links(&base_url(&state, &headers), &code.user_code);
    let qr_svg = qr::svg(&complete, "QR code of the approval link");
    Json(DeviceAuthorization {
        device_code: code.device_code,
        user_code: code.user_code,
        verification_code: Some(code.verification),
        verification_uri,
        verification_uri_complete: complete,
        expires_in: code.expires_in,
        interval: code.interval,
        qr_svg,
    })
    .into_response()
}

/// `POST /api/v1/device/token`: a program collects its credential once a
/// person approved it.
pub(crate) async fn api_token(
    State(state): State<Shared>,
    Form(form): Form<TokenForm>,
) -> Response {
    if form.grant_type != DEVICE_GRANT {
        return refusal(
            StatusCode::BAD_REQUEST,
            DeviceRefusal::UnsupportedGrantType,
            &format!("grant_type must be {DEVICE_GRANT}"),
        );
    }
    if form.device_code.is_empty() {
        return refusal(
            StatusCode::BAD_REQUEST,
            DeviceRefusal::InvalidRequest,
            "device_code is missing",
        );
    }
    let collected = state
        .auth
        .collect_device(&form.device_code, SessionKind::Device, time::now_unix())
        .await;
    let (error, description) = match collected {
        Ok(Collected::Credential(credential)) => return Json(credential).into_response(),
        Ok(Collected::Waiting | Collected::Founding) => (
            DeviceRefusal::AuthorizationPending,
            "nobody approved or denied the request yet",
        ),
        Ok(Collected::SlowDown { .. }) => (
            DeviceRefusal::SlowDown,
            "polled too soon: wait five seconds more between polls",
        ),
        Ok(Collected::Denied) => (DeviceRefusal::AccessDenied, "a person denied the request"),
        Ok(Collected::Mismatch) => {
            let body = DeviceRefusalBody {
                error: DeviceRefusal::AccessDenied,
                error_description:
                    "the verification code given does not match: the request is ended".to_string(),
                mismatch: true,
            };
            return (StatusCode::BAD_REQUEST, Json(body)).into_response();
        }
        Ok(Collected::Undone) => (
            DeviceRefusal::AccessDenied,
            "the approval was undone before this device collected it",
        ),
        Ok(Collected::Expired) => (
            DeviceRefusal::ExpiredToken,
            "the request expired: ask for a new code",
        ),
        Ok(Collected::Invalid | Collected::Cookie(_)) => (
            DeviceRefusal::InvalidGrant,
            "not a device code this server handed out, or already used",
        ),
        Err(error) => return refusal_of(&error),
    };
    refusal(StatusCode::BAD_REQUEST, error, description)
}

// ------------------------------------------ the new device, in a browser

/// What the waiting page's cookie holds: the device code, the user code,
/// which the page shows again on every look, and the page to go to once
/// approved.
#[derive(Debug, PartialEq, Eq)]
struct WaitingCookie {
    device_code: String,
    /// In two groups.
    user_code: String,
    /// A page of this site.
    next: String,
}

/// The longest address kept in the cookie, which browsers keep up to 4096
/// bytes; a longer one is the home. The address of a page of an application
/// (ADR 85) is encoded twice.
const NEXT_LIMIT: usize = 3072;

impl WaitingCookie {
    fn write(code: &DeviceCode, next: &str) -> String {
        let mut next = crate::percent_encode(next);
        if next.len() > NEXT_LIMIT {
            next = "/".to_string();
        }
        format!(
            "{}.{}.{next}",
            code.device_code,
            code.user_code.replace('-', "")
        )
    }

    fn read(value: &str) -> Option<WaitingCookie> {
        // `<id>.<secret>.<user code>.<next>`, and `next` may hold dots.
        let mut parts = value.splitn(4, '.');
        let (id, secret) = (parts.next()?, parts.next()?);
        let user_code = paapeos_app::device_login::normalize_user_code(parts.next()?)?;
        let next = percent_encoding::percent_decode_str(parts.next()?)
            .decode_utf8()
            .ok()?;
        Some(WaitingCookie {
            device_code: format!("{id}.{secret}"),
            user_code: paapeos_app::device_login::format_user_code(&user_code),
            next: crate::safe_local_path(&next),
        })
    }

    fn of(headers: &HeaderMap) -> Option<WaitingCookie> {
        cookie_value(headers, DEVICE_LOGIN_COOKIE).and_then(WaitingCookie::read)
    }
}

pub(crate) fn with_cookie(mut response: Response, cookie: &str) -> Response {
    if let Ok(value) = HeaderValue::from_str(cookie) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    response
}

/// `response` to a browser that came in by itself: a request it made before
/// is withdrawn, or the approvers would be asked for a device that is in.
pub(crate) async fn no_longer_waits(
    state: &Shared,
    headers: &HeaderMap,
    response: Response,
) -> Response {
    let Some(waiting) = WaitingCookie::of(headers) else {
        return response;
    };
    withdraw(state, &waiting).await;
    with_cookie(response, &SessionCookie::clear_device_login())
}

async fn withdraw(state: &Shared, waiting: &WaitingCookie) {
    let withdrawn = state.auth.withdraw_device(&waiting.device_code).await;
    if withdrawn.is_err() {
        // It ends by itself in some minutes; this browser is done.
        eprintln!("paapeos-web: a device sign-in given up could not be recorded");
    }
}

/// Whether this browser waits with a request already, asked for the server's
/// own command (`by_server`) or not.
pub(crate) async fn waits_with(state: &Shared, headers: &HeaderMap, by_server: bool) -> bool {
    match WaitingCookie::of(headers) {
        Some(waiting) => state
            .auth
            .asking(&waiting.device_code)
            .await
            .is_some_and(|asking| asking.by_server == by_server),
        None => false,
    }
}

#[derive(Default, Deserialize)]
pub(crate) struct WaitingQuery {
    /// Present to show the lines of every kind of installation.
    #[serde(default)]
    every: Option<String>,
}

/// `GET /login/device`: the page of a browser that waits to be let in. It
/// looks whether it was, and shows its code until then; without a request
/// under way it is the sign-in page.
pub(crate) async fn waiting_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    Query(query): Query<WaitingQuery>,
    request: Request,
) -> Response {
    let headers = request.headers();
    let cx = state.ctx(headers, &caller, None);
    let Some(waiting) = WaitingCookie::of(headers) else {
        let inside = inside_of(&state, headers, peer_in(&request));
        // The page of a request that ended, loaded again.
        let with = match state.auth.takes_passwords() {
            true => With::Any,
            false => With::Device,
        };
        let page_of = Entrance {
            next: "/",
            with,
            ..Entrance::default()
        };
        return page(entrance(&state, &caller, headers, inside, page_of).await);
    };
    let WaitingCookie {
        device_code,
        user_code,
        next,
    } = waiting;
    let now = time::now_unix();
    let inside = inside_of(&state, headers, peer_in(&request));
    let origin = origin_of(&state, &request);
    // Read before it is collected, which forgets a request that ended.
    let asking = state.auth.asking(&device_code).await;
    let asked = state.auth.asked_as(&device_code).await;
    let collected = state
        .auth
        .collect_device(&device_code, SessionKind::Browser, now)
        .await;
    let ended = |how| {
        let (name, by_server) = asked
            .as_ref()
            .map_or(("", false), |(name, by_server)| (name.as_str(), *by_server));
        let over = Over {
            how,
            name,
            next: &next,
            by_server,
            ways: state.auth.ways(inside),
        };
        with_cookie(
            page(gate_view::ended(&cx, &over)),
            &SessionCookie::clear_device_login(),
        )
    };
    match collected {
        // The page of a command stays while somebody goes to run it: with a
        // new code, and without telling the approvers once more.
        Ok(Collected::Expired) if runs_a_command(&state, asked.as_ref()) => {
            match renew(&state, headers, origin, inside, now).await {
                Ok(code) => {
                    let value = WaitingCookie::write(&code, &next);
                    with_cookie(
                        Redirect::to(crate::auth::DEVICE_LOGIN_PATH).into_response(),
                        &SessionCookie::device_login(&value, code.expires_in),
                    )
                }
                Err(DeviceLoginError::Refused(DeviceError::TooMany { retry_after })) => {
                    ended(Ended::TooMany(retry_after))
                }
                Err(_) => ended(Ended::Expired),
            }
        }
        Ok(Collected::Cookie(session)) => {
            let old = crate::session_cookie(headers);
            let_in(&state, &caller, old, &session, &next).await
        }
        Ok(Collected::Founding) if state.auth.in_setup() => {
            page(gate_view::administrator(&cx, "", None))
        }
        // Another administrator came first: nobody is made one here any more.
        Ok(Collected::Founding) => ended(Ended::Expired),
        Ok(Collected::Waiting | Collected::SlowDown { .. }) => {
            // Asked again too soon only waits longer for the next look.
            let refresh = match collected {
                Ok(Collected::SlowDown { interval, .. }) => interval,
                _ => paapeos_app::device_login::INTERVAL,
            };
            let Some(asking) = &asking else {
                return ended(Ended::Expired);
            };
            let (_, complete) = approval_links(&base_url(&state, headers), &user_code);
            let qr = qr::svg(&complete, cx.t("wait.qr_label"));
            page(gate_view::waiting(
                &cx,
                &Wait {
                    asking,
                    setup: state
                        .auth
                        .in_setup()
                        .then(|| state.auth.has_administrator()),
                    lines: state.auth.command_lines(),
                    every: query.every.is_some(),
                    qr: qr.as_deref(),
                    refresh: refresh + PAGE_MARGIN,
                    ways: state.auth.ways(inside),
                    next: &next,
                },
            ))
        }
        Ok(Collected::Denied) => ended(Ended::Refused),
        Ok(Collected::Mismatch) => ended(Ended::Mismatch),
        Ok(Collected::Undone) => ended(Ended::Removed),
        Ok(Collected::Expired | Collected::Invalid | Collected::Credential(_)) => {
            ended(Ended::Expired)
        }
        Err(DeviceLoginError::Refused(DeviceError::TooMany { retry_after })) => {
            ended(Ended::TooMany(retry_after))
        }
        Err(_) => ended(Ended::Unavailable),
    }
}

/// Whether the request that `asked` says how it was made is answered by the
/// server's own command: it was asked for, or no administrator ever came.
fn runs_a_command(state: &Shared, asked: Option<&(String, bool)>) -> bool {
    asked.is_some_and(|(_, by_server)| *by_server || state.auth.in_setup())
}

/// Asks again for a browser whose page shows the server's own command.
async fn renew(
    state: &Shared,
    headers: &HeaderMap,
    (from, place): (String, String),
    inside: bool,
    now: u64,
) -> Result<DeviceCode, DeviceLoginError> {
    let ask = NewAsk {
        kind: SessionKind::Browser,
        device: device_label(user_agent(headers)),
        from,
        place,
        inside,
        name: String::new(),
        by_server: !state.auth.in_setup(),
        marker: None,
    };
    state.auth.request_device(ask, now).await
}

/// The browser is in: its new session, in the place of the one it had, which
/// would stay valid, out of the owner's sight, for whoever copied it.
async fn let_in(
    state: &Shared,
    caller: &Caller,
    old: Option<&str>,
    session: &SessionCookie,
    next: &str,
) -> Response {
    state.auth.replace_session(caller, old).await;
    let to = crate::reach::sent(&landing_of(state, session, next).await);
    let response = with_cookie(Redirect::to(&to).into_response(), &session.header());
    with_cookie(response, &SessionCookie::clear_device_login())
}

/// `GET /login/device/state`: how this browser's request stands, for the
/// script of its page. It is no poll: nothing is collected or counted.
pub(crate) async fn waiting_state(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let asking: Option<Asking> = match WaitingCookie::of(&headers) {
        Some(waiting) => state.auth.asking(&waiting.device_code).await,
        None => None,
    };
    let now = match &asking {
        Some(asking) => Wait::state(asking),
        // Read by the home of a device whose approval was undone.
        None if state.auth.was_undone(&headers).await => "removed",
        None => "none",
    };
    Json(serde_json::json!({ "state": now })).into_response()
}

/// What the page of a browser that asks sends.
#[derive(Default, Deserialize)]
pub(crate) struct StartForm {
    /// The page to go to once approved.
    #[serde(default)]
    next: String,
    /// The person's name.
    #[serde(default)]
    name: String,
    /// Present to be approved with the server's own command.
    #[serde(default)]
    server: Option<String>,
    /// Present on the waiting page's "Notify again".
    #[serde(default)]
    again: Option<String>,
    /// Present on the waiting page's "Cancel".
    #[serde(default)]
    cancel: Option<String>,
    /// The marker of the "Add device" whose address was opened (ADR 86).
    #[serde(default)]
    add: String,
}

/// `POST /login/device`: a browser asks to be let in, tells the approvers
/// again, or gives up. One that waits already is shown its code again:
/// pressing the button twice leaves nothing behind. Only from this site.
pub(crate) async fn start(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    if !from_this_site(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let (from, place) = origin_of(&state, &request);
    let inside = inside_of(&state, &headers, peer_in(&request));
    let form = match Form::<StartForm>::from_request(request, &state).await {
        Ok(Form(form)) => form,
        Err(_) => StartForm::default(),
    };
    let by_server = form.server.is_some();
    let waiting_page = || Redirect::to(crate::auth::DEVICE_LOGIN_PATH).into_response();
    if let Some(waiting) = WaitingCookie::of(&headers) {
        let asking = state.auth.asking(&waiting.device_code).await;
        let other_way = asking
            .as_ref()
            .is_some_and(|asking| asking.undecided && asking.by_server != by_server);
        if form.again.is_some() {
            if let Some(request) = state.auth.tell_again(&waiting.device_code).await {
                let Waiting {
                    id,
                    device,
                    from,
                    name,
                    ..
                } = &request;
                tell_of_request(&state, id, device, from, name).await;
            }
            return waiting_page();
        }
        if form.cancel.is_some() || other_way {
            withdraw(&state, &waiting).await;
        }
        if form.cancel.is_some() {
            let to = format!("/login?next={}", crate::percent_encode(&waiting.next));
            return with_cookie(
                Redirect::to(&to).into_response(),
                &SessionCookie::clear_device_login(),
            );
        }
        if !other_way && asking.is_some() {
            return waiting_page();
        }
    }
    if form.cancel.is_some() || form.again.is_some() {
        return Redirect::to("/login").into_response();
    }
    let next = crate::safe_local_path(&form.next);
    let setup = state.auth.in_setup();
    // Whose "Add device" it opened says the user; nothing is typed.
    let owner = state.auth.offer_of(form.add.trim()).filter(|_| !setup);
    let marker = owner.is_some().then(|| form.add.trim().to_string());
    let name = owner.or_else(|| request_name(&form.name));
    if (name.is_none() && !by_server && !setup) || (setup && !state.auth.remembers()) {
        let page_of = Entrance {
            next: &next,
            with: if setup { With::Any } else { With::Device },
            wrong: (!setup).then_some("end.name"),
            name: form.name.trim(),
            ..Entrance::default()
        };
        let markup = entrance(&state, &caller, &headers, inside, page_of).await;
        return (StatusCode::BAD_REQUEST, page(markup)).into_response();
    }
    let ask = NewAsk {
        kind: SessionKind::Browser,
        device: device_label(user_agent(&headers)),
        from,
        place,
        inside,
        name: name.unwrap_or_default(),
        by_server,
        marker,
    };
    let (device, from, name) = (ask.device.clone(), ask.from.clone(), ask.name.clone());
    // The new device is not told whose address it read.
    let shown = if ask.marker.is_some() {
        String::new()
    } else {
        name.clone()
    };
    match state.auth.request_device(ask, time::now_unix()).await {
        Ok(code) => {
            if !setup {
                let id = code.device_code.split('.').next().unwrap_or_default();
                tell_of_request(&state, id, &device, &from, &name).await;
            }
            let value = WaitingCookie::write(&code, &next);
            let cookie = SessionCookie::device_login(&value, code.expires_in);
            let to = crate::reach::sent(crate::auth::DEVICE_LOGIN_PATH);
            with_cookie(Redirect::to(&to).into_response(), &cookie)
        }
        Err(error) => {
            let (status, how) = match error {
                DeviceLoginError::Refused(DeviceError::TooMany { retry_after }) => {
                    (StatusCode::TOO_MANY_REQUESTS, Ended::TooMany(retry_after))
                }
                DeviceLoginError::Refused(DeviceError::Taken) => {
                    (StatusCode::CONFLICT, Ended::Taken)
                }
                _ => (StatusCode::SERVICE_UNAVAILABLE, Ended::Unavailable),
            };
            let cx = state.ctx(&headers, &caller, None);
            let over = Over {
                how,
                name: &shown,
                next: &next,
                by_server,
                ways: state.auth.ways(inside),
            };
            let markup = gate_view::ended(&cx, &over);
            (status, page(markup)).into_response()
        }
    }
}

/// Tells who may answer that a device asks: every administrator, and the
/// person whose name was typed. The asking device is told of neither. A
/// notice that cannot be kept stops nothing: `/device` lists the request.
async fn tell_of_request(state: &Shared, id: &str, device: &str, from: &str, name: &str) {
    let Some(notifier) = state.service.notifier() else {
        return;
    };
    // What a reader is told is written from the parts, in their language;
    // this sentence is for a client that reads the event as it is stored.
    let lang = state.server.default_lang;
    let shown = match device {
        "" => state.i18n.t(lang, "approve.unknown"),
        device => device,
    };
    let notice = EventKind::DeviceAsking {
        text: state
            .i18n
            .t(lang, "approve.told")
            .replace("{device}", shown)
            .replace("{from}", if from.is_empty() { "?" } else { from }),
        device: device.to_string(),
        from: from.to_string(),
        request: Some(id.to_string()),
        over: false,
    };
    let now = time::now_unix();
    let mut told = notifier.tell_operators(notice.clone(), now).await;
    let roster = state.auth.roster();
    let named = roster.called(name).filter(|person| !person.role.may_act());
    if let Some(person) = named.filter(|_| !name.is_empty()) {
        told = told.and(
            notifier
                .device_admitted(&person.name, person.generation, notice, now)
                .await
                .map(|_| ()),
        );
    }
    if told.is_err() {
        eprintln!("paapeos-web: a request to sign in could not be put among the notifications");
    }
}

/// Tells every administrator of an invitation that was used.
async fn tell_of_enrolment(state: &Shared, let_in: Option<&LetIn>) {
    if let Some(one) = let_in {
        let approval = &one.approval;
        let shown = state.auth.shown_name(&one.name);
        tell_of_admission(state, &shown, &approval.by, &one.device, &approval.id).await;
    }
}

/// Tells every administrator who was let in, by whom and on what device;
/// `approval` is what undoes it (ADR 86).
pub(crate) async fn tell_of_admission(
    state: &Shared,
    person: &str,
    by: &str,
    device: &str,
    approval: &str,
) {
    let Some(notifier) = state.service.notifier() else {
        return;
    };
    let lang = state.server.default_lang;
    let notice = EventKind::DeviceAdmitted {
        subject: state.i18n.t(lang, "approve.done").to_string(),
        text: state
            .i18n
            .t(lang, "approve.let_in")
            .replace("{person}", person)
            .replace("{by}", by)
            .replace("{device}", device),
        by: by.to_string(),
        device: device.to_string(),
        from: by.to_string(),
        approval: Some(approval.to_string()),
        person: Some(person.to_string()),
    };
    if notifier
        .tell_operators(notice, time::now_unix())
        .await
        .is_err()
    {
        eprintln!("paapeos-web: an approval could not be put among the notifications");
    }
}

/// Where the first administrator gives a name.
pub(crate) const ADMINISTRATOR_PATH: &str = "/login/administrator";

#[derive(Default, Deserialize)]
pub(crate) struct AdministratorForm {
    #[serde(default)]
    name: String,
}

/// `POST /login/administrator`: the browser the server's own command let in
/// gives its name, which makes the first administrator and opens their
/// session. Only from this site, and only for that browser.
pub(crate) async fn administrator(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    if !from_this_site(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let form = match Form::<AdministratorForm>::from_request(request, &state).await {
        Ok(Form(form)) => form,
        Err(_) => AdministratorForm::default(),
    };
    let Some(waiting) = WaitingCookie::of(&headers) else {
        return Redirect::to("/login").into_response();
    };
    let _turn = state.auth.turn_to_found().await;
    if !state.auth.founding(&waiting.device_code).await {
        // Over, or never let in: its own page says which.
        return Redirect::to(crate::auth::DEVICE_LOGIN_PATH).into_response();
    }
    let cx = state.ctx(&headers, &caller, None);
    let again = |status, key| {
        let markup = gate_view::administrator(&cx, form.name.trim(), Some(key));
        (status, page(markup)).into_response()
    };
    let Some(name) = request_name(&form.name) else {
        return again(StatusCode::BAD_REQUEST, "end.name");
    };
    let server = Principal {
        name: paapeos_app::device_login::SERVER.to_string(),
        role: Role::Operator,
    };
    let made = match state.service.settings() {
        Some(settings) => settings
            .admit_person(&server, &name, Role::Operator, true)
            .await
            .map_err(|error| error.to_string()),
        None => Err("this server keeps no settings".to_string()),
    };
    let collected = match made {
        Ok(person) => state.auth.founded(&waiting.device_code, &person).await,
        Err(error) => {
            eprintln!("paapeos-web: the first administrator could not be created: {error}");
            return again(StatusCode::SERVICE_UNAVAILABLE, "setup.not_created");
        }
    };
    match collected {
        Ok(Collected::Cookie(session)) => {
            let old = crate::session_cookie(&headers);
            let_in(&state, &caller, old, &session, &waiting.next).await
        }
        // The approval is kept: its page collects it.
        _ => Redirect::to(crate::auth::DEVICE_LOGIN_PATH).into_response(),
    }
}

// --------------------------------------------- the device that approves

#[derive(Deserialize)]
pub(crate) struct CodeQuery {
    /// The user code of the approval link, or the id of a request that was
    /// listed.
    #[serde(default)]
    code: Option<String>,
    /// Let the device in for this person (ADR 44); operators only.
    #[serde(default, rename = "for")]
    person: Option<String>,
    /// Present to change what the request is approved as.
    #[serde(default)]
    change: Option<String>,
    #[serde(flatten)]
    set: Set,
}

/// What an approver set for a request, in the address of its page and in the
/// form that answers it.
#[derive(Default, Deserialize)]
pub(crate) struct Set {
    /// `me`, `new` or `person:<name>`.
    #[serde(default)]
    who: String,
    #[serde(default)]
    role: String,
    /// `today` for a session that is not remembered.
    #[serde(default)]
    term: String,
    /// A program's name: it acts as `<approver>/<name>` (ADR 22).
    #[serde(default)]
    name: String,
    /// What of the approver's own things a program reads (ADR 52).
    #[serde(flatten)]
    reads: Ticked,
}

#[derive(Deserialize)]
pub(crate) struct DecideForm {
    #[serde(default)]
    code: String,
    /// `deny`, or `approve` with the code typed.
    #[serde(default)]
    decision: String,
    #[serde(default)]
    csrf: String,
    /// The verification code chosen among the three.
    #[serde(default)]
    choice: String,
    /// The verification code typed.
    #[serde(default)]
    typed: String,
    /// Present when an approval just given is taken back.
    #[serde(default)]
    undo: Option<String>,
    #[serde(flatten)]
    set: Set,
}

/// The boxes of a form for what a program reads of one's own, each present
/// when ticked. One field each: a form repeats no name.
#[derive(Default, Deserialize)]
pub(crate) struct Ticked {
    #[serde(default)]
    reads_messages: Option<String>,
    #[serde(default)]
    reads_photos: Option<String>,
    #[serde(default)]
    reads_study: Option<String>,
    #[serde(default)]
    reads_files: Option<String>,
    #[serde(default)]
    reads_apps: Option<String>,
}

impl Ticked {
    pub(crate) fn reads(&self) -> Vec<Own> {
        Own::ALL
            .into_iter()
            .filter(|own| {
                match own {
                    Own::Messages => &self.reads_messages,
                    Own::Photos => &self.reads_photos,
                    Own::Study => &self.reads_study,
                    Own::Files => &self.reads_files,
                    Own::Apps => &self.reads_apps,
                    Own::Unknown => &None,
                }
                .is_some()
            })
            .collect()
    }
}

/// What a request is approved as unless its approver says otherwise, with
/// what they said (`set`): the person whose name was typed when they exist,
/// a new one otherwise, and the approver for a program, which types none.
///
/// # Errors
///
/// The text that says why what was set cannot be granted: never as if
/// nothing had been set, which could let the device in as the approver.
fn access_of(
    state: &Shared,
    approver: &Principal,
    waiting: &Waiting,
    set: &Set,
) -> Result<Access, (StatusCode, &'static str)> {
    let roster = state.auth.roster();
    let program = waiting.kind == SessionKind::Device;
    let by_name = || {
        if waiting.name.is_empty() || state.auth.means(&waiting.name, approver) {
            return For::Me;
        }
        match roster.called(&waiting.name) {
            Some(person) => For::Person(person.name.clone()),
            None => For::New,
        }
    };
    let operator = approver.role.may_act();
    let whom = match For::read(&set.who) {
        Some(For::Person(name)) if name == approver.name => For::Me,
        Some(For::Person(_) | For::New) if !operator => {
            return Err((StatusCode::FORBIDDEN, "device.person_operator_only"))
        }
        Some(For::Person(name)) if roster.get(&name).is_none() => {
            return Err((StatusCode::NOT_FOUND, "device.invite_no_person"))
        }
        Some(For::New) if waiting.name.is_empty() => {
            return Err((StatusCode::NOT_FOUND, "device.invite_no_person"))
        }
        Some(whom) => whom,
        None if operator => by_name(),
        // Anybody else only lets in a device of their own.
        None => For::Me,
    };
    let own = match &whom {
        For::Me if program => approver.role.min(Role::Viewer),
        For::Me => approver.role,
        For::New => Role::Member,
        For::Person(name) => roster.role(name).unwrap_or(Role::Member),
    };
    let most = match &whom {
        For::Person(_) => own,
        For::Me | For::New => approver.role,
    };
    let role = match set.role.as_str() {
        "member" => Role::Member,
        "viewer" => Role::Viewer,
        "operator" => Role::Operator,
        _ => own,
    };
    if role > approver.role {
        return Err((StatusCode::FORBIDDEN, "device.not_allowed"));
    }
    let mine = whom == For::Me;
    Ok(Access {
        whom,
        role: role.min(most),
        today: set.term == "today",
        program: if program {
            set.name.trim().to_string()
        } else {
            String::new()
        },
        reads: if program && mine {
            set.reads.reads()
        } else {
            Vec::new()
        },
    })
}

/// Whether what was let in may be the application of the very phone that
/// approves: it says it is the client for phones, and the approver reads on
/// Android. Both are only said, and nothing but a button depends on it.
fn application_here(headers: &HeaderMap, given: &Given) -> bool {
    given.kind == SessionKind::Device
        && given.device == PHONE_CLIENT
        && reader(headers) == Some(Reader::Android)
}

/// The package of the client for phones (`packaging/android`).
const PHONE_PACKAGE: &str = "org.paapeos.android";

/// The address with which the phone's browser brings the application back to
/// the front. It names the package and carries nothing. A phone without it, or
/// with one older than this address, goes to the server's home at `base`
/// instead of looking for the package elsewhere.
fn back_to_application(base: &str) -> String {
    let home = crate::percent_encode(base).replace('/', "%2F");
    format!(
        "intent:#Intent;action={PHONE_PACKAGE}.OPEN;package={PHONE_PACKAGE};\
         S.browser_fallback_url={home};end"
    )
}

/// Whether a request approved as `access` is answered by choosing its code.
fn chosen_among(waiting: &Waiting, access: &Access) -> bool {
    may_choose(waiting.choices.is_some(), access.role, whom_of(access))
}

/// What a device let in today may not do yet, and until when.
pub(crate) fn first_day_words(cx: &views::Ctx<'_>, day: FirstDay) -> String {
    let until = time::rfc3339(day.until());
    cx.t("devices.first_day").replace(
        "{time}",
        &paapeos_core::presentation::format::timestamp(&until),
    )
}

/// How the use case names whom a request is approved for.
fn whom_of(access: &Access) -> Whom {
    match access.whom {
        For::Me => Whom::Approver,
        For::New => Whom::New,
        For::Person(_) => Whom::Another,
    }
}

/// What the approval page says when a request could not be looked up or
/// answered.
fn approval_problem(cx: &views::Ctx<'_>, error: &DeviceLoginError, back: &str) -> Response {
    let (status, why) = match error {
        DeviceLoginError::Refused(DeviceError::TooMany { retry_after }) => (
            StatusCode::TOO_MANY_REQUESTS,
            views::wait_text(cx, *retry_after),
        ),
        DeviceLoginError::Refused(DeviceError::NotAllowed(_)) => (
            StatusCode::FORBIDDEN,
            cx.t("device.not_allowed").to_string(),
        ),
        DeviceLoginError::Refused(DeviceError::FirstDay(day)) => {
            (StatusCode::FORBIDDEN, first_day_words(cx, *day))
        }
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            cx.t("device.unavailable").to_string(),
        ),
    };
    let view = Answered::Problem(why, back.to_string());
    (status, page(gate_view::answered(cx, &view))).into_response()
}

/// `GET /device`: what waits for this approver, one request at a time: the
/// one `code` names, or the newest. It changes nothing.
pub(crate) async fn approve_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(mut query): Query<CodeQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let code = query.code.unwrap_or_default().trim().to_string();
    let Some(approver) = caller.principal.clone() else {
        return Redirect::to("/login?next=/device").into_response();
    };
    let person = query.person.as_deref().map(str::trim);
    let cannot = |(status, key): (StatusCode, &'static str)| {
        let view = Answered::Problem(cx.t(key).to_string(), APPROVE_PATH.to_string());
        (status, page(gate_view::answered(&cx, &view))).into_response()
    };
    if let Some(name) = person.filter(|name| !name.is_empty()) {
        if !approver.role.may_act() {
            return cannot((StatusCode::FORBIDDEN, "device.person_operator_only"));
        }
        if roster_person(&state, name).is_none() {
            return cannot((StatusCode::NOT_FOUND, "device.invite_no_person"));
        }
        if query.set.who.is_empty() {
            query.set.who = For::Person(name.to_string()).slug();
        }
    }
    let listed = state.auth.requests_for(&approver).await;
    let known = listed
        .iter()
        .position(|request| request.id == code)
        .or_else(|| (code.is_empty() && !listed.is_empty()).then_some(0));
    let waiting = match known {
        Some(index) => listed[index].clone(),
        None if code.is_empty() => return page(gate_view::no_request(&cx, false, person)),
        // Not listed for them: whoever has its user code was given it.
        None => match state.auth.lookup_device(&approver, &code).await {
            Ok(Some(waiting)) => waiting,
            Ok(None) => {
                let markup = gate_view::no_request(&cx, true, person);
                return (StatusCode::NOT_FOUND, page(markup)).into_response();
            }
            Err(error) => return approval_problem(&cx, &error, APPROVE_PATH),
        },
    };
    let access = match access_of(&state, &approver, &waiting, &query.set) {
        Ok(access) => access,
        Err(wrong) => return cannot(wrong),
    };
    let next = listed
        .iter()
        .position(|request| request.id == waiting.id)
        .map_or(0, |index| index + 1);
    let more: Vec<&Waiting> = listed
        .iter()
        .cycle()
        .skip(next)
        .take(listed.len())
        .filter(|request| request.id != waiting.id)
        .collect();
    let people: Vec<(String, String)> = state
        .auth
        .roster()
        .people()
        .map(|person| (person.name.clone(), person.shown().to_string()))
        .collect();
    let authority = state.service.house_authority().await;
    let request = gate_view::Request {
        choose: chosen_among(&waiting, &access),
        waiting: &waiting,
        access: &access,
        approver: &approver,
        people: &people,
        more: more.first().map(|next| (more.len(), next.id.as_str())),
        may_answer: caller.via == Via::Session,
        fingerprint: authority
            .as_ref()
            .map(|authority| authority.fingerprint.as_str()),
    };
    page(if query.change.is_some() && request.may_answer {
        gate_view::change(&cx, &request)
    } else {
        gate_view::request(&cx, &request)
    })
}

/// Why a request was not approved by an answer.
enum Unanswered {
    /// It waits no more.
    Missing,
    /// The code was another's: the request is ended.
    Wrong,
    /// This device answers nobody, as its holder wants.
    Never,
    /// What was set cannot be granted: the text that says why.
    Cannot(StatusCode, &'static str),
    /// The new person could not be created.
    NotAdded,
    /// Anything else.
    Refused(DeviceLoginError),
}

/// What an answer let in.
struct Given {
    /// What names the approval, to undo it.
    approval: String,
    /// The name people read.
    shown: String,
    role: Role,
    kind: SessionKind,
    device: String,
}

/// Takes the one answer of `approver`, on the browser session `session`, to
/// the request `code` names, approved as `set` says: the page `/device` and
/// the shell's sheet both come here. What it is approved as is worked out
/// again: they only say what the approver set.
async fn give(
    state: &Shared,
    approver: &Principal,
    session: &str,
    code: &str,
    answer: &Answer,
    set: &Set,
) -> Result<Given, Unanswered> {
    if state.auth.never_approves(session).await {
        return Err(Unanswered::Never);
    }
    let waiting = state
        .auth
        .answered_device(approver, code)
        .await
        .map_err(Unanswered::Refused)?
        .ok_or(Unanswered::Missing)?;
    let access = access_of(state, approver, &waiting, set)
        .map_err(|(status, key)| Unanswered::Cannot(status, key))?;
    let of = |error| match error {
        DeviceLoginError::Refused(DeviceError::Mismatch) => Unanswered::Wrong,
        DeviceLoginError::Refused(DeviceError::NotFound) => Unanswered::Missing,
        error => Unanswered::Refused(error),
    };
    let whom = whom_of(&access);
    state
        .auth
        .answer_device(approver, session, &waiting.id, answer, access.role, whom)
        .await
        .map_err(of)?;
    // From here on the request is this approver's to decide, or to give back.
    let person = match &access.whom {
        For::Me => None,
        For::Person(name) => Some(name.clone()),
        For::New => match add_person(state, approver, &waiting.name, access.role).await {
            Ok(name) => Some(name),
            Err(error) => {
                eprintln!("paapeos-web: a person could not be added by an approval: {error}");
                state.auth.undecided_device(approver, &waiting.id).await;
                return Err(Unanswered::NotAdded);
            }
        },
    };
    let made = access.whom == For::New;
    let notice = admission_notice(state);
    let decided = state
        .auth
        .decide_device(
            approver,
            session,
            &waiting.id,
            Decision::Approve {
                role: access.role,
                remember: !access.today && state.auth.remembers(),
                reads: access.reads.clone(),
            },
            crate::auth::Named {
                program: Some(access.program.as_str()),
                person: person.as_deref(),
                made,
                notice: notice.as_ref(),
            },
        )
        .await;
    if let Err(error) = decided {
        state.auth.undecided_device(approver, &waiting.id).await;
        if let Some(person) = &person {
            state
                .auth
                .admit_refused(&approver.name, person, &error)
                .await;
            if made {
                take_out(state, approver, person, access.role).await;
            }
        }
        return Err(of(error));
    }
    let who = person.unwrap_or_else(|| approver.name.clone());
    let shown = state.auth.shown_name(&who);
    tell_of_admission(state, &shown, &approver.name, &waiting.device, &waiting.id).await;
    Ok(Given {
        approval: waiting.id,
        shown,
        role: access.role,
        kind: waiting.kind,
        device: waiting.device,
    })
}

/// Adds the person called `shown`, with `role`, for `by`; returns the name
/// they are recorded with.
async fn add_person(
    state: &Shared,
    by: &Principal,
    shown: &str,
    role: Role,
) -> Result<String, String> {
    match state.service.settings() {
        Some(settings) => settings
            .admit_person(by, shown, role, false)
            .await
            .map_err(|error| error.to_string()),
        None => Err("this server keeps no settings".to_string()),
    }
}

/// Takes out the person `name`, whom an approval or an invitation of an
/// operator created, unless something else here is theirs. A device let in
/// today takes out a member alone (ADR 86): anybody else stays, with no device.
async fn take_out(state: &Shared, by: &Principal, name: &str, role: Role) {
    let may = by.role.may_act() && (!role.may_read() || FirstDay::over().is_ok());
    if !may || !state.auth.has_nothing_else(name, role).await {
        return;
    }
    let Some(settings) = state.service.settings() else {
        return;
    };
    if let Err(error) = settings.remove_admitted(by, name).await {
        eprintln!("paapeos-web: a person added by an approval could not be taken out: {error}");
    }
}

/// Undoes the approval `id` for `by` (ADR 86), with what came of it: the
/// device is out, and so is every person that one of these approvals created,
/// unless something else here is theirs. Returns what it was, with the name
/// people read.
pub(crate) async fn undo(
    state: &Shared,
    by: &Principal,
    id: &str,
) -> Result<Option<(LetIn, String)>, SessionError> {
    let mut lost = Vec::new();
    let undone = state.auth.undo(by, id, &mut lost).await;
    let mut done = None;
    if let Ok(Some(undone)) = &undone {
        // Read before they may be gone.
        done = Some(state.auth.shown_name(&undone.one.name));
        for (name, role) in &undone.made {
            take_out(state, by, name, *role).await;
        }
    }
    // Whoever is still a user, also when the rest could not be undone.
    for one in &lost {
        let by = &state.auth.shown_name(&by.name);
        let device = &one.device;
        match one.what {
            LostWhat::Password => {
                tell_of_password(state, &one.user, Changed::Undone { by, device }).await;
            }
            LostWhat::SecondFactor => {
                tell_of_second_factor(state, &one.user, Done::Undone { by, device }).await;
            }
        }
    }
    Ok(undone?.map(|undone| undone.one).zip(done))
}

/// `POST /device`: the one answer to a request, for a browser session that
/// sends its CSRF token, from this site; or an approval undone.
pub(crate) async fn decide(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(form): Form<DecideForm>,
) -> Response {
    let session_ok =
        caller.via == Via::Session && from_this_site(&headers) && caller.csrf_matches(&form.csrf);
    let back = gate_view::request_path(form.code.trim());
    let (Some(approver), Some(session), true) =
        (caller.principal.clone(), caller.session.clone(), session_ok)
    else {
        return crate::controllers::pages::expired(&state, &caller, &headers, &back);
    };
    let cx = state.ctx(&headers, &caller, None);
    let answered = |status: StatusCode, view: &Answered<'_>| {
        (status, page(gate_view::answered(&cx, view))).into_response()
    };
    let missing = || {
        let markup = gate_view::no_request(&cx, true, None);
        (StatusCode::NOT_FOUND, page(markup)).into_response()
    };
    if form.undo.is_some() {
        return match undo(&state, &approver, form.code.trim()).await {
            Ok(Some(_)) => answered(StatusCode::OK, &Answered::Undone),
            Ok(None) => Redirect::to("/sessions").into_response(),
            Err(error) => approval_problem(&cx, &DeviceLoginError::Sessions(error), &back),
        };
    }
    if form.decision == "deny" {
        let denied = state
            .auth
            .decide_device(
                &approver,
                &session,
                &form.code,
                Decision::Deny,
                crate::auth::Named::default(),
            )
            .await;
        return match denied {
            Ok(_) => answered(StatusCode::OK, &Answered::Refused),
            Err(DeviceLoginError::Refused(DeviceError::NotFound)) => missing(),
            Err(error) => approval_problem(&cx, &error, &back),
        };
    }
    let answer = match (form.choice.trim(), form.typed.trim()) {
        ("", "") => return (StatusCode::BAD_REQUEST, "give the verification code").into_response(),
        ("", typed) => Answer::Typed(typed.to_string()),
        (choice, _) => Answer::Chosen(choice.to_string()),
    };
    let said = |status, key: &str| {
        let view = Answered::Problem(cx.t(key).to_string(), back.clone());
        answered(status, &view)
    };
    match give(&state, &approver, &session, &form.code, &answer, &form.set).await {
        Ok(given) => {
            let view = Answered::Approved {
                application: application_here(&headers, &given)
                    .then(|| back_to_application(&base_url(&state, &headers))),
                whom: given.shown,
                role: given.role,
                code: &given.approval,
            };
            answered(StatusCode::OK, &view)
        }
        Err(Unanswered::Missing) => missing(),
        Err(Unanswered::Wrong) => answered(StatusCode::FORBIDDEN, &Answered::Wrong),
        Err(Unanswered::Never) => said(StatusCode::FORBIDDEN, "devices.no_approve"),
        Err(Unanswered::Cannot(status, key)) => said(status, key),
        Err(Unanswered::NotAdded) => said(StatusCode::SERVICE_UNAVAILABLE, "approve.not_added"),
        Err(Unanswered::Refused(DeviceLoginError::Refused(DeviceError::NeedsProof))) => {
            // The same page, which asks for the proof in the code's place.
            let query = CodeQuery {
                code: Some(form.code),
                person: None,
                change: None,
                set: form.set,
            };
            let state = State(state.clone());
            let caller = Extension(caller.clone());
            let mut asked = approve_page(state, caller, headers.clone(), Query(query)).await;
            *asked.status_mut() = StatusCode::FORBIDDEN;
            asked
        }
        Err(Unanswered::Refused(error)) => approval_problem(&cx, &error, &back),
    }
}

/// The mandatory private notice, translated before admission. It is saved
/// before the device can collect its credentials, even with comms off.
fn admission_notice(state: &Shared) -> Option<AdmissionNotice<'_>> {
    let notifier = state.service.notifier()?;
    let lang = state.server.default_lang;
    Some(AdmissionNotice {
        notifier,
        subject: state.i18n.t(lang, "device.admitted_subject").to_string(),
        text: state.i18n.t(lang, "device.admitted_text").to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_waiting_cookie_holds_both_codes() {
        let code = DeviceCode {
            device_code: format!("{}.{}", "0".repeat(32), "a".repeat(64)),
            user_code: "BCDF-GHJK".to_string(),
            verification: "47".to_string(),
            expires_in: 600,
            interval: 5,
        };
        let next = "/sections/games?tab=a.b&q=á;x";
        let cookie = WaitingCookie::write(&code, next);
        assert!(!cookie.contains([';', ',', ' ', '"', 'á']), "{cookie}");
        assert_eq!(
            WaitingCookie::read(&cookie),
            Some(WaitingCookie {
                device_code: code.device_code.clone(),
                user_code: "BCDF-GHJK".to_string(),
                next: next.to_string(),
            })
        );
        let elsewhere = WaitingCookie::write(&code, "//elsewhere.example.org");
        assert_eq!(WaitingCookie::read(&elsewhere).unwrap().next, "/");
        let long = WaitingCookie::write(&code, &format!("/{}", "a".repeat(5000)));
        assert_eq!(WaitingCookie::read(&long).unwrap().next, "/");
        assert!(WaitingCookie::read("nothing").is_none());
        assert!(WaitingCookie::read("a.b.AEIOUAEI./").is_none());
    }

    #[test]
    fn a_browser_says_what_it_runs_on() {
        const SAFARI: &str = "AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1";
        const CHROME: &str = "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0";
        for (agent, expected) in [
            (
                format!("Mozilla/5.0 (Linux; Android 10; K) {CHROME} Mobile Safari/537.36"),
                Some(Reader::Android),
            ),
            (
                "Mozilla/5.0 (Android 14; Mobile; rv:133.0) Gecko/133.0 Firefox/133.0".into(),
                Some(Reader::Android),
            ),
            (
                format!("Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) {SAFARI} Mobile/15E148 Safari/604.1"),
                Some(Reader::IPhone),
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131.0.6778.73 Mobile/15E148 Safari/604.1".into(),
                Some(Reader::IPhone),
            ),
            (
                format!("Mozilla/5.0 (iPad; CPU OS 12_5 like Mac OS X) {SAFARI} Mobile/15E148 Safari/604.1"),
                Some(Reader::IPad),
            ),
            // A Mac, and an iPad since iPadOS 13: the same words.
            (
                format!("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) {SAFARI} Safari/605.1.15"),
                Some(Reader::Mac),
            ),
            (
                format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) {CHROME} Safari/537.36"),
                Some(Reader::Windows),
            ),
            (
                "Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0".into(),
                Some(Reader::Linux),
            ),
            (
                format!("Mozilla/5.0 (X11; Linux aarch64) {CHROME} Safari/537.36"),
                Some(Reader::LinuxArm),
            ),
            (
                format!("Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) {CHROME} Safari/537.36"),
                None,
            ),
            (
                "Mozilla/5.0 (SMART-TV; LINUX; Tizen 6.5) AppleWebKit/537.36 (KHTML, like Gecko) 85.0.4183.93/6.5 TV Safari/537.36".into(),
                None,
            ),
            ("curl/8.5.0".into(), None),
            (String::new(), None),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(header::USER_AGENT, agent.parse().unwrap());
            assert_eq!(reader(&headers), expected, "{agent}");
        }
        assert_eq!(reader(&HeaderMap::new()), None);
    }

    #[test]
    fn only_trusted_proxies_say_where_a_client_is() {
        let proxy = paapeos_core::exposure::Network::parse("192.0.2.0/29").unwrap();
        let client = |text: &str| Forwarded::For(text.parse().unwrap());
        let headers = |values: &[&str]| {
            let mut headers = HeaderMap::new();
            for value in values {
                headers.append("x-forwarded-for", value.parse().unwrap());
            }
            headers
        };
        // The client wrote an address of its own; the proxy appended the
        // one it saw: the rightmost that is not a proxy is the client.
        assert_eq!(
            forwarded_client(&headers(&["192.0.2.50, 198.51.100.7"]), &[proxy]),
            client("198.51.100.7")
        );
        assert_eq!(
            forwarded_client(
                &headers(&["198.51.100.7", "192.0.2.1, 192.0.2.2"]),
                &[proxy]
            ),
            client("198.51.100.7"),
            "proxies in the chain are skipped"
        );
        assert_eq!(
            forwarded_client(&headers(&["192.0.2.1"]), &[proxy]),
            Forwarded::Nobody
        );
        // A word of the client's own does not hide the address the proxy saw.
        assert_eq!(
            forwarded_client(&headers(&["unknown, 198.51.100.7"]), &[proxy]),
            client("198.51.100.7")
        );
        assert_eq!(
            forwarded_client(&headers(&["198.51.100.7, unknown"]), &[proxy]),
            Forwarded::Unreadable
        );
        assert_eq!(forwarded_client(&headers(&[]), &[proxy]), Forwarded::Nobody);
    }

    #[test]
    fn an_ipv6_client_is_counted_by_its_network() {
        let one = counted("2001:db8:0:1::1".parse().unwrap());
        assert_eq!(one, counted("2001:db8:0:1:ffff::9".parse().unwrap()));
        assert_ne!(one, counted("2001:db8:0:2::1".parse().unwrap()));
        assert_eq!(counted("192.0.2.7".parse().unwrap()), "192.0.2.7");
    }

    #[test]
    fn links_name_the_approval_page_and_carry_only_the_user_code() {
        let (uri, complete) = approval_links("https://paapeos.example.org", "BCDF-GHJK");
        assert_eq!(uri, "https://paapeos.example.org/device");
        assert_eq!(
            complete,
            "https://paapeos.example.org/device?code=BCDF-GHJK"
        );
    }
}
