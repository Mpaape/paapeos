//! `/second-factor`: where a user turns their second factor on and off (ADR
//! 90). Each step is a `POST` of a page of this site and answers with the
//! page of the next one; where the path ends goes with it, and is always a
//! page of this server.

use super::{
    asks, said_wait, status_of, tell_of_second_factor, view, Done, Wrong, BOTH, SECOND_FACTOR_PATH,
};
use crate::auth::{device_label, Caller, Collected, SessionCookie, Via};
use crate::controllers::device::{from_this_site, place_of, reader};
use crate::controllers::pages::expired;
use crate::controllers::password::{self, let_in, none_here, Entered, Refused, Typed};
use crate::controllers::sso;
use crate::gate_view::second_factor::not_yet::{self, Helps, NotYet, Why};
use crate::gate_view::second_factor::turning::{self as path_view, App, Path};
use crate::{landing, page, percent_encode, safe_local_path, Shared};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Form};
use paapeos_app::passwords::PasswordError;
use paapeos_app::people::Directory as _;
use paapeos_app::screens::programs::Reader;
use paapeos_app::second_factor::SecondFactorError;
use paapeos_app::sessions::FirstDay;
use paapeos_core::events::SecondFactorChange;
use paapeos_core::model::{time, Principal};
use paapeos_core::session::SessionKind;
use serde::Deserialize;

/// The offer, whatever else the page would be.
const OFFER: &str = "offer";

/// `/second-factor`, going on to `next`, with what the reader said of their
/// authenticator app.
pub(crate) fn way(next: &str, app: Option<&str>) -> String {
    let next = (next != "/").then(|| format!("next={}", percent_encode(next)));
    let app = app.map(|app| format!("app={app}"));
    let query: Vec<String> = app.into_iter().chain(next).collect();
    match query.is_empty() {
        true => SECOND_FACTOR_PATH.to_string(),
        false => format!("{SECOND_FACTOR_PATH}?{}", query.join("&")),
    }
}

/// Where whoever was just signed in goes, who would go `to`: first to the
/// offer of a second factor, once, when that is their `home` and no page they
/// asked for.
pub(crate) async fn offered_first(
    state: &Shared,
    principal: &Principal,
    first_day: Option<FirstDay>,
    home: &str,
    to: String,
) -> String {
    if to != home || !state.auth.offers_second_factor(principal, first_day).await {
        return to;
    }
    let next = percent_encode(&to);
    format!("{SECOND_FACTOR_PATH}?why={OFFER}&next={next}")
}

/// The same, for the browser that was given `cookie`.
pub(crate) async fn offered_with(
    state: &Shared,
    cookie: &SessionCookie,
    principal: &Principal,
    to: String,
) -> String {
    let home = landing(state, principal.clone(), "/");
    if to != home {
        return to;
    }
    match state.auth.resume(&cookie.value, time::now_unix()).await {
        Some(session) => {
            offered_first(state, &session.principal, session.first_day, &home, to).await
        }
        None => to,
    }
}

/// What the caller may do here.
enum Here {
    /// Turn it on or off: the user and their session, which may be of an
    /// application on their own device.
    May(Principal, String),
    /// Choose a password first, which it is asked after.
    NoPassword(Principal, String),
    /// Not yet, from this session.
    NotYet(Principal, String, Why),
    /// Nothing: they are no user of this server, or not signed in.
    Nothing,
}

/// Who turns their own second factor on or off here: whoever may choose the
/// password it goes with, and has one. Everybody else who is a user is told
/// what they can do.
fn here(state: &Shared, caller: &Caller) -> Here {
    let Some((who, session)) = caller.person_in_session() else {
        return Here::Nothing;
    };
    let Some(has) = state.auth.has_password(&who.name) else {
        return Here::Nothing;
    };
    let (user, session) = (who.clone(), session.to_string());
    if !state.auth.may_choose_password(who, caller.first_day) {
        let whole = state.auth.roster().role(&who.name) == Some(who.role);
        let why = match caller.first_day.filter(|_| whole) {
            Some(day) => Why::FirstDay {
                since: day.since,
                until: day.until(),
            },
            None => Why::Role,
        };
        return Here::NotYet(user, session, why);
    }
    match has {
        true => Here::May(user, session),
        false => Here::NoPassword(user, session),
    }
}

