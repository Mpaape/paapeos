//! Signing in with an OpenID Connect provider (ADR 17): the button on the
//! sign-in page starts the flow, the provider sends the browser back to the
//! callback, which opens the same kind of session a token opens, and the
//! provider may end sessions with a back-channel logout.

use crate::auth::{fresh_secret, Caller, Known, OpenError, SessionCookie, Via};
use crate::controllers::device::place_of;
use crate::controllers::second_factor::offered_with;
use crate::views::LoginProblem;
use crate::{cookie_value, gate_view, page, safe_local_path, same_origin, Shared};
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{AppendHeaders, IntoResponse, Response};
use axum::{Extension, Form, Json};
use paapeos_app::sessions::SessionError;
use paapeos_app::sso::{Callback, Confirm, Secrets, SsoError};
use paapeos_core::model::time;
use serde::Deserialize;
use serde_json::json;
use std::net::SocketAddr;

/// The letters of the provider's own button, declared where one is drawn: the
/// stylesheet of these pages is the applications' too, and asks for nothing
/// that a server may not have.
pub(crate) const BUTTON_STYLE: &str = "@font-face { font-family: Branded; src: url(/login/provider/font.woff2) format(\"woff2\"); font-weight: 500; font-display: swap; }";

/// `GET /login/provider/{file}`: what the provider's own button is drawn
/// with, the same for everybody.
pub(crate) async fn button_file(
    State(state): State<Shared>,
    axum::extract::Path(file): axum::extract::Path<String>,
) -> Response {
    let Some(button) = state.auth.sso_button() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (kind, bytes) = match file.as_str() {
        "button.css" => ("text/css; charset=utf-8", BUTTON_STYLE.as_bytes()),
        "mark.png" => ("image/png", button.mark),
        "font.woff2" => ("font/woff2", button.font),
        "font-OFL.txt" => ("text/plain; charset=utf-8", button.font_licence.as_bytes()),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let kept = (header::CACHE_CONTROL, "public, max-age=86400");
    ([(header::CONTENT_TYPE, kind), kept], bytes).into_response()
}

/// The address a request came from, as the limits count it.
pub(super) type Peer = Option<Extension<ConnectInfo<SocketAddr>>>;

pub(super) fn place(state: &Shared, headers: &HeaderMap, peer: Peer) -> String {
    place_of(state, headers, peer_of(peer)).1
}

pub(super) fn peer_of(peer: Peer) -> Option<SocketAddr> {
    peer.map(|Extension(ConnectInfo(peer))| peer)
}

/// The cookie that ties the provider's answer to the browser that started
/// the sign-in: it holds the `state`. The `__Host-` prefix makes browsers
/// refuse it unless this host set it (`Secure`, `Path=/`, no `Domain`), so
/// a sibling host under the same domain cannot plant its own state in the
/// victim's browser and pass the login CSRF check.
pub(crate) const SSO_COOKIE: &str = "__Host-paapeos_sso";

/// The `Set-Cookie` value of the state cookie. `SameSite=Lax`, because the
/// provider's answer is a navigation from another site, which a `Strict`
/// cookie would not reach.
fn state_cookie(state: &str) -> String {
    format!(
        "{SSO_COOKIE}={state}; Path=/; Max-Age={}; HttpOnly; Secure; SameSite=Lax",
        paapeos_app::sso::PENDING_FOR
    )
}

fn clear_state_cookie() -> String {
    format!("{SSO_COOKIE}=; Path=/; Max-Age=0; HttpOnly; Secure; SameSite=Lax")
}

/// A page that moves on by itself to `url`: a `Refresh` header, and a
/// link. Used where a redirect would not do: after the callback (a
/// `SameSite=Strict` cookie would not come along), and before the provider
/// (browsers check every redirect after a form against `form-action`, so a
/// provider that sends the browser through another origin, a separate login
/// host or an upstream provider, would be blocked by this site's policy; the
/// same holds for an application behind the reverse proxy, ADR 85).
pub(super) fn moving_on(mut response: Response, url: &str) -> Response {
    if let Ok(refresh) = HeaderValue::from_str(&format!("0;url={url}")) {
        response
            .headers_mut()
            .insert(header::HeaderName::from_static("refresh"), refresh);
    }
    response
}

async fn problem(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
    next: &str,
    status: StatusCode,
    problem: LoginProblem,
) -> Response {
    let entrance = super::session::Entrance {
        next,
        problem: Some(problem),
        ..Default::default()
    };
    let markup = super::session::entrance(state, caller, headers, false, entrance).await;
    let mut response = (status, page(markup)).into_response();
    if let Ok(clear) = clear_state_cookie().parse() {
        response.headers_mut().append(header::SET_COOKIE, clear);
    }
    response
}

#[derive(Deserialize)]
pub(crate) struct StartForm {
    #[serde(default)]
    next: String,
    /// Present when "Remember this device" is ticked.
    #[serde(default)]
    remember: Option<String>,
    /// Present to prove at the provider that it is them, even with a session
    /// open there ([`Confirm`]): a fresh sign-in, which may then grant
    /// operator.
    #[serde(default)]
    fresh: Option<String>,
    /// Present to choose the account at the provider, after one was refused.
    #[serde(default)]
    choose: Option<String>,
}

/// Where a page of this server is, at the host the provider sends browsers
/// back to: `None` when the request came to that host already, says no
/// host, or single sign-on is off. The cookie that ties the provider's
/// answer to the browser stays on the host that set it, so a sign-in
/// started at another name of the server could not end. Ports are not
/// compared: cookies do not tell them apart.
///
/// Whoever opens the page on the server itself, or through a tunnel to it,
/// stays: with a token that is the way in while that other address is what
/// does not work.
pub(super) fn at_the_provider_s_host(
    state: &Shared,
    headers: &HeaderMap,
    path: &str,
) -> Option<String> {
    let base = &state.auth.sso()?.config().post_logout_redirect_uri;
    let base = base.strip_suffix("/login").unwrap_or(base);
    let here = headers.get(header::HOST)?.to_str().ok()?;
    let there = base.split_once("://")?.1.split('/').next()?;
    let here = host_of(here);
    let itself = ["localhost", "127.0.0.1", "[::1]"].contains(&here);
    (!itself && !here.eq_ignore_ascii_case(host_of(there))).then(|| format!("{base}{path}"))
}

/// The host of `host[:port]`.
fn host_of(authority: &str) -> &str {
    match authority.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => authority,
    }
}

