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

use crate::auth::{
    device_hint, device_label, Caller, Collected, DeviceCode, DeviceLoginError, ProviderSession,
    SessionCookie, Via, DEVICE_LOGIN_COOKIE,
};
use crate::views::{self, ApproveView, DeviceProblem, EnrolView, InviteView, Refused};
use crate::{cookie_value, page, qr, same_origin, Shared};
use axum::extract::{ConnectInfo, FromRequest, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Form, Json};
use paapeos_app::device_login::Redeemer;
use paapeos_app::device_login::{AdmissionNotice, Decision, DeviceError};
use paapeos_app::screens::programs::{Reader, ANDROID_KEY, ANDROID_PLATFORMS};
use paapeos_app::sessions::SessionError;
use paapeos_app::sso::Confirm;
use paapeos_core::model::{time, Principal, Role};
use paapeos_core::people::Own;
use paapeos_core::session::{
    DeviceAsking, DeviceAuthorization, DeviceRefusal, DeviceRefusalBody, SessionKind,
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
fn origin_of(state: &Shared, request: &Request) -> (String, String) {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0);
    place_of(state, request.headers(), peer)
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
    (
        status,
        Json(DeviceRefusalBody {
            error,
            error_description: description.to_string(),
        }),
    )
        .into_response()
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
    /// The operator's token, typed again.
    #[serde(default)]
    token: String,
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
/// does, and the form that asks for the operator's proof. It makes nothing.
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
            provider: provider_of(&state, &caller).await,
            may_invite: caller.via == Via::Session,
            refused: false,
        },
    )
}

/// `POST /device/invite`: makes the invitation, for a browser session that
/// sends its CSRF token and its holder's own proof, and shows its link and
/// QR code once. The page is never stored.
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
        .invite_person_with_session(&principal, &session, &form.token, &person.name)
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
                person: &person.name,
                link: format!("{base}{ENROL_PATH}#{ticket}"),
                expires_at: time::now_unix().saturating_add(lifetime),
                trust: own_authority(&state).await.then(|| format!("{base}/trust")),
            },
        ),
        Err(DeviceLoginError::Refused(DeviceError::NotAllowed(_))) => invite_view(
            &cx,
            StatusCode::FORBIDDEN,
            &InviteView::Ask {
                person: &person,
                provider: provider_of(&state, &caller).await,
                may_invite: true,
                refused: true,
            },
        ),
        Err(DeviceLoginError::Refused(DeviceError::TooMany { retry_after })) => invite_view(
            &cx,
            StatusCode::TOO_MANY_REQUESTS,
            &InviteView::TooMany(retry_after),
        ),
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
        Ok(Collected::Credential(credential)) => Json(credential).into_response(),
        Err(DeviceLoginError::Refused(DeviceError::NotFound)) | Ok(_) => refusal(
            StatusCode::GONE,
            DeviceRefusal::InvalidGrant,
            "invitation invalid or expired",
        ),
        Err(error) => refusal_of(&error),
    }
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
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    if caller.principal.is_some() {
        return enrol_page(&state, &cx, StatusCode::CONFLICT, &signed_in(&headers));
    }
    enrol_page_of(
        &state,
        &cx,
        StatusCode::OK,
        &EnrolView::Offer,
        own_authority(&state).await,
    )
}

/// Whether the house has a certificate authority of its own: a device that
/// does not know it warns before every page (ADR 33). Public already, on
/// `/trust`.
pub(crate) async fn own_authority(state: &Shared) -> bool {
    state.service.house_authority().await.is_some()
}

/// The view of a browser that is signed in already.
fn signed_in(headers: &HeaderMap) -> EnrolView {
    EnrolView::SignedIn {
        from_browser: reader(headers).is_some_and(Reader::installs_from_browser),
    }
}

fn enrol_page(
    state: &Shared,
    cx: &views::Ctx<'_>,
    status: StatusCode,
    view: &EnrolView,
) -> Response {
    enrol_page_of(state, cx, status, view, false)
}

fn enrol_page_of(
    state: &Shared,
    cx: &views::Ctx<'_>,
    status: StatusCode,
    view: &EnrolView,
    own_authority: bool,
) -> Response {
    // The picture is a wallpaper of the shell, served only with it.
    let picture = state.server.shell;
    (
        status,
        page(views::device_enrol(cx, view, picture, own_authority)),
    )
        .into_response()
}