/// One request to this page.
struct Turning<'a> {
    state: &'a Shared,
    caller: &'a Caller,
    headers: &'a HeaderMap,
    /// Where it ends.
    next: String,
    /// The application that waits there.
    app: Option<String>,
}

impl<'a> Turning<'a> {
    fn new(
        state: &'a Shared,
        caller: &'a Caller,
        headers: &'a HeaderMap,
        next: Option<&str>,
    ) -> Turning<'a> {
        // It never ends where it began.
        let next = next
            .map(safe_local_path)
            .filter(|next| !next.starts_with(SECOND_FACTOR_PATH))
            .unwrap_or_else(|| "/".to_string());
        let clients = state.auth.openid.as_deref().map(|openid| openid.clients());
        let app = crate::controllers::openid::application_of(clients, &next).map(|(app, _)| app);
        Turning {
            state,
            caller,
            headers,
            next,
            app,
        }
    }

    fn cx(&self) -> crate::views::Ctx<'_> {
        self.state.ctx(self.headers, self.caller, None)
    }

    fn path<'s>(&'s self, name: &'s str) -> Path<'s> {
        Path {
            name,
            csrf: self.caller.csrf.as_deref().unwrap_or_default(),
            next: &self.next,
            app: self.app.as_deref(),
        }
    }

    fn unavailable(&self, error: &SecondFactorError) -> Response {
        eprintln!("paapeos-web: {error}");
        let markup = view::unavailable(&self.cx());
        answer(Some(Wrong::Unavailable), markup)
    }

    /// The page as it stands now for the user `name` in `session`, with what
    /// is `wrong`.
    async fn drawn(
        &self,
        name: &str,
        session: &str,
        query: &PageQuery,
        wrong: Option<Wrong>,
    ) -> Response {
        let cx = self.cx();
        let (auth, path) = (&self.state.auth, self.path(name));
        match auth.second_factor(name).await {
            Ok(Some(standing)) => {
                return answer(wrong, view::is_on(&cx, &path, standing, wrong));
            }
            Ok(None) => {}
            Err(error) => return self.unavailable(&error),
        }
        let offered = query.why == OFFER && wrong.is_none();
        let key = match auth.second_factor_offer(name, session) {
            Ok(key) => key.filter(|_| !offered),
            Err(error) => return self.unavailable(&error),
        };
        if let Some(key) = key {
            let (app, store) = (App::of(&query.app), self.store());
            let markup = path_view::authenticator(&cx, &path, &key, app, store, wrong);
            return answer(wrong, markup);
        }
        let older = auth.applications_without_codes(name).await;
        if wrong.is_none() && (offered || auth.typed_in(name, session).is_some()) {
            return page(path_view::offer(&cx, &path, &older));
        }
        // Whoever was away for long, installing an app, reads why it is asked.
        let late = auth.second_factor_ran_late(name, session);
        let said = wrong.or(late.then_some(Wrong::Late));
        answer(wrong, path_view::password(&cx, &path, &older, said))
    }

    /// The store of the telephone that reads the page, searched for the kind
    /// of app that is needed.
    fn store(&self) -> Option<&'static str> {
        match reader(self.headers) {
            Some(Reader::Android) => Some("market://search?q=authenticator&c=apps"),
            Some(Reader::IPhone | Reader::IPad) => {
                Some("itms-apps://apps.apple.com/search?term=authenticator")
            }
            // The application for Android says only what it is.
            None if self.caller.via == Via::Token => Some("market://search?q=authenticator&c=apps"),
            _ => None,
        }
    }

    /// What the user `who` is told whose `session` may not do it, `why`.
    async fn not_yet(
        &self,
        who: &Principal,
        session: &str,
        why: Why,
        wrong: Option<Wrong>,
    ) -> Response {
        let auth = &self.state.auth;
        let is_on = match auth.second_factor(&who.name).await {
            Ok(standing) => standing.is_some(),
            Err(error) => return self.unavailable(&error),
        };
        let record = auth.record_of(session).await;
        let by = record
            .as_ref()
            .and_then(|record| record.approved_from.as_deref())
            .filter(|by| !by.is_empty());
        let by_whom = record.as_ref().and_then(|one| one.approved_by.as_deref());
        let theirs = match by_whom {
            Some(id) => auth
                .record_of(id)
                .await
                .is_some_and(|one| one.principal.name == who.name),
            None => false,
        };
        let helps = match (self.password_helps(who).await, self.caller.via) {
            _ if is_on => Helps::IsOn,
            (true, Via::Session) => Helps::Password,
            (true, _) => Helps::Browser,
            (false, _) => Helps::Others,
        };
        let page = NotYet {
            why,
            helps,
            by,
            theirs,
        };
        let markup = not_yet::not_yet(&self.cx(), &self.path(&who.name), &page, wrong);
        answer(wrong, markup)
    }

    /// Whether signing in with the password of `who` gives a session that may:
    /// not when that one was chosen on a device that somebody let in today.
    async fn password_helps(&self, who: &Principal) -> bool {
        let auth = &self.state.auth;
        auth.has_password(&who.name) == Some(true) && !auth.password_is_of_today(&who.name).await
    }

    /// The first password of the user `name`, or what is wrong with it.
    fn create(&self, name: &str, wrong: Option<&PasswordError>) -> Response {
        let shown = self.state.auth.shown_name(name);
        let markup = path_view::create(&self.cx(), &self.path(name), &shown, wrong);
        let status = match wrong {
            None => StatusCode::OK,
            Some(PasswordError::TooMany { .. }) => StatusCode::TOO_MANY_REQUESTS,
            Some(PasswordError::Unavailable(_)) => StatusCode::SERVICE_UNAVAILABLE,
            Some(_) => StatusCode::UNPROCESSABLE_ENTITY,
        };
        (status, page(markup)).into_response()
    }
}

