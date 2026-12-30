//! The answers to a reverse proxy that asks who may reach an application
//! behind it, and the page that sends a person who signed in on to that
//! application (ADR 85).
//!
//! `/forward-auth` is mounted by [`crate::router`] outside every layer that
//! answers or refuses by itself: a proxy takes any `2xx` for a yes. Only
//! [`yes`] makes one here.

use super::password::sent_as_json;
use super::sso::{moving_on, place, Peer};
use crate::auth::{Caller, Via};
use crate::controllers::pages::not_found;
use crate::{cookie_value, gate_view, page, percent_encode, Shared};
use axum::extract::{ConnectInfo, Query, RawQuery, Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{AppendHeaders, IntoResponse, Redirect, Response};
use axum::{Extension, Json};
use paapeos_app::forward_auth::{challenge_of, fits, is_random, random, Handover, Passes};
use paapeos_core::access::Subject;
use paapeos_core::forward_auth::{About, Destination, Entry, ForwardAuth};
use paapeos_core::model::{time, Principal};
use paapeos_core::ports::ProviderResult;
use paapeos_core::session::{ApplicationEntrance, ApplicationSignIn};
use serde::Deserialize;
use serde_json::json;

/// What the proxy asks.
pub(crate) const CHECK_PATH: &str = "/forward-auth";
/// Where a browser is sent to sign in for an application.
pub(crate) const CONTINUE_PATH: &str = "/login/continue";
/// The pass to one application, on its own host.
const PASS_COOKIE: &str = "__Host-paapeos_pass";
/// What ties a ticket to the browser that asked, on the application's host.
const TRY_COOKIE: &str = "__Host-paapeos_try";
/// Seconds a sign-in may take before it has to be begun again.
const TRY_FOR: u64 = 600;

/// `Set-Cookie` of a cookie of the application's own host. `Lax`, because
/// the browser comes back from paapeOS, another site.
/// Without `seconds` it goes when the browser closes.
fn cookie(name: &str, value: &str, seconds: Option<u64>) -> (HeaderName, String) {
    let lasts = seconds.map_or_else(String::new, |seconds| format!(" Max-Age={seconds};"));
    (
        header::SET_COOKIE,
        format!("{name}={value}; Path=/;{lasts} HttpOnly; Secure; SameSite=Lax"),
    )
}

/// The value of a header that came once; one that came twice says nothing.
fn only<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

/// What the proxy passes on of the browser's request. Nothing else is read
/// but the two cookies: not `Authorization`, which is the application's.
fn asked(headers: &HeaderMap) -> paapeos_core::forward_auth::Request<'_> {
    paapeos_core::forward_auth::Request {
        method: only(headers, "x-forwarded-method"),
        proto: only(headers, "x-forwarded-proto"),
        host: only(headers, "x-forwarded-host"),
        uri: only(headers, "x-forwarded-uri"),
        accept: only(headers, "accept"),
        fetch_mode: only(headers, "sec-fetch-mode"),
        fetch_dest: only(headers, "sec-fetch-dest"),
        web_socket: headers.contains_key("sec-websocket-key"),
    }
}

/// The headers of every answer to the proxy, also of the ones the router
/// gives by itself.
pub(crate) async fn never_kept(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CACHE_CONTROL, "no-store"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

/// Below `/forward-auth` there is nothing, and that is said here: a proxy
/// configured with a wrong path must not be answered by a layer that takes
/// it for something else.
pub(crate) async fn nothing_there() -> Response {
    no(StatusCode::NOT_FOUND, "not_found")
}

fn no(status: StatusCode, error: &str) -> Response {
    (status, Json(json!({ "error": error }))).into_response()
}

/// Not signed in, for whatever is not a page being opened.
fn sign_in_required(base: &str, entry: &Entry) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({
            "error": "sign_in_required",
            "sign_in": format!("{base}{CONTINUE_PATH}?to=https://{}/", entry.host),
        })),
    )
        .into_response()
}

