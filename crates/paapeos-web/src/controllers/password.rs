//! Signing in with a name and a password (ADR 89): the form of the sign-in
//! page, the same for a program, and the page where a user chooses theirs.

use crate::auth::{
    device_hint, device_label, Caller, Collected, OpenError, SessionCookie, Via, PASSWORD_FRESH,
};
use crate::controllers::device::{from_this_site, inside_of, no_longer_waits, origin_of, place_of};
use crate::controllers::pages::expired;
use crate::controllers::second_factor;
use crate::controllers::session::{entrance, Entrance};
use crate::controllers::sso;
use crate::gate_view::password::{self as view, Choose};
use crate::{landing, page, percent_encode, safe_local_path, Shared};
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, FromRequest as _, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Form, Json};
use paapeos_app::device_login::SERVER;
use paapeos_app::device_notices::password_words;
use paapeos_app::passwords::{Checked, PasswordError};
use paapeos_app::people::Directory;
use paapeos_app::second_factor::SignIn;
use paapeos_app::sessions::{FirstDay, SessionError};
use paapeos_core::events::{EventKind, PasswordChange};
use paapeos_core::model::{time, Principal};
use paapeos_core::roster::Person;
use paapeos_core::session::{PasswordRefusal, PasswordRefusalBody, PasswordSignIn, SessionKind};
use serde::de::DeserializeOwned;
use serde::Deserialize;

