//! The second factor of a user (ADR 90): the code asked after the right
//! password, the same for a program, and what its user is told. The page
//! where it is turned on and off is in [`turning`].

mod turning;

pub(crate) use turning::{
    asked_by_an_application, offered_first, offered_with, second_factor_page, turn, way,
};

use crate::auth::{Caller, CodeError, Collected, SessionCookie, CODE_COOKIE};
use crate::controllers::device::{from_this_site, inside_of, origin_of, place_of, with_cookie};
use crate::controllers::password::{
    collected_by_a_program, let_in, open_session, refusal, refused_a_program, sent_as_json, Refused,
};
use crate::controllers::session::{entrance, Entrance};
use crate::controllers::sso;
use crate::gate_view::second_factor::{self as view, Wrong};
use crate::{cookie_value, landing, page, Shared};
use axum::extract::{Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Form};
use paapeos_app::device_login::SERVER;
use paapeos_app::device_notices::second_factor_words;
use paapeos_app::second_factor::{Answer, SignIn, With};
use paapeos_core::events::{EventKind, SecondFactorChange};
use paapeos_core::model::time;
use paapeos_core::session::{CodeSignIn, PasswordRefusal, SessionKind};
use serde::Deserialize;

/// Where a code is asked for, after the right password.
pub(crate) const CODE_PATH: &str = "/login/code";
/// Where a user turns their second factor on and off.
pub(crate) const SECOND_FACTOR_PATH: &str = "/second-factor";
/// How many attempts were right once a code was: the password's and its own.
const BOTH: u32 = 2;

/// The answer to a browser whose password was right: a code is asked too, and
/// `ticket` names the sign-in that waits for it. No session exists yet.
pub(crate) fn asks(ticket: &str) -> Response {
    let waits = [(header::SET_COOKIE, SessionCookie::code(ticket))];
    let to = crate::reach::sent(CODE_PATH);
    (waits, Redirect::to(&to)).into_response()
}