/// What an application is told of who asks.
struct Told<'a> {
    who: &'a Principal,
    /// The name people read.
    shown: String,
    /// The first address of their accounts at the provider, when they have one.
    email: Option<String>,
}

/// The request may go on to the application, which is told who asks when
/// `told` is given.
fn yes(told: Option<Told<'_>>) -> Response {
    let mut response = StatusCode::OK.into_response();
    if let Some(Told { who, shown, email }) = told {
        let named = [
            ("remote-user", who.name.as_str()),
            ("remote-name", shown.as_str()),
            ("remote-groups", who.role.slug()),
        ];
        let email = email.as_deref().map(|email| ("remote-email", email));
        for (name, value) in named.into_iter().chain(email) {
            let value = if value.bytes().all(|c| c.is_ascii_graphic() || c == b' ') {
                HeaderValue::from_str(value)
            } else {
                HeaderValue::from_str(&percent_encode(value))
            };
            if let Ok(value) = value {
                response
                    .headers_mut()
                    .insert(HeaderName::from_static(name), value);
            }
        }
    }
    response
}

fn found(to: String) -> Response {
    (StatusCode::FOUND, [(header::LOCATION, to)]).into_response()
}

/// Where a redirect goes when it is said with a status, below.
const LOCATION_SAID: &str = "x-forward-auth-location";

/// The `auth_request` of nginx reads only 2xx, 401 and 403, and passes no
/// redirect on: with `style=status` a redirect is said with 401 and its
/// address beside, for the proxy's own configuration to send.
fn told(mut response: Response, as_status: bool) -> Response {
    if as_status && response.status() == StatusCode::FOUND {
        *response.status_mut() = StatusCode::UNAUTHORIZED;
        let headers = response.headers_mut();
        if let Some(to) = headers.remove(header::LOCATION) {
            headers.insert(HeaderName::from_static(LOCATION_SAID), to);
        }
    }
    response
}

/// What an answer needs of the server.
struct Desk<'a> {
    state: &'a Shared,
    passes: &'a Passes,
    /// `server.public_url`.
    base: String,
    pass_seconds: u64,
    now: u64,
}

impl<'a> Desk<'a> {
    /// `None` when `[forward_auth]` is not configured, or this server was
    /// put together without what it needs.
    fn of(state: &'a Shared) -> Option<(&'a ForwardAuth, Desk<'a>)> {
        let apps = state.config.forward_auth.as_ref()?;
        let desk = Desk {
            state,
            passes: state.auth.passes.as_deref()?,
            base: state.server.public_base().ok()??,
            pass_seconds: apps.pass_hours.saturating_mul(3600),
            now: time::now_unix(),
        };
        Some((apps, desk))
    }

    /// Who the pass of this request lets through to `entry`: its session
    /// lives, and they are granted the application now. For a page being
    /// opened, a pass past half its time counts as none: the page goes round
    /// unseen and gets a new one, so that one left open goes on working.
    async fn let_through(
        &self,
        entry: &Entry,
        headers: &HeaderMap,
        page: bool,
    ) -> ProviderResult<Option<Principal>> {
        let Some(pass) = cookie_value(headers, PASS_COOKIE) else {
            return Ok(None);
        };
        let lasts = if page {
            self.pass_seconds / 2
        } else {
            self.pass_seconds
        };
        let pass = self.passes.read(pass, &entry.host, self.now).await?;
        let Some(pass) = pass.filter(|pass| pass.age < lasts) else {
            return Ok(None);
        };
        let who = self.state.auth.behind_a_pass(&pass.session, self.now).await;
        Ok(who
            .map(|(who, _)| who)
            .filter(|who| granted(self.state, who, entry)))
    }

    /// Where a browser goes to sign in for `to`.
    fn sign_in(&self, to: &str, with: &str) -> String {
        format!(
            "{}{CONTINUE_PATH}?to={}&{with}",
            self.base,
            percent_encode(to)
        )
    }