/// Where a user chooses their password.
pub(crate) const PASSWORD_PATH: &str = "/password";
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
    pub(crate) fn status(&self) -> StatusCode {
        match self {
            Refused::Wrong => StatusCode::UNAUTHORIZED,
            Refused::TooMany(_) => StatusCode::TOO_MANY_REQUESTS,
            Refused::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    /// Says when to come back, to whoever is told to wait.
    pub(crate) fn on(&self, response: Response) -> Response {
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
    /// The page it goes on to.
    pub(crate) next: &'a str,
}

/// What a name and a password that are right open.
pub(crate) enum Entered {
    /// A session.
    In(Principal, Collected),
    /// Nothing yet: a code is asked too (ADR 90), and this ticket names the
    /// sign-in that waits for it.
    AsksCode(String),
}

/// Opens a session for the user whose name and password were typed; for one
/// who has a second factor, has the sign-in wait for its code.
pub(crate) async fn open(state: &Shared, typed: Typed<'_>) -> Result<Entered, Refused> {
    let now = time::now_unix();
    let person = state
        .auth
        .look_at_password(typed.name, typed.password, typed.place, now)
        .await
        .map_err(|error| match error {
            PasswordError::TooMany { wait } => Refused::TooMany(wait),
            _ => Refused::Unavailable,
        })?;
    let Some((person, checked)) = person else {
        state.auth.refused_password(typed.place).await;
        return Err(Refused::Wrong);
    };
    // What cannot be read is no "none": nobody comes in without the code that
    // may be asked of them.
    let second = state.auth.second_factor(&person.name).await;
    let second = second.map_err(|error| {
        eprintln!("paapeos-web: {error}");
        Refused::Unavailable
    })?;
    let sign_in = SignIn {
        name: person.name.clone(),
        generation: person.generation,
        password: checked,
        typed: typed.name.to_string(),
        kind: typed.kind,
        device: typed.device,
        remember: typed.remember,
        next: typed.next.to_string(),
    };
    if second.is_some() {
        let ticket = state.auth.wait_for_code(sign_in);
        return ticket
            .map(Entered::AsksCode)
            .map_err(|_| Refused::Unavailable);
    }
    state.auth.came_in(&person, typed.place, 1);
    // One that confirms nothing is asked for again (ADR 89).
    let confirms = !sign_in.password.unproven;
    let (principal, opened) = open_session(state, person, sign_in).await?;
    if let Some(session) = opened.session().filter(|_| confirms) {
        state.auth.note_typed(&principal.name, session, now);
    }
    Ok(Entered::In(principal, opened))
}

/// Opens the session of `sign_in` for `person`, who gave all that was asked.
pub(crate) async fn open_session(
    state: &Shared,
    person: Person,
    sign_in: SignIn,
) -> Result<(Principal, Collected), Refused> {
    let SignIn {
        password,
        kind,
        device,
        remember,
        ..
    } = sign_in;
    let opened = state
        .auth
        .open_for(&person, &password, kind, device, remember)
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
        next: form.next,
    };
    let refused = match open(state, typed).await {
        Ok(Entered::In(principal, Collected::Cookie(cookie))) => {
            return let_in(state, caller, headers, principal, &cookie, form.next).await;
        }
        Ok(Entered::AsksCode(ticket)) => return second_factor::asks(&ticket),
        Ok(Entered::In(..)) => Refused::Unavailable,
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

/// The answer to a browser that is in: its `cookie`, in the place of the
/// session it had, and the page it asked for.
pub(crate) async fn let_in(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
    principal: Principal,
    cookie: &SessionCookie,
    next: &str,
) -> Response {
    let old = crate::session_cookie(headers);
    state.auth.replace_session(caller, old).await;
    let to = landing(state, principal.clone(), next);
    let to = second_factor::offered_with(state, cookie, &principal, to).await;
    let to = crate::reach::sent(&to);
    let opened = [(header::SET_COOKIE, cookie.header())];
    let response = (opened, Redirect::to(&to)).into_response();
    no_longer_waits(state, headers, response).await
}

/// `POST /api/v1/session/password`: a program signs in for whoever typed
/// their name and password into it, and gets a credential of its own.
pub(crate) async fn api_sign_in(State(state): State<Shared>, request: Request) -> Response {
    if !state.auth.takes_passwords() {
        return refusal(
            StatusCode::NOT_FOUND,
            PasswordRefusal::NotOffered,
            "nobody signs in to this server with a password",
        );
    }
    let place = origin_of(&state, &request).1;
    let fields = "{\"name\", \"password\", \"device\"}";
    let ask: PasswordSignIn = match sent_as_json(&state, request, fields).await {
        Ok(ask) => ask,
        Err(refused) => return refused,
    };
    let typed = Typed {
        name: &ask.name,
        password: &ask.password,
        place: &place,
        kind: SessionKind::Device,
        device: device_hint(&ask.device),
        remember: state.auth.remembers(),
        next: "/",
    };
    match open(&state, typed).await {
        Ok(Entered::In(_, collected)) => collected_by_a_program(collected),
        Ok(Entered::AsksCode(ticket)) => {
            let body = PasswordRefusalBody {
                error: PasswordRefusal::SecondFactor,
                error_description: "the password is right: send the ticket and a code of the \
                                    authenticator app to POST /api/v1/session/code"
                    .to_string(),
                retry_after: None,
                ticket: Some(ticket),
            };
            (StatusCode::UNAUTHORIZED, Json(body)).into_response()
        }
        Err(Refused::Wrong) => refusal(
            StatusCode::UNAUTHORIZED,
            PasswordRefusal::WrongPassword,
            "the name and the password are not those of a user",
        ),
        Err(refused) => refused_a_program(&refused),
    }
}

/// The body of a sign-in that a program sent, whose `fields` are named to who
/// sent something else.
pub(crate) async fn sent_as_json<T: DeserializeOwned>(
    state: &Shared,
    mut request: Request,
    fields: &str,
) -> Result<T, Response> {
    DefaultBodyLimit::max(BODY).apply(&mut request);
    match Json::<T>::from_request(request, state).await {
        Ok(Json(ask)) => Ok(ask),
        Err(rejection) => {
            // What a page of another site may send without asking is a form,
            // and would spend the attempts of whoever reads that page.
            let status = match rejection {
                JsonRejection::MissingJsonContentType(_) => StatusCode::UNSUPPORTED_MEDIA_TYPE,
                _ => StatusCode::BAD_REQUEST,
            };
            let said = format!("send {fields} as application/json");
            Err(refusal(status, PasswordRefusal::Unknown, &said))
        }
    }
}

/// The answer to a program that signed in.
pub(crate) fn collected_by_a_program(collected: Collected) -> Response {
    match collected {
        Collected::Credential(credential) => Json(credential).into_response(),
        _ => refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            PasswordRefusal::Unavailable,
            "no credential could be made",
        ),
    }
}

/// The answer to a program for which nothing was looked at.
pub(crate) fn refused_a_program(refused: &Refused) -> Response {
    let (error, said, retry_after) = match refused {
        Refused::TooMany(wait) => (
            PasswordRefusal::TooManyAttempts,
            "too many attempts: wait before the next one",
            Some(*wait),
        ),
        _ => (
            PasswordRefusal::Unavailable,
            "the server cannot sign anybody in now",
            None,
        ),
    };
    let status = match refused {
        Refused::Wrong => StatusCode::SERVICE_UNAVAILABLE,
        other => other.status(),
    };
    let body = PasswordRefusalBody {
        error,
        error_description: said.to_string(),
        retry_after,
        ticket: None,
    };
    refused.on((status, Json(body)).into_response())
}

pub(crate) fn refusal(status: StatusCode, error: PasswordRefusal, said: &str) -> Response {
    let body = PasswordRefusalBody {
        error,
        error_description: said.to_string(),
        retry_after: None,
        ticket: None,
    };
    (status, Json(body)).into_response()
}

/// How a password came to be another one, or none.
pub(crate) enum Changed<'a> {
    /// Its user chose it on `device`, which is at `from`.
    Here {
        first: bool,
        device: &'a str,
        from: &'a str,
    },
    /// The server's own command set it.
    ByTheServer { first: bool },
    /// It went with the approval of the `device` it was chosen on, which `by`
    /// undid.
    Undone { by: &'a str, device: &'a str },
}

/// Tells the user `name` what was done to their password: among their own
/// notices, and nobody else's. One that cannot be kept stops nothing, since
/// the audit log has it too.
pub(crate) async fn tell_of_password(state: &Shared, name: &str, how: Changed<'_>) {
    let set = |first| match first {
        true => PasswordChange::Created,
        false => PasswordChange::Changed,
    };
    let (what, device, from, by) = match how {
        Changed::Here {
            first,
            device,
            from,
        } => (set(first), device, from, ""),
        Changed::ByTheServer { first } => (set(first), "", "", SERVER),
        Changed::Undone { by, device } => (PasswordChange::Removed, device, "", by),
    };
    let roster = state.auth.roster();
    let (Some(notifier), Some(person)) = (state.service.notifier(), roster.get(name)) else {
        return;
    };
    // For a client that reads the event as it is stored: everybody else is
    // told in their own language, from the parts.
    let lang = state.server.default_lang;
    let (subject, text) = password_words(what, device, from, by, &state.i18n, lang);
    let notice = EventKind::PasswordChanged {
        subject,
        text,
        what,
        device: device.to_string(),
        from: from.to_string(),
        by: by.to_string(),
    };
    let told = notifier.device_admitted(&person.name, person.generation, notice, time::now_unix());
    if told.await.is_err() {
        eprintln!("paapeos-web: a password that changed could not be put among the notifications");
    }
}

/// Where a browser that was just let in goes: first to choose a password,
/// when its user has none, it may, and it goes to their `home`, by any of its
/// addresses. From then on they need no other device to sign in. Who has one
/// is offered a second factor there, once.
pub(crate) async fn first(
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
        _ => second_factor::offered_first(state, principal, first_day, home, to).await,
    }
}

