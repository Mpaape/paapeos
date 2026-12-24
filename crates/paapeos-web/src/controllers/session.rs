//! Signing in and out with a browser, and the devices signed in: a token is
//! exchanged for a session cookie on the sign-in form; the Devices page and
//! `/api/v1/sessions` list the sessions and revoke them (ADR 12).

use crate::auth::{equal, AuthMode, Caller, Known, OpenError, SessionCookie, Via};
use crate::controllers::actions::CSRF_HEADER;
use crate::controllers::device::{from_this_site, own_authority};
use crate::controllers::pages::expired;
use crate::controllers::sso;
use crate::known_view;
use crate::views::{self, LoginProblem};
use crate::{home_of, landing, page, safe_local_path, same_origin, Shared};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Form, Json};
use paapeos_app::sessions::SessionError;
use paapeos_core::model::Principal;
use paapeos_core::section::{Failure, FailureKind};
use paapeos_core::session::SessionList;
use paapeos_core::Section;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
pub(crate) struct NextQuery {
    next: Option<String>,
    /// Why the browser was sent here: `ended`, `unsaved` or `out`.
    #[serde(default)]
    why: String,
    /// `other`: somebody else signs in on a device the server knows.
    #[serde(default, rename = "as")]
    who: String,
}

#[derive(Deserialize)]
pub(crate) struct LoginForm {
    token: String,
    #[serde(default)]
    next: String,
    /// Present when "Remember this device" is ticked.
    #[serde(default)]
    remember: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct LogoutForm {
    #[serde(default)]
    csrf: String,
    /// Present on "Sign out and forget this device".
    #[serde(default)]
    forget: Option<String>,
}

/// The buttons of the page of a signed-out device.
#[derive(Deserialize)]
pub(crate) struct KnownForm {
    #[serde(default)]
    csrf: String,
    #[serde(default)]
    next: String,
    /// Present on "Forget this device".
    #[serde(default)]
    forget: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct RevokeForm {
    #[serde(default)]
    id: String,
    #[serde(default)]
    csrf: String,
}

/// The sign-in form.
pub(crate) async fn login_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(query): Query<NextQuery>,
) -> Response {
    let next = safe_local_path(query.next.as_deref().unwrap_or("/"));
    if query.who != "other" {
        if let Known::Locked(known) = known(&state, &caller, &headers).await {
            let cx = state.ctx(&headers, &caller, None);
            return page(known_view::signed_out(&cx, &state.auth, &known, &next));
        }
    }
    let why = match query.why.as_str() {
        "ended" => LoginProblem::Ended,
        "unsaved" => LoginProblem::NotSaved,
        "out" => LoginProblem::SignedOut,
        _ => LoginProblem::None,
    };
    let cx = state.ctx(&headers, &caller, None);
    let own = own_authority(&state).await;
    let markup = views::login(&cx, &state.auth, &next, why, own);
    (StatusCode::OK, page(markup)).into_response()
}

/// The signed-out session this browser holds, when nobody is signed in.
async fn known(state: &Shared, caller: &Caller, headers: &HeaderMap) -> Known {
    match crate::session_cookie(headers) {
        Some(cookie) if caller.principal.is_none() => state.auth.known(cookie).await,
        _ => Known::Nobody,
    }
}

/// `POST /login/known`: the browser of a signed-out session opens it again,
/// or forgets it. Only from this site, with the CSRF token of that page.
pub(crate) async fn come_back(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(form): Form<KnownForm>,
) -> Response {
    if !from_this_site(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let next = safe_local_path(&form.next);
    let sign_in = format!("/login?next={}", crate::percent_encode(&next));
    if let Some(principal) = caller.principal.clone() {
        // The button pressed twice: the first answer signed them in.
        return Redirect::to(&landing(&state, principal, &next)).into_response();
    }
    let (Some(cookie), Known::Locked(known)) = (
        crate::session_cookie(&headers),
        known(&state, &caller, &headers).await,
    ) else {
        return Redirect::to(&sign_in).into_response();
    };
    if !equal(known.csrf.as_bytes(), form.csrf.as_bytes()) {
        // A page from before a restart: it is drawn again, with a new one.
        return Redirect::to(&sign_in).into_response();
    }
    if form.forget.is_some() {
        state.auth.end_session(&known.id).await;
        return (
            [(header::SET_COOKIE, SessionCookie::clear())],
            Redirect::to("/login"),
        )
            .into_response();
    }
    let principal = Principal {
        name: known.name.clone(),
        role: known.role,
    };
    match state.auth.unlock(cookie).await {
        Ok(opened) => {
            let mut response = Redirect::to(&landing(&state, principal, &next)).into_response();
            if let Some(Ok(value)) = opened.map(|cookie| cookie.header().parse()) {
                response.headers_mut().append(header::SET_COOKIE, value);
            }
            response
        }
        Err(error) => {
            let (status, problem) = match error {
                OpenError::Sessions(SessionError::TooMany { .. }) => {
                    (StatusCode::TOO_MANY_REQUESTS, LoginProblem::TooMany)
                }
                _ => (StatusCode::SERVICE_UNAVAILABLE, LoginProblem::Unavailable),
            };
            let cx = state.ctx(&headers, &caller, None);
            let own = own_authority(&state).await;
            let markup = views::login(&cx, &state.auth, &next, problem, own);
            (status, page(markup)).into_response()
        }
    }
}

/// Checks the token and opens a session, remembered when asked and when
/// sessions survive a restart.
pub(crate) async fn login(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    peer: sso::Peer,
    headers: HeaderMap,
    Form(form): Form<LoginForm>,
) -> Response {
    if !same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let next = safe_local_path(&form.next);
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let opened = state
        .auth
        .open_session(&form.token, user_agent, form.remember.is_some())
        .await;
    let problem = match opened {
        Ok(Some((principal, cookie))) => {
            let old = crate::session_cookie(&headers);
            state.auth.replace_session(&caller, old).await;
            let to = landing(&state, principal, &next);
            return ([(header::SET_COOKIE, cookie.header())], Redirect::to(&to)).into_response();
        }
        Ok(None) => {
            let place = sso::place(&state, &headers, peer);
            state.auth.refused_sign_in(&place).await;
            (StatusCode::UNAUTHORIZED, LoginProblem::WrongToken)
        }
        Err(OpenError::Sessions(SessionError::TooMany { .. } | SessionError::Full)) => {
            (StatusCode::TOO_MANY_REQUESTS, LoginProblem::TooMany)
        }
        Err(OpenError::Unavailable | OpenError::NoRandomness | OpenError::Sessions(_)) => {
            (StatusCode::SERVICE_UNAVAILABLE, LoginProblem::Unavailable)
        }
    };
    let cx = state.ctx(&headers, &caller, None);
    let own = own_authority(&state).await;
    let markup = views::login(&cx, &state.auth, &next, problem.1, own);
    (problem.0, page(markup)).into_response()
}

/// Where a browser goes once its session has ended.
fn signed_out(state: &Shared) -> Response {
    let to = match state.auth.mode() {
        AuthMode::Token | AuthMode::Oidc => "/login?why=out",
        AuthMode::Open => "/",
    };
    (
        [(header::SET_COOKIE, SessionCookie::clear())],
        Redirect::to(to),
    )
        .into_response()
}

/// Closes the caller's session. Needs the session's CSRF token, so another
/// site cannot sign anyone out.
pub(crate) async fn logout(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(form): Form<LogoutForm>,
) -> Response {
    if !same_origin(&headers) || !caller.csrf_matches(&form.csrf) {
        return expired(&state, &caller, &headers, &home_of(&state, &caller));
    }
    if let Some(id) = &caller.session {
        if form.forget.is_none() {
            // A remembered browser is signed out and kept: it comes back with
            // one button, and holds a new secret for it (ADR 86).
            if let Some(cookie) = state.auth.sign_out(id).await {
                return (
                    [(header::SET_COOKIE, cookie.header())],
                    Redirect::to("/login"),
                )
                    .into_response();
            }
        }
        if state.auth.end_session(id).await {
            // Signed in with the provider: offer signing out there too.
            if let Some(response) = sso::signed_out_page(&state, &caller, &headers).await {
                return response;
            }
        }
    }
    signed_out(&state)
}

/// The sessions the caller may see, as `/api/v1/sessions` and the Devices
/// page show them.
async fn session_list(state: &Shared, caller: &Caller) -> SessionList {
    let sessions = match &caller.principal {
        _ if !state.auth.has_sessions() => Section::NotConfigured,
        None => Section::Ready(Vec::new()),
        Some(principal) => match state.auth.list(principal).await {
            Ok(records) => Section::Ready(
                records
                    .iter()
                    .map(|record| record.info(caller.session.as_deref() == Some(&record.id)))
                    .collect(),
            ),
            Err(problem) => Section::Failed(Failure::new(FailureKind::Unreachable, problem)),
        },
    };
    SessionList {
        persistent: state.auth.remembers(),
        sessions,
    }
}

/// The Devices page: every session the caller may see, with sign-out for
/// this one and revoke for the others.
pub(crate) async fn sessions_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let list = session_list(&state, &caller).await;
    let cx = state.ctx(&headers, &caller, None);
    page(views::sessions(&cx, &state.auth, &list))
}

/// `POST /sessions/revoke`: the revoke button of the Devices page.
pub(crate) async fn form_revoke(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(form): Form<RevokeForm>,
) -> Response {
    let session_ok =
        caller.via == Via::Session && same_origin(&headers) && caller.csrf_matches(&form.csrf);
    let Some(principal) = caller.principal.clone().filter(|_| session_ok) else {
        return expired(&state, &caller, &headers, "/sessions");
    };
    match state.auth.revoke(&principal, &form.id).await {
        Ok(Some(_)) if caller.session.as_deref() == Some(form.id.as_str()) => signed_out(&state),
        Ok(_) => Redirect::to(&views::Said::Done.on("/sessions")).into_response(),
        Err(problem) => {
            let cx = state.ctx(&headers, &caller, None);
            (
                StatusCode::SERVICE_UNAVAILABLE,
                page(views::sessions_problem(&cx, &problem.to_string())),
            )
                .into_response()
        }
    }
}

/// `GET /api/v1/sessions`.
pub(crate) async fn api_sessions(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
) -> Json<SessionList> {
    Json(session_list(&state, &caller).await)
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

/// `DELETE /api/v1/sessions/{id}`: for clients with a token, or a browser
/// session that sends its CSRF token in `X-CSRF-Token`.
pub(crate) async fn api_revoke(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let Some(principal) = caller.principal.clone() else {
        return error(StatusCode::UNAUTHORIZED, "sign in with an API token");
    };
    if caller.via == Via::Session {
        let sent = headers
            .get(CSRF_HEADER)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !same_origin(&headers) || !caller.csrf_matches(sent) {
            return error(
                StatusCode::FORBIDDEN,
                "a browser session must send its CSRF token in X-CSRF-Token",
            );
        }
    }
    match state.auth.revoke(&principal, &id).await {
        Ok(Some(event)) => {
            let mut response = Json(event).into_response();
            if caller.session.as_deref() == Some(id.as_str()) {
                if let Ok(clear) = SessionCookie::clear().parse() {
                    response.headers_mut().insert(header::SET_COOKIE, clear);
                }
            }
            response
        }
        Ok(None) => error(StatusCode::NOT_FOUND, "no such session"),
        Err(problem) => error(StatusCode::SERVICE_UNAVAILABLE, &problem.to_string()),
    }
}
