//! Signing in with a name and a password (ADR 89): the form of the sign-in
//! page, the same for a program, and the page where a user chooses theirs.

use crate::auth::{device_hint, device_label, Caller, Collected, OpenError};
use crate::controllers::device::{from_this_site, inside_of, no_longer_waits, origin_of, place_of};
use crate::controllers::pages::expired;
use crate::controllers::session::{entrance, Entrance};
use crate::controllers::sso;
use crate::gate_view::password::{self as view, Choose};
use crate::{landing, page, percent_encode, safe_local_path, Shared};
use axum::extract::{Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Form, Json};
use paapeos_app::passwords::PasswordError;
use paapeos_app::people::Directory;
use paapeos_app::sessions::{FirstDay, SessionError};
use paapeos_core::model::{time, Principal};
use paapeos_core::session::{PasswordRefusal, PasswordRefusalBody, PasswordSignIn, SessionKind};
use serde::Deserialize;

/// Where a user chooses their password.
pub(crate) const PASSWORD_PATH: &str = "/password";
/// For how long after signing in a user may choose another password without
/// typing the one they have: long enough for who forgot it and came in some
/// other way.
const FRESH: u64 = 15 * 60;
/// The largest body a program signs in with.
const BODY: usize = 4096;

/// Why a name and a password opened no session.
pub(crate) enum Refused {
    /// They are not a user's.
    Wrong,
    /// Too many attempts, or sign-ins: seconds to wait.
    TooMany(u64),
    /// The server cannot now.
    Unavailable,
}