#[derive(Deserialize)]
pub(crate) struct PageQuery {
    /// Where it goes on to; its presence makes this a step of coming in.
    next: Option<String>,
}

/// The user of a request who may choose a password here: signed in with a
/// session of their own in a browser, not a program, which this page asks for
/// no password when it was just let in.
pub(crate) fn chooser(caller: &Caller) -> Option<(&Principal, &str)> {
    let principal = caller.principal.as_ref().filter(|_| caller.is_person())?;
    let session = caller.session.as_deref();
    Some((principal, session.filter(|_| caller.via == Via::Session)?))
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
            .is_some_and(|age| age < PASSWORD_FRESH);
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
        return none_here(&state, &caller, PASSWORD_PATH);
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
/// signs in first, and comes back to `path`.
pub(crate) fn none_here(state: &Shared, caller: &Caller, path: &str) -> Response {
    match &caller.principal {
        Some(_) => Redirect::to(&crate::home_of(state, caller)).into_response(),
        None => Redirect::to(&format!("/login?next={path}")).into_response(),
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

/// Makes `password` the one of whoever is signed in, who gave the `current`
/// one when it was asked, and tells them. `false` when they are nobody here.
pub(crate) async fn chosen(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
    peer: sso::Peer,
    password: &str,
    current: Option<&Checked>,
) -> Result<bool, PasswordError> {
    let Some((principal, session)) = chooser(caller) else {
        return Ok(false);
    };
    let name = &principal.name;
    let first = state.auth.has_password(name) == Some(false);
    let now = time::now_unix();
    let set = state
        .auth
        .set_password(name, name, password, Some(session), current)
        .await?;
    if !set {
        return Ok(false);
    }
    if first {
        // Typed here, by whoever turns a second factor on next.
        state.auth.note_typed(name, session, now);
    }
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let how = Changed::Here {
        first,
        device: &device_label(user_agent),
        from: &place_of(state, headers, sso::peer_of(peer)).0,
    };
    tell_of_password(state, name, how).await;
    Ok(true)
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
        return none_here(&state, &caller, PASSWORD_PATH);
    };
    let next = form.next.as_deref().map(safe_local_path);
    let mut wrong = None;
    let mut current = None;
    if how == Choose::Change {
        let place = sso::place(&state, &headers, peer);
        let right = state
            .auth
            .by_password(&principal.name, &form.current, &place, time::now_unix())
            .await;
        wrong = match right {
            Ok(Some((_, checked))) => {
                current = Some(checked);
                None
            }
            Ok(None) => Some((view::Field::Current, PasswordError::Common)),
            Err(error) => Some((view::Field::Current, error)),
        };
    }
    if wrong.is_none() {
        let password = &form.password;
        let set = chosen(&state, &caller, &headers, peer, password, current.as_ref());
        match set.await {
            Ok(true) => {
                let home = crate::home_of(&state, &caller);
                let to = next.filter(|next| next != "/");
                let to = to.unwrap_or_else(|| home.clone());
                let day = caller.first_day;
                let to = match how {
                    // The way in goes on: this password was its first half.
                    Choose::First => {
                        second_factor::offered_first(&state, principal, day, &home, to).await
                    }
                    _ => to,
                };
                return Redirect::to(&to).into_response();
            }
            Ok(false) => return none_here(&state, &caller, PASSWORD_PATH),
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