    async fn answer(
        &self,
        apps: &ForwardAuth,
        peer: Peer,
        headers: &HeaderMap,
        as_status: bool,
    ) -> ProviderResult<Response> {
        let request = asked(headers);
        Ok(match apps.about(&request) {
            About::UnknownHost => no(StatusCode::FORBIDDEN, "unknown_host"),
            About::Insecure {
                entry,
                back: Some(back),
            } => told(found(Destination { entry, back }.address()), as_status),
            About::Insecure { entry, back: None } => sign_in_required(&self.base, entry),
            About::Enter { entry, query } if request.method == Some("GET") => {
                self.enter(entry, query, peer, headers).await?
            }
            About::Enter { .. } | About::Reserved => no(StatusCode::NOT_FOUND, "not_found"),
            About::Skipped => yes(None),
            About::Guarded { entry, page, back } => {
                match self.let_through(entry, headers, page).await? {
                    Some(who) => {
                        let told = entry.identity_headers.then(|| Told {
                            who: &who,
                            shown: shown(self.state, &who),
                            email: email(self.state, &who),
                        });
                        yes(told)
                    }
                    None if page => {
                        let sent = self.send_to_sign_in(&Destination { entry, back }, headers);
                        told(sent, as_status)
                    }
                    None => sign_in_required(&self.base, entry),
                }
            }
        })
    }

    fn send_to_sign_in(&self, to: &Destination, headers: &HeaderMap) -> Response {
        // One that the browser already has is kept, so that two pages opened
        // together both arrive.
        let attempt = cookie_value(headers, TRY_COOKIE)
            .filter(|attempt| is_random(attempt))
            .map(str::to_string)
            .or_else(random);
        let Some(attempt) = attempt else {
            return no(StatusCode::SERVICE_UNAVAILABLE, "unavailable");
        };
        let sign_in = self.sign_in(&to.address(), &format!("try={}", challenge_of(&attempt)));
        (
            AppendHeaders([cookie(TRY_COOKIE, &attempt, Some(TRY_FOR))]),
            found(sign_in),
        )
            .into_response()
    }

    /// The address of the application's host that gives a pass to the browser
    /// whose try is `attempt`, with a ticket for the session `session`; `None`
    /// when the system has no randomness to give.
    fn entrance(&self, session: &str, to: &Destination, attempt: &str) -> Option<String> {
        let handover = Handover {
            session: session.to_string(),
            host: to.entry.host.clone(),
            back: to.back.to_string(),
            challenge: attempt.to_string(),
        };
        let ticket = self.passes.issue(handover, self.now)?;
        let enter = paapeos_core::forward_auth::ENTER;
        Some(format!("https://{}{enter}?ticket={ticket}", to.entry.host))
    }

    /// `/.paapeos/enter`: a ticket for a pass.
    async fn enter(
        &self,
        entry: &Entry,
        query: &str,
        peer: Peer,
        headers: &HeaderMap,
    ) -> ProviderResult<Response> {
        let handover = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("ticket="))
            .and_then(|ticket| self.passes.spend(ticket, self.now))
            .filter(|handover| handover.host == entry.host);
        let back = handover.as_ref().map_or("/", |handover| &handover.back);
        let to = Destination { entry, back }.address();
        let attempt = cookie_value(headers, TRY_COOKIE);
        if let Some(handover) = handover
            .as_ref()
            .filter(|handover| fits(handover, &entry.host, attempt))
        {
            let session = &handover.session;
            if let Some((who, remembered)) = self.state.auth.behind_a_pass(session, self.now).await
            {
                let from = place(self.state, headers, peer);
                self.passes
                    .entered(&who.name, entry, &from, self.now)
                    .await?;
                let pass = self.passes.pass(session, &entry.host, self.now).await?;
                return Ok((
                    AppendHeaders([
                        cookie(PASS_COOKIE, &pass, remembered.then_some(self.pass_seconds)),
                        cookie(TRY_COOKIE, "", Some(0)),
                    ]),
                    found(to),
                )
                    .into_response());
            }
        }
        // Another page of this browser came first and took the try with it:
        // it is in already, and it does keep cookies, so it cannot go round.
        if self.let_through(entry, headers, true).await?.is_some() {
            return Ok(found(to));
        }
        // Never back into the application: a browser that keeps no cookie
        // would go round for ever.
        Ok(found(self.sign_in(&to, "problem=cookie")))
    }
}