/// Whether a browser's request comes from a page of this site: its
/// `Origin`, when it sends one, names this host, and its
/// `Sec-Fetch-Site`, when it sends one, says `same-origin`.
fn from_this_site(headers: &HeaderMap) -> bool {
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
        return enrol_page(&state, &cx, StatusCode::CONFLICT, &signed_in(&headers));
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
        Ok(Collected::Cookie(cookie)) => {
            let to = landing_of(&state, &cookie, "/").await;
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
/// their home.
async fn landing_of(state: &Shared, cookie: &SessionCookie, next: &str) -> String {
    match state.auth.resume(&cookie.value, time::now_unix()).await {
        Some(session) => crate::landing(state, session.principal, next),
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
                Ok(_) => Ok(()),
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
        Ok(()) => Json(serde_json::json!({"approved":true})).into_response(),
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
            user_code: waiting.user_code,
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
    let mut device = device_hint(&form.device_name);
    if device.is_empty() {
        device = device_label(user_agent(&headers));
    }
    let now = time::now_unix();
    let code = match state
        .auth
        .request_device(SessionKind::Device, device, from, place, now)
        .await
    {
        Ok(code) => code,
        Err(error) => return refusal_of(&error),
    };
    let (verification_uri, complete) = approval_links(&base_url(&state, &headers), &code.user_code);
    let qr_svg = qr::svg(&complete, "QR code of the approval link");
    Json(DeviceAuthorization {
        device_code: code.device_code,
        user_code: code.user_code,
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
        Ok(Collected::Waiting { .. }) => (
            DeviceRefusal::AuthorizationPending,
            "nobody approved or denied the request yet",
        ),
        Ok(Collected::SlowDown { .. }) => (
            DeviceRefusal::SlowDown,
            "polled too soon: wait five seconds more between polls",
        ),
        Ok(Collected::Denied) => (DeviceRefusal::AccessDenied, "a person denied the request"),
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

fn with_cookie(mut response: Response, cookie: &str) -> Response {
    if let Ok(value) = HeaderValue::from_str(cookie) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    response
}

/// `GET /login/device`: the page of a browser that signs in from another
/// device. With a request under way it looks whether it was approved, and
/// shows the code until it is; without one, a button to get a code.
pub(crate) async fn waiting_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let own = own_authority(&state).await;
    let Some(WaitingCookie {
        device_code,
        user_code,
        next,
    }) = WaitingCookie::of(&headers)
    else {
        return page(views::device_start(
            &cx,
            &state.auth,
            DeviceProblem::None,
            "/",
            own,
        ));
    };
    let now = time::now_unix();
    let collected = state
        .auth
        .collect_device(&device_code, SessionKind::Browser, now)
        .await;
    let ended = |problem| {
        with_cookie(
            page(views::device_start(&cx, &state.auth, problem, &next, own)),
            &SessionCookie::clear_device_login(),
        )
    };
    match collected {
        Ok(Collected::Cookie(session)) => {
            // The session this browser had before, if any, ends: it would
            // stay valid, out of the owner's sight, for whoever copied it.
            if let (Via::Session, Some(old)) = (caller.via, &caller.session) {
                state.auth.end_session(old).await;
            }
            let to = landing_of(&state, &session, &next).await;
            let response = with_cookie(Redirect::to(&to).into_response(), &session.header());
            with_cookie(response, &SessionCookie::clear_device_login())
        }
        Ok(Collected::Waiting { expires_at }) => {
            waiting(&state, &cx, &headers, &user_code, expires_at, None)
        }
        Ok(Collected::SlowDown {
            interval,
            expires_at,
        }) => waiting(
            &state,
            &cx,
            &headers,
            &user_code,
            expires_at,
            Some(interval),
        ),
        Ok(Collected::Denied) => ended(DeviceProblem::Denied),
        Ok(Collected::Expired | Collected::Invalid | Collected::Credential(_)) => {
            ended(DeviceProblem::Expired)
        }
        Err(DeviceLoginError::Refused(DeviceError::TooMany { .. })) => {
            ended(DeviceProblem::TooMany)
        }
        Err(_) => ended(DeviceProblem::Unavailable),
    }
}

fn waiting(
    state: &Shared,
    cx: &views::Ctx,
    headers: &HeaderMap,
    user_code: &str,
    expires_at: u64,
    interval: Option<u64>,
) -> Response {
    let (uri, complete) = approval_links(&base_url(state, headers), user_code);
    let qr = qr::svg(&complete, cx.t("device.qr_label"));
    let refresh = interval.unwrap_or(paapeos_app::device_login::INTERVAL) + PAGE_MARGIN;
    page(views::device_waiting(
        cx,
        &views::Waiting {
            user_code,
            uri: &uri,
            qr: qr.as_deref(),
            expires_at,
            refresh,
        },
    ))
}

/// What the button that asks for a code sends, and the one that gives it up.
#[derive(Default, Deserialize)]
pub(crate) struct StartForm {
    /// The page to go to once approved.
    #[serde(default)]
    next: String,
    /// Present on the waiting page's "Cancel".
    #[serde(default)]
    cancel: Option<String>,
}

/// `POST /login/device`: a browser asks for a code, or gives up the one it
/// has. One that waits already is shown its code again: pressing the button
/// twice leaves nothing behind. Only from this site.
pub(crate) async fn start(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    request: Request,
) -> Response {
    let headers = request.headers().clone();
    if !same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let (from, place) = origin_of(&state, &request);
    let form = match Form::<StartForm>::from_request(request, &state).await {
        Ok(Form(form)) => form,
        Err(_) => StartForm::default(),
    };
    if let Some(waiting) = WaitingCookie::of(&headers) {
        if form.cancel.is_some() {
            if state
                .auth
                .withdraw_device(&waiting.device_code)
                .await
                .is_err()
            {
                // It ends by itself in some minutes; this browser is done.
                eprintln!("paapeos-web: a device sign-in given up could not be recorded");
            }
            let to = format!("/login?next={}", crate::percent_encode(&waiting.next));
            return with_cookie(
                Redirect::to(&to).into_response(),
                &SessionCookie::clear_device_login(),
            );
        }
        if state.auth.device_waits(&waiting.device_code).await {
            return Redirect::to(crate::auth::DEVICE_LOGIN_PATH).into_response();
        }
    }
    if form.cancel.is_some() {
        return Redirect::to("/login").into_response();
    }
    let next = crate::safe_local_path(&form.next);
    let device = device_label(user_agent(&headers));
    let now = time::now_unix();
    match state
        .auth
        .request_device(SessionKind::Browser, device, from, place, now)
        .await
    {
        Ok(code) => {
            let value = WaitingCookie::write(&code, &next);
            let cookie = SessionCookie::device_login(&value, code.expires_in);
            with_cookie(
                Redirect::to(crate::auth::DEVICE_LOGIN_PATH).into_response(),
                &cookie,
            )
        }
        Err(error) => {
            let (status, problem) = match error {
                DeviceLoginError::Refused(DeviceError::TooMany { .. }) => {
                    (StatusCode::TOO_MANY_REQUESTS, DeviceProblem::TooMany)
                }
                _ => (StatusCode::SERVICE_UNAVAILABLE, DeviceProblem::Unavailable),
            };
            let cx = state.ctx(&headers, &caller, None);
            let own = own_authority(&state).await;
            let markup = views::device_start(&cx, &state.auth, problem, &next, own);
            (status, page(markup)).into_response()
        }
    }
}

// --------------------------------------------- the device that approves

#[derive(Deserialize)]
pub(crate) struct CodeQuery {
    #[serde(default)]
    code: Option<String>,
    /// Let the device in for this person (ADR 44); operators only.
    #[serde(default, rename = "for")]
    person: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct DecideForm {
    #[serde(default)]
    code: String,
    #[serde(default)]
    role: String,
    #[serde(default)]
    decision: String,
    #[serde(default)]
    csrf: String,
    /// The approver's token, typed again: needed to grant operator.
    #[serde(default)]
    token: String,
    /// Present when an approval just given is taken back.
    #[serde(default)]
    undo: Option<String>,
    /// Present when "Remember that device" is ticked (browsers only).
    #[serde(default)]
    remember: Option<String>,
    /// The program's name, for a program: it acts as
    /// `<approver>/<name>` (ADR 22).
    #[serde(default)]
    name: String,
    /// The person the device is let in for, when it is not the approver
    /// (ADR 44): the device gets their role.
    #[serde(default)]
    person: String,
    /// What of the approver's own things the program reads (programs
    /// only, ADR 52).
    #[serde(flatten)]
    reads: Ticked,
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

/// The approval page's address with a code in it, and the person the
/// device is let in for: what a refusal, a provider's sign-in or an ended
/// session comes back to. Neither is ever forgotten on the way: without
/// its person, the next approval would let the device in as the approver.
pub(crate) fn approve_path(code: &str, person: Option<&str>) -> String {
    let mut path = format!("{APPROVE_PATH}?code={}", crate::percent_encode(code.trim()));
    if let Some(person) = person {
        path.push_str("&for=");
        path.push_str(&crate::percent_encode(person));
    }
    path
}

/// Whom a device is let in for, when it is not the approver: nobody when
/// none is named, and the text that says why not for a name that is
/// nobody's or an approver who is no operator.
fn admitted(
    state: &Shared,
    approver: &Principal,
    name: Option<&str>,
) -> Result<Option<Principal>, (StatusCode, &'static str)> {
    let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) else {
        return Ok(None);
    };
    if !approver.role.may_act() {
        return Err((StatusCode::FORBIDDEN, "device.person_operator_only"));
    }
    roster_person(state, name)
        .map(Some)
        .ok_or((StatusCode::NOT_FOUND, "device.invite_no_person"))
}

/// The page that shows what asks with `code`, and the form to decide it:
/// drawn again with what was `refused`, when something was.
async fn confirm(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
    approver: Principal,
    code: &str,
    person: Option<Principal>,
    refused: Option<Box<Refused>>,
) -> Response {
    let cx = state.ctx(headers, caller, None);
    let name = person.as_ref().map(|person| person.name.clone());
    let found = match &refused {
        Some(_) => state.auth.refused_device(code).await,
        None => state.auth.lookup_device(&approver, code).await,
    };
    let (status, view) = match found {
        Ok(Some(waiting)) => (
            if refused.is_some() {
                StatusCode::FORBIDDEN
            } else {
                StatusCode::OK
            },
            ApproveView::Confirm {
                waiting,
                house: state
                    .service
                    .house_authority()
                    .await
                    .map(|authority| authority.fingerprint),
                approver,
                person,
                may_decide: caller.via == Via::Session,
                remembers: state.auth.remembers(),
                provider: provider_of(state, caller).await,
                refused,
            },
        ),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            ApproveView::NotFound {
                code,
                person: name.as_deref(),
            },
        ),
        Err(error) => approval_problem(&cx, &error, code, name.as_deref()),
    };
    (status, page(views::device_approve(&cx, &view))).into_response()
}

/// What the approval page says when a code could not be looked up or
/// decided, with the way back to the same request.
fn approval_problem<'a>(
    cx: &views::Ctx<'_>,
    error: &DeviceLoginError,
    code: &str,
    person: Option<&str>,
) -> (StatusCode, ApproveView<'a>) {
    let (status, why) = match error {
        DeviceLoginError::Refused(DeviceError::TooMany { retry_after }) => (
            StatusCode::TOO_MANY_REQUESTS,
            views::wait_text(cx, *retry_after),
        ),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            cx.t("device.unavailable").to_string(),
        ),
    };
    (
        status,
        ApproveView::Problem(why, approve_path(code, person)),
    )
}

/// `GET /device`: the approval page. Shows what asks with the code given,
/// and the form to approve or deny it; changes nothing.
pub(crate) async fn approve_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(query): Query<CodeQuery>,
) -> Response {
    let cx = state.ctx(&headers, &caller, None);
    let code = query.code.unwrap_or_default();
    let Some(principal) = caller.principal.clone() else {
        return Redirect::to("/login?next=/device").into_response();
    };
    let person = match admitted(&state, &principal, query.person.as_deref()) {
        Ok(person) => person,
        // Never as if nobody had been named: the device would be let in as
        // the approver.
        Err((status, key)) => {
            let view = ApproveView::Problem(cx.t(key).to_string(), APPROVE_PATH.to_string());
            return (status, page(views::device_approve(&cx, &view))).into_response();
        }
    };
    if code.trim().is_empty() {
        return page(views::device_approve(
            &cx,
            &ApproveView::Enter {
                code: "",
                person: person.as_ref().map(|p| p.name.as_str()),
            },
        ));
    }
    confirm(&state, &caller, &headers, principal, &code, person, None).await
}

/// `POST /device`: approves or denies, for a browser session that sends its
/// CSRF token, from this site.
pub(crate) async fn decide(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(form): Form<DecideForm>,
) -> Response {
    let session_ok =
        caller.via == Via::Session && same_origin(&headers) && caller.csrf_matches(&form.csrf);
    let for_person = Some(form.person.trim()).filter(|name| !name.is_empty());
    let back = approve_path(&form.code, for_person);
    let (Some(principal), Some(session), true) =
        (caller.principal.clone(), caller.session.clone(), session_ok)
    else {
        return crate::controllers::pages::expired(&state, &caller, &headers, &back);
    };
    let remember = form.remember.is_some();
    let decision = match (form.decision.as_str(), form.role.as_str()) {
        ("deny", _) => Decision::Deny,
        ("approve", "member") => Decision::Approve {
            role: Role::Member,
            remember,
            reads: form.reads.reads(),
        },
        ("approve", "viewer") => Decision::Approve {
            role: Role::Viewer,
            remember,
            reads: form.reads.reads(),
        },
        ("approve", "operator") => Decision::Approve {
            role: Role::Operator,
            remember,
            reads: form.reads.reads(),
        },
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                "choose approve or deny, and a role",
            )
                .into_response()
        }
    };
    let sent = match &decision {
        Decision::Approve { role, reads, .. } => (*role, reads.clone()),
        Decision::Deny => (Role::Viewer, Vec::new()),
    };
    let approved = matches!(decision, Decision::Approve { .. }).then_some(form.code.as_str());
    let notice = admission_notice(&state);
    let decided = state
        .auth
        .decide_device(
            &principal,
            &session,
            &form.code,
            decision,
            &form.token,
            crate::auth::Named {
                program: Some(form.name.as_str()),
                person: Some(form.person.as_str()),
                notice: notice.as_ref(),
            },
        )
        .await;
    if let Err(error) = &decided {
        if !form.person.trim().is_empty() {
            state
                .auth
                .admit_refused(&principal.name, &form.person, error)
                .await;
        }
    }
    let cx = state.ctx(&headers, &caller, None);
    let (status, view) = match decided {
        Ok(_) => (StatusCode::OK, ApproveView::Done { approved }),
        // It signed in meanwhile: there it is revoked.
        Err(DeviceLoginError::Refused(DeviceError::NotFound)) if form.undo.is_some() => {
            return Redirect::to("/sessions").into_response();
        }
        Err(DeviceLoginError::Refused(DeviceError::NotFound)) => (
            StatusCode::NOT_FOUND,
            ApproveView::NotFound {
                code: &form.code,
                person: for_person,
            },
        ),
        Err(DeviceLoginError::Refused(DeviceError::NotAllowed(_))) => {
            // The request still waits: the same form again, with what was
            // chosen and why it was refused.
            let person = match admitted(&state, &principal, for_person) {
                Ok(person) => person,
                Err((_, key)) => {
                    let view =
                        ApproveView::Problem(cx.t(key).to_string(), APPROVE_PATH.to_string());
                    let markup = views::device_approve(&cx, &view);
                    return (StatusCode::FORBIDDEN, page(markup)).into_response();
                }
            };
            let provider = provider_of(&state, &caller).await;
            let proof = provider.map(|(_, session)| session.proof);
            let why = match (&person, sent.0) {
                (Some(_), _) => "device.person_proof",
                (None, Role::Operator) if proof == Some(None) => "device.sso_no_proof",
                (None, Role::Operator) if proof == Some(Some(Confirm::Session)) => {
                    "device.sso_confirm_first"
                }
                (None, Role::Operator) if proof.is_some() => "device.not_allowed_sso",
                (None, Role::Operator) if principal.role.may_act() => "device.proof_operator",
                _ => "device.not_allowed",
            };
            let refused = Refused {
                why,
                role: sent.0,
                name: form.name.clone(),
                remember,
                reads: sent.1,
            };
            return confirm(
                &state,
                &caller,
                &headers,
                principal,
                &form.code,
                person,
                Some(Box::new(refused)),
            )
            .await;
        }
        Err(error) => approval_problem(&cx, &error, &form.code, for_person),
    };
    (status, page(views::device_approve(&cx, &view))).into_response()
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
