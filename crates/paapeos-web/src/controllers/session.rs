//! Signing in and out with a browser, and the devices signed in: a token is
//! exchanged for a session cookie on the sign-in form; the Devices page and
//! `/api/v1/sessions` list the sessions and revoke them (ADR 12).

use crate::auth::{AuthMode, Caller, Known, OpenError, SessionCookie, Via};
use crate::controllers::actions::CSRF_HEADER;
use crate::controllers::device::{
    base_url, from_this_site, inside_of, no_longer_waits, own_authority, phone_browser,
    provider_of, waits_with,
};
use crate::controllers::pages::expired;
use crate::controllers::password;
use crate::controllers::second_factor::offered_with;
use crate::controllers::sso;
use crate::gate_view::{self, Ended, Over, Prove, SignIn, With};
use crate::views::{self, LoginProblem};
use crate::{home_of, landing, page, safe_local_path, same_origin, Shared};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Form, Json};
use paapeos_app::device_login::NAME_MAX;
use paapeos_app::people::Directory;
use paapeos_app::sessions::SessionError;
use paapeos_core::model::Principal;
use paapeos_core::section::{Failure, FailureKind};
use paapeos_core::session::{group_sessions, same_secret, SessionList};
use paapeos_core::Section;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
pub(crate) struct NextQuery {
    next: Option<String>,
    /// Why the browser was sent here: `ended`, `unsaved`, `out` or `prove`.
    #[serde(default)]
    why: String,
    /// `other`: somebody else signs in on a device the server knows.
    #[serde(default, rename = "as")]
    who: String,
    /// The way in that was chosen: `device`, `server` or `token`.
    #[serde(default)]
    with: String,
    /// The name typed on the page this one was opened from.
    #[serde(default)]
    name: String,
    /// The marker of the "Add device" whose address was opened (ADR 86).
    #[serde(default)]
    add: String,
    /// Present once the browser was sent to the provider's host: it is not
    /// sent again, whatever name a proxy gives this server.
    #[serde(default)]
    moved: Option<String>,
}

/// The sign-in page drawn for one request: what it goes on to, and what to
/// say of it.
#[derive(Default)]
pub(crate) struct Entrance<'a> {
    pub(crate) next: &'a str,
    pub(crate) with: With,
    pub(crate) problem: Option<LoginProblem>,
    /// Another problem, by its text key.
    pub(crate) wrong: Option<&'a str>,
    /// Seconds to wait, when it is too many attempts.
    pub(crate) wait: Option<u64>,
    /// The name typed before.
    pub(crate) name: &'a str,
    /// The marker of a live "Add device": the page asks by itself with it.
    pub(crate) add: &'a str,
}

/// The sign-in page, in the state this server is in (ADR 86).
pub(crate) async fn entrance(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
    inside: bool,
    page_of: Entrance<'_>,
) -> maud::Html {
    let cx = state.ctx(headers, caller, None);
    let said = page_of.problem.and_then(LoginProblem::text_key);
    let notice = page_of.problem.is_some_and(LoginProblem::is_notice);
    let with = if page_of.problem.is_some_and(LoginProblem::of_the_token) {
        With::Token
    } else {
        page_of.with
    };
    gate_view::sign_in(
        &cx,
        &SignIn {
            door: state.auth.door(inside).await,
            next: page_of.next,
            provider: state.auth.sso_name(),
            branded: state.auth.sso_button().map(|button| button.name),
            remembers: state.auth.remembers(),
            by_device: state.auth.has_device_login(),
            ways: state.auth.ways(inside),
            wait: page_of.wait,
            with,
            problem: page_of.wrong.or(said.filter(|_| !notice)),
            notice: said.filter(|_| notice),
            own_authority: own_authority(state).await,
            name: page_of.name,
            add: page_of.add,
            address: &base_url(state, headers),
            other_account: page_of.problem.is_some_and(LoginProblem::of_the_account),
            offers_application: phone_browser(headers),
        },
    )
}