impl Refused {
    fn status(&self) -> StatusCode {
        match self {
            Refused::Wrong => StatusCode::UNAUTHORIZED,
            Refused::TooMany(_) => StatusCode::TOO_MANY_REQUESTS,
            Refused::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    /// Says when to come back, to whoever is told to wait.
    fn on(&self, response: Response) -> Response {
        let mut response = response;
        if let Refused::TooMany(wait) = self {
            if let Ok(value) = HeaderValue::from_str(&wait.to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
        }
        response
    }
}

/// What was typed, and by whom it is sent.
pub(crate) struct Typed<'a> {
    pub(crate) name: &'a str,
    pub(crate) password: &'a str,
    /// Where it came from, as the limits count it.
    pub(crate) place: &'a str,
    pub(crate) kind: SessionKind,
    /// The browser or the program, by its rough name.
    pub(crate) device: String,
    pub(crate) remember: bool,
}

/// Opens a session for the user whose name and password were typed.
async fn open(state: &Shared, typed: Typed<'_>) -> Result<(Principal, Collected), Refused> {
    let person = state
        .auth
        .by_password(typed.name, typed.password, typed.place, time::now_unix())
        .await
        .map_err(|error| match error {
            PasswordError::TooMany { wait } => Refused::TooMany(wait),
            _ => Refused::Unavailable,
        })?;
    let Some((person, checked)) = person else {
        state.auth.refused_sign_in(typed.place).await;
        return Err(Refused::Wrong);
    };
    let opened = state
        .auth
        .open_for(&person, &checked, typed.kind, typed.device, typed.remember)
        .await
        .map_err(|error| match error {
            OpenError::Sessions(SessionError::TooMany { .. } | SessionError::Full) => {
                Refused::TooMany(60)
            }
            _ => Refused::Unavailable,
        })?
        .ok_or(Refused::Wrong)?;
    let principal = Principal {
        name: person.name,
        role: person.role,
    };
    Ok((principal, opened))
}

/// What the sign-in page sent, with a name and a password in it.
pub(crate) struct SignInForm<'a> {
    pub(crate) name: &'a str,
    pub(crate) password: &'a str,
    pub(crate) next: &'a str,
    pub(crate) remember: bool,
}

/// `POST /login` with a password: the browser is in, or the page says why
/// not, with the name still in its field.
pub(crate) async fn sign_in(
    state: &Shared,
    caller: &Caller,
    peer: sso::Peer,
    headers: &HeaderMap,
    form: SignInForm<'_>,
) -> Response {
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let peer = sso::peer_of(peer);
    let place = place_of(state, headers, peer).1;
    let typed = Typed {
        name: form.name,
        password: form.password,
        place: &place,
        kind: SessionKind::Browser,
        device: device_label(user_agent),
        remember: form.remember && state.auth.remembers(),
    };
    let refused = match open(state, typed).await {
        Ok((principal, Collected::Cookie(cookie))) => {
            let old = crate::session_cookie(headers);
            state.auth.replace_session(caller, old).await;
            let to = crate::reach::sent(&landing(state, principal, form.next));
            let opened = [(header::SET_COOKIE, cookie.header())];
            let response = (opened, Redirect::to(&to)).into_response();
            return no_longer_waits(state, headers, response).await;
        }
        Ok(_) => Refused::Unavailable,
        Err(refused) => refused,
    };
    let (wrong, wait) = match refused {
        Refused::Wrong => ("auth.wrong_password", None),
        Refused::TooMany(wait) => ("auth.too_many_attempts", Some(wait)),
        Refused::Unavailable => ("auth.login_unavailable", None),
    };
    let entrance_ = Entrance {
        next: form.next,
        wrong: Some(wrong),
        wait,
        name: form.name,
        ..Entrance::default()
    };
    // The same page as before the mistake, with the same ways beside it.
    let inside = inside_of(state, headers, peer);
    let markup = entrance(state, caller, headers, inside, entrance_).await;
    refused.on((refused.status(), page(markup)).into_response())
}

/// `POST /api/v1/session/password`: a program signs in for whoever typed
/// their name and password into it, and gets a credential of its own.
pub(crate) async fn api_sign_in(State(state): State<Shared>, request: Request) -> Response {
    if !state.auth.takes_passwords() {
        return refusal(
            StatusCode::NOT_FOUND,
            PasswordRefusal::NotOffered,
            "nobody signs in to this server with a password",
            None,
        );
    }
    let place = origin_of(&state, &request).1;
    let body = axum::body::to_bytes(request.into_body(), BODY).await;
    let ask = body
        .ok()
        .and_then(|bytes| serde_json::from_slice::<PasswordSignIn>(&bytes).ok());
    let Some(ask) = ask else {
        return refusal(
            StatusCode::BAD_REQUEST,
            PasswordRefusal::Unknown,
            "send {\"name\", \"password\", \"device\"} as JSON",
            None,
        );
    };
    let typed = Typed {
        name: &ask.name,
        password: &ask.password,
        place: &place,
        kind: SessionKind::Device,
        device: device_hint(&ask.device),
        remember: state.auth.remembers(),
    };
    match open(&state, typed).await {
        Ok((_, Collected::Credential(credential))) => Json(credential).into_response(),
        Ok(_) => refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            PasswordRefusal::Unavailable,
            "no credential could be made",
            None,
        ),
        Err(refused) => {
            let (error, said, wait) = match refused {
                Refused::Wrong => (
                    PasswordRefusal::WrongPassword,
                    "the name and the password are not those of a user",
                    None,
                ),
                Refused::TooMany(wait) => (
                    PasswordRefusal::TooManyAttempts,
                    "too many attempts: wait before the next one",
                    Some(wait),
                ),
                Refused::Unavailable => (
                    PasswordRefusal::Unavailable,
                    "the server cannot sign anybody in now",
                    None,
                ),
            };
            refused.on(refusal(refused.status(), error, said, wait))
        }
    }
}

fn refusal(
    status: StatusCode,
    error: PasswordRefusal,
    said: &str,
    retry_after: Option<u64>,
) -> Response {
    let body = PasswordRefusalBody {
        error,
        error_description: said.to_string(),
        retry_after,
    };
    (status, Json(body)).into_response()
}

/// Where a browser that was just let in goes: first to choose a password,
/// when its user has none, it may, and it goes to their `home`, by any of its
/// addresses. From then on they need no other device to sign in.
pub(crate) fn first(
    state: &Shared,
    principal: &Principal,
    first_day: Option<FirstDay>,
    home: &str,
    to: String,
) -> String {
    let may = state.auth.may_choose_password(principal, first_day);
    match state.auth.has_password(&principal.name) {
        Some(false) if may && to == home => {
            format!("{PASSWORD_PATH}?next={}", percent_encode(&to))
        }
        _ => to,
    }
}

#[derive(Deserialize)]
pub(crate) struct PageQuery {
    /// Where it goes on to; its presence makes this a step of coming in.
    next: Option<String>,
}