/// `POST /login/sso`: sends the browser to the provider.
pub(crate) async fn start(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    peer: Peer,
    headers: HeaderMap,
    Form(form): Form<StartForm>,
) -> Response {
    if !same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let next = safe_local_path(&form.next);
    let Some(sso) = state.auth.sso() else {
        return (StatusCode::NOT_FOUND, "single sign-on is not configured").into_response();
    };
    let secrets = match (fresh_secret(), fresh_secret(), fresh_secret()) {
        (Some(state), Some(nonce), Some(verifier)) => Secrets {
            state,
            nonce,
            verifier,
        },
        _ => {
            return problem(
                &state,
                &caller,
                &headers,
                &next,
                StatusCode::SERVICE_UNAVAILABLE,
                LoginProblem::Unavailable,
            )
            .await
        }
    };
    let remember = form.remember.is_some() && state.auth.remembers();
    let from = place(&state, &headers, peer);
    let now = time::now_unix();
    // What a confirmation is held against: the session they have. Without
    // one there is nobody to confirm, and it is an ordinary sign-in.
    let confirms = form.fresh.is_some() && sso.config().confirm == Confirm::Session;
    let session = match (&caller.session, caller.via) {
        (Some(id), Via::Session) if confirms => state.auth.sso_origin(id).await,
        _ => None,
    };
    let started = match &session {
        Some(origin) => {
            sso.begin_confirm(&secrets, next.clone(), remember, &from, origin, now)
                .await
        }
        None if form.fresh.is_some() && !confirms => {
            sso.begin_fresh(&secrets, next.clone(), remember, &from, now)
                .await
        }
        None if form.choose.is_some() => {
            sso.begin_choosing(&secrets, next.clone(), remember, &from, now)
                .await
        }
        None => {
            sso.begin(&secrets, next.clone(), remember, &from, now)
                .await
        }
    };
    match started {
        Ok(started) => {
            if let (Via::Session, Some(old)) = (caller.via, &caller.session) {
                sso.replacing(&secrets.state, old);
            } else if let Some(cookie) = crate::session_cookie(&headers) {
                // Signed out and kept: somebody signs in anew in its place.
                if let Known::Locked(known) = state.auth.known(cookie).await {
                    sso.replacing(&secrets.state, &known.id);
                }
            }
            // A page and not a redirect: the form's submission ends here, on
            // this site, and the way to the provider is a new navigation,
            // which `form-action 'self'` does not cover.
            let cx = state.ctx(&headers, &caller, None);
            let provider = state.auth.sso_name().unwrap_or_default();
            let url = &started.authorization_url;
            moving_on(
                (
                    [(header::SET_COOKIE, state_cookie(&secrets.state))],
                    page(gate_view::sso_leaving(&cx, provider, url)),
                )
                    .into_response(),
                url,
            )
        }
        // The pages do not offer it: a form drawn before the provider
        // changed, or written by hand.
        Err(SsoError::NoProof) => {
            not_confirmed(&state, &caller, &headers, "device.sso_no_proof", &next)
        }
        Err(error) => {
            eprintln!("paapeos-web: single sign-on: {}", error.brief());
            problem(
                &state,
                &caller,
                &headers,
                &next,
                StatusCode::SERVICE_UNAVAILABLE,
                LoginProblem::SsoUnavailable,
            )
            .await
        }
    }
}