#[derive(Deserialize)]
pub(crate) struct LoginForm {
    #[serde(default)]
    token: String,
    /// With a password, whose it is.
    #[serde(default)]
    name: String,
    /// Present on the form of a name and a password (ADR 89).
    #[serde(default)]
    password: Option<String>,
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

impl LogoutForm {
    /// "Sign out", with the token of the form it was on.
    pub(crate) fn sent_with(csrf: String) -> LogoutForm {
        LogoutForm { csrf, forget: None }
    }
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
    /// Several sessions of one device, separated by commas.
    #[serde(default)]
    ids: String,
    /// Present on "revoke the idle ones".
    #[serde(default)]
    idle: Option<String>,
    #[serde(default)]
    csrf: String,
}

/// `GET /login`: the ways in, or how a new server is set up.
pub(crate) async fn login_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    peer: sso::Peer,
    headers: HeaderMap,
    Query(query): Query<NextQuery>,
) -> Response {
    let next = safe_local_path(query.next.as_deref().unwrap_or("/"));
    let add = match state.auth.offer_of(query.add.trim()) {
        Some(_) => query.add.trim(),
        None => "",
    };
    if !add.is_empty() && caller.principal.is_some() {
        // It is in already: there is nothing to add.
        return Redirect::to("/").into_response();
    }
    let plain = [&query.why, &query.who, &query.with, &query.add]
        .iter()
        .all(|one| one.is_empty());
    if let (Some(principal), true, "/") = (&caller.principal, plain, next.as_str()) {
        // Let in a moment ago and gone back, or an old bookmark: not a form
        // that looks as if the sign-in had failed.
        return Redirect::to(&landing(&state, principal.clone(), &next)).into_response();
    }
    let known = known(&state, &caller, &headers).await;
    if let Known::Undone { name } = &known {
        let cx = state.ctx(&headers, &caller, None);
        let name = state.auth.shown_name(name);
        let over = Over {
            how: Ended::Removed,
            name: &name,
            next: &next,
            by_server: false,
            ways: state.auth.ways(false),
        };
        let markup = gate_view::ended(&cx, &over);
        return ([(header::SET_COOKIE, SessionCookie::clear())], page(markup)).into_response();
    }
    let typed: String = query.name.trim().chars().take(NAME_MAX).collect();
    let other = query.who == "other" || !add.is_empty() || !typed.is_empty();
    if let (Known::Locked(known), false) = (&known, other) {
        let cx = state.ctx(&headers, &caller, None);
        return page(gate_view::known::signed_out(&cx, &state.auth, known, &next));
    }
    let over = match known {
        Known::Over { name } => state.auth.shown_name(&name),
        _ => String::new(),
    };
    let name = if typed.is_empty() { over } else { typed };
    let mut path = format!("/login?next={}", crate::percent_encode(&next));
    if matches!(query.why.as_str(), "ended" | "unsaved" | "out" | "prove") {
        path.push_str(&format!("&why={}", query.why));
    }
    if matches!(query.with.as_str(), "device" | "server" | "token") {
        path.push_str(&format!("&with={}", query.with));
    }
    if other {
        path.push_str("&as=other");
    }
    if !name.is_empty() {
        path.push_str(&format!("&name={}", crate::percent_encode(&name)));
    }
    if !add.is_empty() {
        path.push_str(&format!("&add={add}"));
    }
    path.push_str("&moved=1");
    if let Some(there) =
        sso::at_the_provider_s_host(&state, &headers, &path).filter(|_| query.moved.is_none())
    {
        return (StatusCode::FOUND, [(header::LOCATION, there)]).into_response();
    }
    if query.why == "prove" && caller.via == Via::Session {
        let cx = state.ctx(&headers, &caller, None);
        let provider = provider_of(&state, &caller).await;
        let name = caller
            .principal
            .as_ref()
            .map_or("", |who| who.name.as_str());
        let markup = gate_view::prove(
            &cx,
            &Prove {
                name,
                password: state.auth.password_confirms(name),
                provider: provider.as_ref(),
                ways: state.auth.ways(false),
                next: &next,
                remembers: state.auth.remembers(),
            },
        );
        return page(markup);
    }
    let problem = match query.why.as_str() {
        "ended" => Some(LoginProblem::Ended),
        "unsaved" => Some(LoginProblem::NotSaved),
        "out" => Some(LoginProblem::SignedOut),
        _ => None,
    };
    let with = match query.with.as_str() {
        "device" => With::Device,
        "server" => With::Server,
        "token" => With::Token,
        _ => With::Any,
    };
    // What this browser asked already is shown again: nothing asks twice.
    // A page that asks for a name and a password makes no request.
    let sets_up = state.auth.in_setup() && !state.auth.takes_passwords();
    let asks_itself = with == With::Server || !add.is_empty() || (with == With::Any && sets_up);
    if asks_itself && waits_with(&state, &headers, with == With::Server).await {
        return Redirect::to(crate::auth::DEVICE_LOGIN_PATH).into_response();
    }
    let inside = inside_of(&state, &headers, sso::peer_of(peer));
    let entrance_ = Entrance {
        next: &next,
        with,
        problem,
        name: &name,
        add,
        ..Entrance::default()
    };
    page(entrance(&state, &caller, &headers, inside, entrance_).await)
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
    if !same_secret(known.csrf.as_bytes(), form.csrf.as_bytes()) {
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
            let mut to = landing(&state, principal.clone(), &next);
            if let Some(cookie) = &opened {
                to = offered_with(&state, cookie, &principal, to).await;
            }
            let mut response = Redirect::to(&to).into_response();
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
            let page_of = Entrance {
                next: &next,
                problem: Some(problem),
                ..Entrance::default()
            };
            let markup = entrance(&state, &caller, &headers, false, page_of).await;
            (status, page(markup)).into_response()
        }
    }
}