fn said_wait(wrong: Option<Wrong>, mut response: Response) -> Response {
    if let Some(Wrong::TooMany(wait)) = wrong {
        if let Ok(value) = HeaderValue::from_str(&wait.to_string()) {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
    }
    response
}

fn status_of(wrong: Option<Wrong>, wrong_code: StatusCode) -> StatusCode {
    match wrong {
        None => StatusCode::OK,
        Some(Wrong::TooMany(_)) => StatusCode::TOO_MANY_REQUESTS,
        Some(Wrong::Unavailable) => StatusCode::SERVICE_UNAVAILABLE,
        Some(_) => wrong_code,
    }
}

impl From<CodeError> for Wrong {
    fn from(error: CodeError) -> Wrong {
        match error {
            CodeError::TooMany(wait) => Wrong::TooMany(wait),
            CodeError::Unavailable => Wrong::Unavailable,
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct CodeQuery {
    /// `recovery`: a recovery code is typed.
    #[serde(default)]
    with: String,
}

/// `GET /login/code`: the field of the code, for the browser whose sign-in
/// waits for one.
pub(crate) async fn code_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    peer: sso::Peer,
    headers: HeaderMap,
    Query(query): Query<CodeQuery>,
) -> Response {
    let ticket = cookie_value(&headers, CODE_COOKIE).unwrap_or_default();
    match state.auth.waits_for_code(ticket, SessionKind::Browser) {
        Some((_, true)) => {
            let cx = state.ctx(&headers, &caller, None);
            page(view::asks(&cx, query.with == "recovery", None))
        }
        waited => {
            let over = waited.map(|(over, _)| over);
            over_page(&state, &caller, peer, &headers, over.as_ref()).await
        }
    }
}

/// A sign-in that is over: its name and password are typed again. Whoever is
/// in goes home: they pressed the button twice, or went back.
async fn over_page(
    state: &Shared,
    caller: &Caller,
    peer: sso::Peer,
    headers: &HeaderMap,
    over: Option<&SignIn>,
) -> Response {
    let response = match (over, &caller.principal) {
        (None, Some(principal)) => {
            Redirect::to(&landing(state, principal.clone(), "/")).into_response()
        }
        _ => {
            let entrance_ = Entrance {
                next: over.map_or("/", |over| &over.next),
                wrong: Some("second.over"),
                name: over.map_or("", |over| &over.typed),
                ..Entrance::default()
            };
            let inside = inside_of(state, headers, sso::peer_of(peer));
            let markup = entrance(state, caller, headers, inside, entrance_).await;
            page(markup)
        }
    };
    with_cookie(response, &SessionCookie::clear_code())
}

/// `page` in answer to a code that was sent and signs nobody in; a browser
/// that is in already is sent on as it was.
fn refused(mut page: Response) -> Response {
    if page.status() == StatusCode::OK {
        *page.status_mut() = StatusCode::UNAUTHORIZED;
    }
    page
}

#[derive(Deserialize)]
pub(crate) struct CodeForm {
    #[serde(default)]
    code: String,
    /// `recovery`: the page of a recovery code sent it.
    #[serde(default)]
    with: String,
}

/// `POST /login/code`: the browser is in, or types another code, or begins
/// again. The cookie, which no other site can send or plant, says that this
/// browser typed the password.
pub(crate) async fn code_typed(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    peer: sso::Peer,
    headers: HeaderMap,
    Form(form): Form<CodeForm>,
) -> Response {
    if !from_this_site(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let ticket = cookie_value(&headers, CODE_COOKIE).unwrap_or_default();
    let (from, place) = place_of(&state, &headers, sso::peer_of(peer));
    let kind = SessionKind::Browser;
    let answered = state.auth.answer_code(ticket, kind, &form.code, &place);
    let recovery = form.with == "recovery";
    let wrong = match answered.await {
        Ok((Answer::Right(sign_in, with), Some(person))) => {
            state.auth.came_in(&person, &place, BOTH);
            if matches!(with, With::Recovery { .. }) {
                tell_of_recovery(&state, &person.name, &sign_in.device, &from).await;
            }
            let next = sign_in.next.clone();
            let over = sign_in.clone();
            match open_session(&state, person, *sign_in).await {
                Ok((principal, Collected::Cookie(cookie))) => {
                    // An application that asks for a code (ADR 85) has it.
                    if let (Some(openid), Some((id, _))) =
                        (&state.auth.openid, cookie.value.split_once('.'))
                    {
                        openid.proved(id, time::now_unix());
                    }
                    let response =
                        let_in(&state, &caller, &headers, principal, &cookie, &next).await;
                    return with_cookie(response, &SessionCookie::clear_code());
                }
                Ok(_) => Wrong::Unavailable,
                // The password was changed or taken back meanwhile.
                Err(Refused::Wrong) => {
                    let over = over_page(&state, &caller, peer, &headers, Some(&over)).await;
                    return refused(over);
                }
                Err(Refused::TooMany(wait)) => Wrong::TooMany(wait),
                Err(Refused::Unavailable) => Wrong::Unavailable,
            }
        }
        Ok((Answer::Wrong(_), _)) => {
            state.auth.refused_code(&place).await;
            match recovery {
                true => Wrong::Recovery,
                false => Wrong::Code,
            }
        }
        Ok((Answer::Over(over), person)) => {
            if person.is_some() {
                // It was looked at, and was the last.
                state.auth.refused_code(&place).await;
            }
            return refused(over_page(&state, &caller, peer, &headers, over.as_deref()).await);
        }
        Ok((Answer::Right(..), None)) => Wrong::Unavailable,
        Err(error) => error.into(),
    };
    let cx = state.ctx(&headers, &caller, None);
    let markup = view::asks(&cx, recovery, Some(wrong));
    let status = status_of(Some(wrong), StatusCode::UNAUTHORIZED);
    said_wait(Some(wrong), (status, page(markup)).into_response())
}

/// `POST /api/v1/session/code`: the code of a program that signed in with a
/// name and a password, and the answer that they alone get where no code is
/// asked.
pub(crate) async fn api_code(State(state): State<Shared>, request: Request) -> Response {
    let (from, place) = origin_of(&state, &request);
    let ask: CodeSignIn = match sent_as_json(&state, request, "{\"ticket\", \"code\"}").await {
        Ok(ask) => ask,
        Err(refused) => return refused,
    };
    let kind = SessionKind::Device;
    let answered = state.auth.answer_code(&ask.ticket, kind, &ask.code, &place);
    let over = || {
        refusal(
            StatusCode::UNAUTHORIZED,
            PasswordRefusal::SignInOver,
            "that sign-in is over: send the name and the password again",
        )
    };
    match answered.await {
        Ok((Answer::Right(sign_in, with), Some(person))) => {
            state.auth.came_in(&person, &place, BOTH);
            if matches!(with, With::Recovery { .. }) {
                tell_of_recovery(&state, &person.name, &sign_in.device, &from).await;
            }
            match open_session(&state, person, *sign_in).await {
                Ok((_, collected)) => collected_by_a_program(collected),
                Err(Refused::Wrong) => over(),
                Err(refused) => refused_a_program(&refused),
            }
        }
        Ok((Answer::Wrong(_), _)) => {
            state.auth.refused_code(&place).await;
            refusal(
                StatusCode::UNAUTHORIZED,
                PasswordRefusal::WrongCode,
                "the code is not right, or was used before",
            )
        }
        Ok((Answer::Over(_), person)) => {
            if person.is_some() {
                state.auth.refused_code(&place).await;
            }
            over()
        }
        Ok((Answer::Right(..), None)) => refused_a_program(&Refused::Unavailable),
        Err(CodeError::TooMany(wait)) => refused_a_program(&Refused::TooMany(wait)),
        Err(CodeError::Unavailable) => refused_a_program(&Refused::Unavailable),
    }
}

/// What was done to a second factor, and by whom.
pub(crate) enum Done<'a> {
    /// Its user did it on `device`, which is at `from`.
    Here {
        what: SecondFactorChange,
        device: &'a str,
        from: &'a str,
    },
    /// The server's own command turned it off.
    ByTheServer,
    /// It went with the approval of the `device` it was turned on from, which
    /// `by` undid.
    Undone { by: &'a str, device: &'a str },
}

pub(crate) async fn tell_of_recovery(state: &Shared, name: &str, device: &str, from: &str) {
    let used = Done::Here {
        what: SecondFactorChange::RecoveryUsed,
        device,
        from,
    };
    tell_of_second_factor(state, name, used).await;
}

/// Tells the user `name` what was done to their second factor: among their
/// own notices, and nobody else's. One that cannot be kept stops nothing,
/// since the audit log has it too.
pub(crate) async fn tell_of_second_factor(state: &Shared, name: &str, how: Done<'_>) {
    let (what, device, from, by) = match how {
        Done::Here { what, device, from } => (what, device, from, ""),
        Done::ByTheServer => (SecondFactorChange::TurnedOff, "", "", SERVER),
        Done::Undone { by, device } => (SecondFactorChange::Removed, device, "", by),
    };
    let roster = state.auth.roster();
    let (Some(notifier), Some(person)) = (state.service.notifier(), roster.get(name)) else {
        return;
    };
    // As with a password: for a client that reads the event as it is stored.
    let lang = state.server.default_lang;
    let (subject, text) = second_factor_words(what, device, from, by, &state.i18n, lang);
    let notice = EventKind::SecondFactorChanged {
        subject,
        text,
        what,
        device: device.to_string(),
        from: from.to_string(),
        by: by.to_string(),
    };
    let told = notifier.device_admitted(&person.name, person.generation, notice, time::now_unix());
    if told.await.is_err() {
        eprintln!(
            "paapeos-web: a second factor that changed could not be put among the notifications"
        );
    }
}