/// Whether `who`, a person in a browser, may open the application now.
fn granted(state: &Shared, who: &Principal, entry: &Entry) -> bool {
    entry
        .resource()
        .is_some_and(|resource| state.service.may_open(&Subject::person(who), &resource))
}

/// The first address of an account of theirs at the identity provider.
fn email(state: &Shared, who: &Principal) -> Option<String> {
    let roster = state.auth.roster_handle();
    let roster = roster.read().ok()?;
    roster.get(&who.name)?.accounts.first().cloned()
}

/// The name people read.
fn shown(state: &Shared, who: &Principal) -> String {
    let roster = state.auth.roster_handle();
    let roster = roster.read().ok();
    roster
        .as_ref()
        .and_then(|roster| roster.get(&who.name))
        .map_or(who.name.as_str(), |person| person.shown())
        .to_string()
}

/// `GET /forward-auth`: whether the request a reverse proxy holds may go on
/// to its application.
pub(crate) async fn check(
    State(state): State<Shared>,
    peer: Peer,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    let as_status = query
        .as_deref()
        .is_some_and(|query| query.split('&').any(|pair| pair == "style=status"));
    let Some((apps, desk)) = Desk::of(&state) else {
        return no(StatusCode::NOT_FOUND, "not_configured");
    };
    let trusted = peer.as_ref().is_some_and(|Extension(ConnectInfo(peer))| {
        let peer = peer.ip().to_canonical();
        state
            .server
            .trusted_proxies
            .iter()
            .any(|proxy| proxy.contains(peer))
    });
    if !trusted {
        return no(StatusCode::FORBIDDEN, "not_a_proxy");
    }
    match desk.answer(apps, peer, &headers, as_status).await {
        Ok(response) => response,
        Err(error) => {
            eprintln!("paapeos-web: forward authentication: {error}");
            no(StatusCode::SERVICE_UNAVAILABLE, "unavailable")
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(crate) struct ContinueQuery {
    to: String,
    #[serde(rename = "try")]
    attempt: String,
    /// The browser already came round once, from this site.
    again: Option<String>,
    problem: Option<String>,
}

impl ContinueQuery {
    /// The address of this page, with what it needs to go on.
    fn address(&self, to: &Destination) -> String {
        let to = percent_encode(&to.address());
        if is_random(&self.attempt) {
            format!("{CONTINUE_PATH}?to={to}&try={}", self.attempt)
        } else {
            format!("{CONTINUE_PATH}?to={to}")
        }
    }
}

/// The application that `next`, where a sign-in goes on to, leads to.
pub(crate) fn application_of<'a>(apps: Option<&'a ForwardAuth>, next: &str) -> Option<&'a Entry> {
    let query = next.strip_prefix(CONTINUE_PATH)?.strip_prefix('?')?;
    let to = query.split('&').find_map(|pair| pair.strip_prefix("to="))?;
    let to = percent_encoding::percent_decode_str(to)
        .decode_utf8()
        .ok()?;
    let host = apps?.destination(&to)?.entry.host.clone();
    apps?.apps.values().find(|entry| entry.host == host)
}

/// `GET /login/continue`: sends who is signed in on to an application, and
/// anybody else to sign in first.
pub(crate) async fn go_on(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    uri: Uri,
    Query(query): Query<ContinueQuery>,
) -> Response {
    let Some((apps, desk)) = Desk::of(&state) else {
        return not_found(State(state), Some(Extension(caller)), headers, uri).await;
    };
    let cx = state.ctx(&headers, &caller, None);
    let Some(to) = apps.destination(&query.to) else {
        return (StatusCode::NOT_FOUND, page(gate_view::forward_unknown(&cx))).into_response();
    };
    if query.problem.is_some() {
        let markup = gate_view::forward_cookie(&cx, &to.entry.host, &to.address());
        return (StatusCode::BAD_REQUEST, page(markup)).into_response();
    }
    let go_on_to = |url: &str| {
        moving_on(
            page(gate_view::forward_continuing(&cx, to.entry.shown(), url)),
            url,
        )
    };
    let own = query.address(&to);
    let (who, session) = match (caller.via, &caller.principal, &caller.session) {
        (Via::Nothing, ..) if query.again.is_none() => {
            // The session cookie is `SameSite=Strict`: it does not come with
            // a navigation that began at the application, and does with one
            // that begins here.
            return go_on_to(&format!("{own}&again=1"));
        }
        (Via::Nothing, ..) => {
            return Redirect::to(&format!("/login?next={}", percent_encode(&own))).into_response();
        }
        (Via::Session, Some(who), Some(session)) => (who, session),
        _ => return no(StatusCode::FORBIDDEN, "browser_session_required"),
    };
    if !granted(&state, who, to.entry) {
        let again = format!("/login?next={}", percent_encode(&own));
        let markup = gate_view::forward_denied(&cx, to.entry.shown(), &shown(&state, who), &again);
        return (StatusCode::FORBIDDEN, page(markup)).into_response();
    }
    if !is_random(&query.attempt) {
        // Nobody asked for this at the application's host yet: it starts
        // there, with the cookie that ties the ticket to this browser.
        return go_on_to(&to.address());
    }
    match desk.entrance(session, &to, &query.attempt) {
        Some(enter) => go_on_to(&enter),
        None => no(StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
    }
}

/// `POST /api/v1/session/application`: the same for an application of paapeOS
/// on a person's own device, whose window of an application was sent to sign
/// in. It asks with its credential, which that window never holds, and the
/// ticket is good only in the window, whose cookie has the try.
pub(crate) async fn enter_from_a_device(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    request: Request,
) -> Response {
    let Some((apps, desk)) = Desk::of(&state) else {
        return no(StatusCode::NOT_FOUND, "not_configured");
    };
    // A browser goes by `/login/continue`, and a program that acts for
    // somebody opens no application as them.
    let own = caller.person_in_session();
    let Some((who, session)) = own.filter(|_| caller.via == Via::Token) else {
        return no(StatusCode::FORBIDDEN, "device_session_required");
    };
    let fields = "{\"to\", \"try\"}";
    let ask: ApplicationSignIn = match sent_as_json(&state, request, fields).await {
        Ok(ask) => ask,
        Err(refused) => return refused,
    };
    let Some(to) = apps.destination(&ask.to) else {
        return no(StatusCode::NOT_FOUND, "unknown_application");
    };
    if !is_random(&ask.attempt) {
        return no(StatusCode::BAD_REQUEST, "bad_try");
    }
    if !granted(&state, who, to.entry) {
        return no(StatusCode::FORBIDDEN, "not_granted");
    }
    match desk.entrance(session, &to, &ask.attempt) {
        Some(enter) => {
            let kept = [(header::CACHE_CONTROL, "no-store")];
            (kept, Json(ApplicationEntrance { enter })).into_response()
        }
        None => no(StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
    }
}

/// The routes a proxy asks, over `state` alone: no layer that answers by
/// itself, and none that reads a credential, comes before them.
pub(crate) fn routes(state: Shared) -> axum::Router {
    axum::Router::new()
        .route(CHECK_PATH, axum::routing::get(check))
        .route(
            &format!("{CHECK_PATH}/{{*rest}}"),
            axum::routing::any(nothing_there),
        )
        .route(&format!("{CHECK_PATH}/"), axum::routing::any(nothing_there))
        .with_state(state)
        .layer(axum::middleware::from_fn(never_kept))
}