/// Checks the token, or the name and the password, and opens a session,
/// remembered when asked and when sessions survive a restart.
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
    if let Some(typed) = &form.password {
        let form = password::SignInForm {
            name: form.name.trim(),
            password: typed,
            next: &next,
            remember: form.remember.is_some(),
        };
        return password::sign_in(&state, &caller, peer, &headers, form).await;
    }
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
            let to = landing(&state, principal.clone(), &next);
            let to = offered_with(&state, &cookie, &principal, to).await;
            let to = crate::reach::sent(&to);
            let opened = [(header::SET_COOKIE, cookie.header())];
            let response = (opened, Redirect::to(&to)).into_response();
            return no_longer_waits(&state, &headers, response).await;
        }
        Ok(None) => {
            let place = sso::place(&state, &headers, peer);
            state.auth.refused_sign_in(&place).await;
            let problem = match state.auth.takes_passwords() {
                true => LoginProblem::NotAToken,
                false => LoginProblem::WrongToken,
            };
            (StatusCode::UNAUTHORIZED, problem)
        }
        Err(OpenError::Sessions(SessionError::TooMany { .. } | SessionError::Full)) => {
            (StatusCode::TOO_MANY_REQUESTS, LoginProblem::TooMany)
        }
        Err(OpenError::Unavailable | OpenError::NoRandomness | OpenError::Sessions(_)) => {
            (StatusCode::SERVICE_UNAVAILABLE, LoginProblem::Unavailable)
        }
    };
    let entrance_ = Entrance {
        next: &next,
        problem: Some(problem.1),
        ..Entrance::default()
    };
    let markup = entrance(&state, &caller, &headers, false, entrance_).await;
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
        // Asked before it ends: nobody knows afterwards.
        let by_the_provider = state.auth.sso_origin(id).await.is_some();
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
        state.auth.end_session(id).await;
        if by_the_provider {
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
    let groups = sessions
        .ready()
        .map_or_else(Vec::new, |list| group_sessions(list));
    SessionList {
        persistent: state.auth.remembers(),
        sessions,
        groups,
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
    let two_steps = state.auth.two_steps_of(&caller).await;
    let cx = state.ctx(&headers, &caller, None);
    page(views::sessions(&cx, &state.auth, &list, two_steps))
}

#[derive(Deserialize)]
pub(crate) struct ApprovesForm {
    #[serde(default)]
    csrf: String,
    /// Present when this device answers no request.
    #[serde(default)]
    never: Option<String>,
}

/// `POST /sessions/approves`: whether this device answers the requests of
/// others, from its own Devices page and for itself alone (ADR 86).
pub(crate) async fn form_approves(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(form): Form<ApprovesForm>,
) -> Response {
    let session_ok =
        caller.via == Via::Session && same_origin(&headers) && caller.csrf_matches(&form.csrf);
    let Some(session) = caller.session.clone().filter(|_| session_ok) else {
        return expired(&state, &caller, &headers, "/sessions");
    };
    let set = state
        .auth
        .set_never_approves(&session, form.never.is_some());
    match set.await {
        Ok(()) => Redirect::to(&views::Said::Done.on("/sessions")).into_response(),
        Err(problem) => {
            let cx = state.ctx(&headers, &caller, None);
            let markup = views::sessions_problem(&cx, &problem.to_string());
            (StatusCode::SERVICE_UNAVAILABLE, page(markup)).into_response()
        }
    }
}

/// `POST /sessions/revoke`: the revoke button of the Devices page, one
/// session or a device's group, or every session but the one that asks.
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
    if form.idle.is_some() {
        return match state
            .auth
            .revoke_idle(&principal, caller.session.as_deref())
            .await
        {
            Ok(_) => Redirect::to(&views::Said::Done.on("/sessions")).into_response(),
            Err(problem) => problem_response(&state, &caller, &headers, &problem),
        };
    }
    let many = !form.ids.is_empty();
    let targets: Vec<&str> = if many {
        form.ids.split(',').filter(|id| !id.is_empty()).collect()
    } else if form.id.is_empty() {
        Vec::new()
    } else {
        vec![form.id.as_str()]
    };
    let mut sign_out = false;
    for id in targets {
        // A group never ends the session that asks.
        if many && caller.session.as_deref() == Some(id) {
            continue;
        }
        match state.auth.revoke(&principal, id).await {
            Ok(Some(_)) if caller.session.as_deref() == Some(id) => sign_out = true,
            Ok(_) => {}
            Err(problem) => return problem_response(&state, &caller, &headers, &problem),
        }
    }
    if sign_out {
        signed_out(&state)
    } else {
        Redirect::to(&views::Said::Done.on("/sessions")).into_response()
    }
}

fn problem_response(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
    problem: &SessionError,
) -> Response {
    let cx = state.ctx(headers, caller, None);
    let (status, why) = match problem {
        SessionError::FirstDay(day) => (
            StatusCode::FORBIDDEN,
            crate::controllers::device::first_day_words(&cx, *day),
        ),
        _ => (StatusCode::SERVICE_UNAVAILABLE, problem.to_string()),
    };
    (status, page(views::sessions_problem(&cx, &why))).into_response()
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
        Err(SessionError::FirstDay(day)) => error(StatusCode::FORBIDDEN, &day.to_string()),
        Err(problem) => error(StatusCode::SERVICE_UNAVAILABLE, &problem.to_string()),
    }
}