fn answer(wrong: Option<Wrong>, markup: maud::Html) -> Response {
    let status = status_of(wrong, StatusCode::UNPROCESSABLE_ENTITY);
    said_wait(wrong, (status, page(markup)).into_response())
}

#[derive(Default, Deserialize)]
pub(crate) struct PageQuery {
    /// Where it ends.
    next: Option<String>,
    /// `offer`: whoever was just signed in is asked whether they turn it on.
    #[serde(default)]
    why: String,
    /// What the reader said of their authenticator app: `none` or
    /// `elsewhere`.
    #[serde(default)]
    app: String,
}

/// `GET /second-factor`. It changes nothing.
pub(crate) async fn second_factor_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Response {
    let turning = Turning::new(&state, &caller, &headers, query.next.as_deref());
    match here(&state, &caller) {
        Here::May(who, session) => turning.drawn(&who.name, &session, &query, None).await,
        Here::NoPassword(who, _) => turning.create(&who.name, None),
        Here::NotYet(who, session, why) => turning.not_yet(&who, &session, why, None).await,
        Here::Nothing => none_here(&state, &caller, &percent_encode(&way(&turning.next, None))),
    }
}

/// The page that an application's request leads to whose person has no second
/// factor (ADR 85): `next` is that request, which is asked again at the end.
pub(crate) async fn asked_by_an_application(
    state: &Shared,
    caller: &Caller,
    headers: &HeaderMap,
    next: &str,
) -> Response {
    let turning = Turning::new(state, caller, headers, Some(next));
    match here(state, caller) {
        Here::May(who, _) => {
            let older = state.auth.applications_without_codes(&who.name).await;
            let markup = path_view::offer(&turning.cx(), &turning.path(&who.name), &older);
            (StatusCode::FORBIDDEN, page(markup)).into_response()
        }
        _ => Redirect::to(&way(&turning.next, None)).into_response(),
    }
}

/// What a form of that page asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Step {
    /// To turn it on: the key, when the password was typed a moment ago in
    /// this session; else the password first.
    Begin,
    /// Not now: they are not asked again.
    Later,
    /// The key, by the password.
    Password,
    /// The first password of who has none, and the key.
    Create,
    /// A session of this browser's own, by the password, where the present
    /// one may not; and the key.
    Prove,
    /// To turn it on, by the first code of the key.
    On,
    /// To turn it off, by the password and a code.
    Off,
}

#[derive(Deserialize)]
pub(crate) struct TurnForm {
    #[serde(default)]
    csrf: String,
    step: Step,
    #[serde(default)]
    next: Option<String>,
    /// Whose password it is, where it signs in.
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    code: String,
}