/// The user of a request who may choose a password here: signed in with a
/// session of their own, not a program that acts for somebody.
fn chooser(caller: &Caller) -> Option<(&Principal, &str)> {
    let principal = caller.principal.as_ref().filter(|_| caller.is_person())?;
    Some((principal, caller.session.as_deref()?))
}

/// How the page is drawn for `caller`: whether they have a password, and
/// whether it is asked before another is taken.
async fn choose<'a>(state: &Shared, caller: &'a Caller) -> Option<(Choose, &'a Principal)> {
    let (principal, session) = chooser(caller)?;
    if !state.auth.may_choose_password(principal, caller.first_day) {
        return None;
    }
    let has = state.auth.has_password(&principal.name)?;
    // Another device's word lets one in, and changes nobody's password.
    let fresh = caller.first_day.is_none()
        && state
            .auth
            .age_of(session)
            .await
            .is_some_and(|age| age <= FRESH);
    let how = match (has, fresh) {
        (false, _) => Choose::First,
        (true, true) => Choose::Another,
        (true, false) => Choose::Change,
    };
    Some((how, principal))
}

/// `GET /password`.
pub(crate) async fn password_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Response {
    let Some((how, principal)) = choose(&state, &caller).await else {
        return none_here(&state, &caller);
    };
    let cx = state.ctx(&headers, &caller, None);
    let next = query.next.as_deref().map(safe_local_path);
    let shown = state.auth.shown_name(&principal.name);
    page(view::choose(
        &cx,
        &view::Whose {
            name: &principal.name,
            shown: &shown,
        },
        caller.csrf.as_deref().unwrap_or_default(),
        how,
        next.as_deref(),
        None,
    ))
}

/// Somebody who cannot have a password here goes home; who is not signed in
/// signs in first.
fn none_here(state: &Shared, caller: &Caller) -> Response {
    match &caller.principal {
        Some(_) => Redirect::to(&crate::home_of(state, caller)).into_response(),
        None => Redirect::to(&format!("/login?next={PASSWORD_PATH}")).into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct PasswordForm {
    #[serde(default)]
    csrf: String,
    /// The one they have, when it is asked.
    #[serde(default)]
    current: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    next: Option<String>,
}

/// `POST /password`: takes the new password of whoever is signed in.
pub(crate) async fn choose_password(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    peer: sso::Peer,
    headers: HeaderMap,
    Form(form): Form<PasswordForm>,
) -> Response {
    if !from_this_site(&headers) || !caller.csrf_matches(&form.csrf) {
        return expired(&state, &caller, &headers, PASSWORD_PATH);
    }
    let Some((how, principal)) = choose(&state, &caller).await else {
        return none_here(&state, &caller);
    };
    let next = form.next.as_deref().map(safe_local_path);
    let mut wrong = None;
    if how == Choose::Change {
        let place = sso::place(&state, &headers, peer);
        let right = state
            .auth
            .by_password(&principal.name, &form.current, &place, time::now_unix())
            .await;
        wrong = match right {
            Ok(Some(_)) => None,
            Ok(None) => Some((view::Field::Current, PasswordError::Common)),
            Err(error) => Some((view::Field::Current, error)),
        };
    }
    if wrong.is_none() {
        let set = state
            .auth
            .set_password(
                &principal.name,
                &principal.name,
                &form.password,
                caller.session.as_deref(),
            )
            .await;
        match set {
            Ok(true) => {
                let home = crate::home_of(&state, &caller);
                let to = next.filter(|next| next != "/").unwrap_or(home);
                return Redirect::to(&to).into_response();
            }
            Ok(false) => return none_here(&state, &caller),
            Err(error) => wrong = Some((view::Field::New, error)),
        }
    }
    let status = match &wrong {
        Some((_, PasswordError::TooMany { .. })) => StatusCode::TOO_MANY_REQUESTS,
        Some((_, PasswordError::Unavailable(_))) => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    };
    let cx = state.ctx(&headers, &caller, None);
    let shown = state.auth.shown_name(&principal.name);
    let markup = view::choose(
        &cx,
        &view::Whose {
            name: &principal.name,
            shown: &shown,
        },
        caller.csrf.as_deref().unwrap_or_default(),
        how,
        next.as_deref(),
        wrong.as_ref(),
    );
    (status, page(markup)).into_response()
}