/// Why somebody's confirmation at the provider was not taken, with the way
/// back to the page that asked for it. The session they have is as it was.
fn not_confirmed(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
    why: &str,
    next: &str,
) -> Response {
    let cx = state.ctx(headers, caller, None);
    let provider = state.auth.sso_name().unwrap_or_default();
    let next = safe_local_path(next);
    let markup = gate_view::sso_not_confirmed(&cx, provider, why, &next);
    let mut response = (StatusCode::FORBIDDEN, page(markup)).into_response();
    if let Ok(clear) = clear_state_cookie().parse() {
        response.headers_mut().append(header::SET_COOKIE, clear);
    }
    response
}

#[derive(Deserialize, Default)]
pub(crate) struct CallbackQuery {
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    iss: Option<String>,
}

/// `GET /login/sso/callback`: the provider's answer. Opens a session and
/// goes on to the page the sign-in started from.
pub(crate) async fn callback(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    peer: Peer,
    headers: HeaderMap,
    Query(query): Query<CallbackQuery>,
) -> Response {
    let Some(sso) = state.auth.sso() else {
        return (StatusCode::NOT_FOUND, "single sign-on is not configured").into_response();
    };
    let browser_state = cookie_value(&headers, SSO_COOKIE);
    let answer = Callback {
        state: query.state,
        code: query.code,
        error: query.error,
        iss: query.iss,
    };
    let from = place(&state, &headers, peer);
    let signed_in = match sso
        .finish(&answer, browser_state, &from, time::now_unix())
        .await
    {
        Ok(signed_in) => signed_in,
        Err(error) => {
            eprintln!("paapeos-web: single sign-on: {}", error.brief());
            let (status, why) = match error {
                SsoError::OtherAccount { next } => {
                    let why = "device.sso_other_account";
                    return not_confirmed(&state, &caller, &headers, why, &next);
                }
                SsoError::State(_) => (StatusCode::BAD_REQUEST, LoginProblem::SsoExpired),
                SsoError::NotAllowed(_) => (StatusCode::FORBIDDEN, LoginProblem::SsoNotAllowed),
                SsoError::NotVerified(_) => (StatusCode::FORBIDDEN, LoginProblem::SsoNotVerified),
                SsoError::AccountTaken(_) => (StatusCode::FORBIDDEN, LoginProblem::SsoAccountTaken),
                SsoError::Provider(_) | SsoError::Config(_) => {
                    (StatusCode::BAD_GATEWAY, LoginProblem::SsoUnavailable)
                }
                SsoError::Refused(_) | SsoError::Token(_) | SsoError::NoProof => {
                    (StatusCode::UNAUTHORIZED, LoginProblem::SsoFailed)
                }
            };
            return problem(&state, &caller, &headers, "/", status, why).await;
        }
    };
    // Not a person of the roster: the operator said whose account it is.
    if !signed_in.of_roster && state.auth.is_token_name(&signed_in.principal.name) {
        let name = &signed_in.principal.name;
        let error = sso
            .refuse(
                name,
                SsoError::NotAllowed(format!(
                    "{name} is also the name of an API token, so a person signed in with the provider cannot take it"
                )),
                &from,
                time::now_unix(),
            )
            .await;
        eprintln!("paapeos-web: single sign-on: {}", error.brief());
        return problem(
            &state,
            &caller,
            &headers,
            "/",
            StatusCode::FORBIDDEN,
            LoginProblem::SsoNameTaken,
        )
        .await;
    }
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let cookie = match state.auth.open_sso_session(&signed_in, user_agent).await {
        Ok(cookie) => cookie,
        Err(OpenError::Sessions(SessionError::TooMany { .. } | SessionError::Full)) => {
            return problem(
                &state,
                &caller,
                &headers,
                "/",
                StatusCode::TOO_MANY_REQUESTS,
                LoginProblem::TooMany,
            )
            .await
        }
        Err(_) => {
            return problem(
                &state,
                &caller,
                &headers,
                "/",
                StatusCode::SERVICE_UNAVAILABLE,
                LoginProblem::Unavailable,
            )
            .await
        }
    };
    // As with a token: the session this browser had ends. The callback
    // comes from the provider's site, so the `SameSite=Strict` session
    // cookie does not come with it: the session was noted at the start.
    let old = match (caller.via, &caller.session) {
        (Via::Session, Some(old)) => Some(old.as_str()),
        _ => signed_in.replaces.as_deref(),
    };
    if let Some(old) = old {
        state.auth.end_session(old).await;
    }
    // The session cookie is `SameSite=Strict`, and this answer is the end
    // of a navigation that started at the provider: a redirect would arrive
    // without the cookie. A page that moves on by itself starts a new,
    // same-site navigation, which carries it.
    let next = safe_local_path(&signed_in.next);
    let next = crate::landing(&state, signed_in.principal.clone(), &next);
    let next = offered_with(&state, &cookie, &signed_in.principal, next).await;
    let next = crate::reach::sent(&next);
    let cx = state.ctx(&headers, &caller, None);
    moving_on(
        (
            AppendHeaders([
                (header::SET_COOKIE, cookie.header()),
                (header::SET_COOKIE, clear_state_cookie()),
            ]),
            page(gate_view::sso_continue(&cx, &next)),
        )
            .into_response(),
        &next,
    )
}