/// `POST /second-factor`: one step of turning it on, or turns it off.
pub(crate) async fn turn(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    peer: sso::Peer,
    headers: HeaderMap,
    Form(form): Form<TurnForm>,
) -> Response {
    let turning = Turning::new(&state, &caller, &headers, form.next.as_deref());
    if !from_this_site(&headers) || !caller.sent_the_form(&form.csrf) {
        return expired(&state, &caller, &headers, &way(&turning.next, None));
    }
    let (who, session) = match here(&state, &caller) {
        Here::May(who, session) => (who, session),
        Here::NoPassword(who, session) => {
            if form.step == Step::Create && caller.via == Via::Session {
                return turning.created(&who, &session, &form.password, peer).await;
            }
            return turning.create(&who.name, None);
        }
        Here::NotYet(who, session, why) => {
            if form.step == Step::Prove && caller.via == Via::Session {
                return turning.proves(&who, &session, why, &form, peer).await;
            }
            return turning.not_yet(&who, &session, why, None).await;
        }
        Here::Nothing => {
            let path = percent_encode(&way(&turning.next, None));
            return none_here(&state, &caller, &path);
        }
    };
    let (from, place) = place_of(&state, &headers, sso::peer_of(peer));
    let device = match caller.via {
        // As the list of devices calls it: an application says its version.
        Via::Token => state.auth.device_of(&session).await,
        _ => browser(&headers),
    };
    let here = |what| Done::Here {
        what,
        device: &device,
        from: &from,
    };
    let done = match form.step {
        Step::Later => {
            state.auth.answered_offer(&who.name).await;
            return Redirect::to(&turning.next).into_response();
        }
        Step::Begin => {
            state.auth.answered_offer(&who.name).await;
            begun(&state, &who.name, &session).await
        }
        Step::Password => typed_password(&state, &who.name, &session, &form.password, &place).await,
        Step::On => {
            let on = state
                .auth
                .turn_on_second_factor(&who.name, &session, &form.code);
            match on.await {
                Ok(on) => {
                    let told = here(SecondFactorChange::TurnedOn);
                    tell_of_second_factor(&state, &who.name, told).await;
                    // By whatever way they came: turned off, it is not offered.
                    state.auth.answered_offer(&who.name).await;
                    // It is a code of the key as it now stands, typed here a
                    // moment ago: the application that asks for one has it
                    // (ADR 85). Each is good once, and it would wait for
                    // another.
                    if let Some(openid) = &state.auth.openid {
                        openid.proved(&session, time::now_unix());
                    }
                    let path = turning.path(&who.name);
                    return page(path_view::recovery_codes(&turning.cx(), &path, &on.codes));
                }
                Err(SecondFactorError::Wrong) => Err(Wrong::Code),
                Err(SecondFactorError::NotProved) => Err(Wrong::Late),
                // The button pressed twice: the page says that it is on.
                Err(SecondFactorError::AlreadyOn) => Ok(()),
                Err(error) => Err(unavailable(&error)),
            }
        }
        Step::Off => {
            let off = turn_off(&state, &who.name, &form.password, &form.code, &place).await;
            if off == Ok(true) {
                let told = here(SecondFactorChange::TurnedOff);
                tell_of_second_factor(&state, &who.name, told).await;
            }
            off.map(drop)
        }
        // A page of before: the password was chosen, or the session may now.
        Step::Create | Step::Prove => Ok(()),
    };
    match done {
        // Off: the list of devices, where this page is found, says it is done.
        Ok(()) if form.step == Step::Off => {
            Redirect::to(&crate::views::Said::Done.on("/sessions")).into_response()
        }
        // Where the password is asked: it was not typed here a moment ago.
        Ok(()) => Redirect::to(&way(&turning.next, None)).into_response(),
        Err(wrong) => {
            let query = PageQuery::default();
            turning
                .drawn(&who.name, &session, &query, Some(wrong))
                .await
        }
    }
}

fn browser(headers: &HeaderMap) -> String {
    let agent = headers.get(header::USER_AGENT);
    device_label(
        agent
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default(),
    )
}

fn unavailable(error: &SecondFactorError) -> Wrong {
    eprintln!("paapeos-web: {error}");
    Wrong::Unavailable
}

fn of_password(error: &PasswordError) -> Wrong {
    match error {
        PasswordError::TooMany { wait } => Wrong::TooMany(*wait),
        _ => Wrong::Unavailable,
    }
}

/// Shows `session` a key when the password of `name` was typed in it a moment
/// ago; else the page asks for it.
async fn begun(state: &Shared, name: &str, session: &str) -> Result<(), Wrong> {
    let Some(typed) = state.auth.typed_in(name, session) else {
        return Ok(());
    };
    match state.auth.begin_second_factor(name, session, typed).await {
        Ok(()) | Err(SecondFactorError::AlreadyOn | SecondFactorError::NotProved) => Ok(()),
        Err(error) => Err(unavailable(&error)),
    }
}

/// Shows `session` a key once the password of `name` was typed in it.
async fn typed_password(
    state: &Shared,
    name: &str,
    session: &str,
    password: &str,
    place: &str,
) -> Result<(), Wrong> {
    let now = time::now_unix();
    let right = state.auth.by_password(name, password, place, now).await;
    if right.map_err(|error| of_password(&error))?.is_none() {
        return Err(Wrong::Password);
    }
    state.auth.note_typed(name, session, now);
    begun(state, name, session).await
}

impl Turning<'_> {
    /// Takes the first password of the user `who` and goes on to the key,
    /// without that password being typed again.
    async fn created(
        &self,
        who: &Principal,
        session: &str,
        chosen: &str,
        peer: sso::Peer,
    ) -> Response {
        let set = password::chosen(self.state, self.caller, self.headers, peer, chosen, None);
        match set.await {
            Ok(true) => match begun(self.state, &who.name, session).await {
                Ok(()) => Redirect::to(&way(&self.next, None)).into_response(),
                Err(wrong) => {
                    let query = PageQuery::default();
                    self.drawn(&who.name, session, &query, Some(wrong)).await
                }
            },
            Ok(false) => none_here(self.state, self.caller, SECOND_FACTOR_PATH),
            Err(error) => self.create(&who.name, Some(&error)),
        }
    }

    /// Signs in here with a password, in the place of the session of `who`,
    /// which may not turn it on, `why`; and goes on to the key.
    async fn proves(
        &self,
        who: &Principal,
        session: &str,
        why: Why,
        form: &TurnForm,
        peer: sso::Peer,
    ) -> Response {
        let (state, caller, headers) = (self.state, self.caller, self.headers);
        let place = place_of(state, headers, sso::peer_of(peer)).1;
        let remember = state.auth.record_of(session).await;
        let next = way(&self.next, None);
        let typed = Typed {
            // On its first day a device is asked for its own user's.
            name: match why {
                Why::FirstDay { .. } => &who.name,
                Why::Role => form.username.trim(),
            },
            password: &form.password,
            place: &place,
            kind: SessionKind::Browser,
            device: browser(headers),
            remember: remember.is_some_and(|one| one.remember) && state.auth.remembers(),
            next: &next,
        };
        let wrong = match password::open(state, typed).await {
            Ok(Entered::In(principal, Collected::Cookie(cookie))) => {
                let opened = state.auth.resume(&cookie.value, time::now_unix()).await;
                if let Some(opened) = opened.filter(|opened| {
                    state
                        .auth
                        .may_choose_password(&opened.principal, opened.first_day)
                }) {
                    // One that cannot be made now is asked for on the page.
                    let _ = begun(state, &principal.name, &opened.id).await;
                }
                return let_in(state, caller, headers, principal, &cookie, &next).await;
            }
            Ok(Entered::AsksCode(ticket)) => return asks(&ticket),
            Ok(Entered::In(..)) | Err(Refused::Unavailable) => Wrong::Unavailable,
            Err(Refused::Wrong) => Wrong::Password,
            Err(Refused::TooMany(wait)) => Wrong::TooMany(wait),
        };
        self.not_yet(who, session, why, Some(wrong)).await
    }
}

/// Turns the one of `name` off, with their password and a code: whether there
/// was one still.
async fn turn_off(
    state: &Shared,
    name: &str,
    password: &str,
    code: &str,
    place: &str,
) -> Result<bool, Wrong> {
    let right = state
        .auth
        .look_at_password(name, password, place, time::now_unix())
        .await
        .map_err(|error| of_password(&error))?;
    let Some((person, _)) = right else {
        return Err(Wrong::Password);
    };
    // Turned off meanwhile, by the server's command or in another tab.
    let stands = state.auth.second_factor(name).await;
    if stands.map_err(|error| unavailable(&error))?.is_none() {
        state.auth.came_in(&person, place, 1);
        return Ok(false);
    }
    if state.auth.check_code(&person, code, place).await?.is_none() {
        return Err(Wrong::Code);
    }
    state.auth.came_in(&person, place, BOTH);
    let off = state.auth.turn_off_second_factor(name, name).await;
    Ok(off.map_err(|error| unavailable(&error))? == Some(true))
}