#[derive(Deserialize)]
pub(crate) struct LogoutForm {
    #[serde(default)]
    logout_token: String,
}

/// `POST /login/sso/logout`: the provider says someone signed out there
/// (back-channel logout). Ends the sessions the token names.
pub(crate) async fn backchannel(
    State(state): State<Shared>,
    peer: Peer,
    headers: HeaderMap,
    Form(form): Form<LogoutForm>,
) -> Response {
    let Some(sso) = state.auth.sso() else {
        return (StatusCode::NOT_FOUND, "single sign-on is not configured").into_response();
    };
    let from = place(&state, &headers, peer);
    match sso
        .logout_target(&form.logout_token, &from, time::now_unix())
        .await
    {
        Ok(target) => {
            let ended = state.auth.end_by_provider(&target).await;
            Json(json!({ "ended": ended })).into_response()
        }
        Err(error) => {
            eprintln!(
                "paapeos-web: single sign-on: back-channel logout refused: {}",
                error.brief()
            );
            (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid_request" })),
            )
                .into_response()
        }
    }
}

/// After signing out of a session opened with the provider: the page that
/// offers signing out there too, when the provider supports it.
pub(crate) async fn signed_out_page(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
) -> Option<Response> {
    let sso = state.auth.sso()?;
    let url = sso.end_session_url(time::now_unix()).await?;
    let name = state.auth.sso_name()?;
    let nobody = Caller::nobody(caller.mode);
    let cx = state.ctx(headers, &nobody, None);
    Some(
        (
            [(header::SET_COOKIE, SessionCookie::clear())],
            page(gate_view::signed_out_sso(&cx, name, &url)),
        )
            .into_response(),
    )
}
