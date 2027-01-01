//! Signing people in to applications as an OpenID Connect provider (ADR 85):
//! the pages a browser comes to from an application, and what the
//! application asks by itself.
//!
//! What an application asks is mounted by [`crate::router`] outside the
//! layers of the other routes ([`routes`]): it brings its own secret and
//! tokens, which are no credential of paapeOS's API and open nothing there.

use super::sso::{moving_on, peer_of, place, Peer};
use crate::auth::{Caller, CodeError, Via};
use crate::controllers::device::from_this_site;
use crate::controllers::pages::{expired, not_found};
use crate::controllers::second_factor::{asked_by_an_application, tell_of_recovery};
use crate::controllers::session::LogoutForm;
use crate::gate_view::openid as view;
use crate::gate_view::second_factor::turning::TURNED_ON;
use crate::gate_view::second_factor::Wrong;
use crate::{gate_view, page, percent_encode, Shared};
use axum::extract::rejection::FormRejection;
use axum::extract::{Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Form, Json};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use paapeos_app::openid::{paths, Grant, OpenId, Person, TokenError};
use paapeos_app::second_factor::With;
use paapeos_core::access::Subject;
use paapeos_core::model::{time, Principal};
use paapeos_core::openid::{Client, OpenIdProvider, Refused, Request as Asked, Unknown};
use serde::Deserialize;
use serde_json::json;

/// What a request or a form says, in its order.
type Sent = Vec<(String, String)>;

/// Seconds in which what was proved for an application that asks every time is
/// still good: the time to come back from the page where it was typed.
const JUST: u64 = 60;
/// The browser already came round once, from this site.
const AGAIN: &str = "again";
/// What this server adds to an address of its own.
const OURS: [&str; 4] = [AGAIN, "sent", "with", TURNED_ON];

fn sent_with(uri: &Uri) -> Sent {
    Query::<Sent>::try_from_uri(uri).map_or_else(|_| Vec::new(), |Query(sent)| sent)
}

fn has(sent: &Sent, name: &str) -> bool {
    sent.iter().any(|(known, _)| known == name)
}

/// `path` with what was `sent`, but for the names in `without`.
fn address(path: &str, sent: &Sent, without: &[&str]) -> String {
    let pairs: Vec<String> = sent
        .iter()
        .filter(|(name, _)| !OURS.contains(&name.as_str()) && !without.contains(&name.as_str()))
        .map(|(name, value)| format!("{}={}", percent_encode(name), percent_encode(value)))
        .collect();
    format!("{path}?{}", pairs.join("&"))
}

/// `to`, an address of an application, with what it is told in the query.
fn with_query(to: &str, told: &[(&str, &str)]) -> String {
    let join = if to.contains('?') { '&' } else { '?' };
    let told: Vec<String> = told
        .iter()
        .map(|(name, value)| format!("{name}={}", percent_encode(value)))
        .collect();
    format!("{to}{join}{}", told.join("&"))
}

/// The name of the application that `next`, where a sign-in goes on to, is
/// for, and its host.
pub(crate) fn application_of(
    apps: Option<&OpenIdProvider>,
    next: &str,
) -> Option<(String, String)> {
    let query = next.strip_prefix(paths::AUTHORIZE)?;
    let uri: Uri = format!("{}{query}", paths::AUTHORIZE).parse().ok()?;
    let sent = sent_with(&uri);
    let asked = apps?.read(&sent).ok()?;
    let host = asked.redirect_uri.split('/').nth(2)?;
    let name = asked.client.shown(asked.client_id);
    Some((name.to_string(), host.to_string()))
}

/// Whether `who`, a person in a browser, may open the application now.
fn granted(state: &Shared, who: &Principal, client: &Client) -> bool {
    client
        .resource()
        .is_some_and(|resource| state.service.may_open(&Subject::person(who), &resource))
}

/// `who` as the applications know them: only a user of this server is known
/// by a name that nobody else ever gets.
fn user(state: &Shared, who: &Principal) -> Option<paapeos_core::roster::Person> {
    state.auth.roster().get(&who.name).cloned()
}

fn told<'a>(user: &'a paapeos_core::roster::Person, who: &Principal) -> Person<'a> {
    Person {
        name: &user.name,
        generation: user.generation,
        shown: user.shown(),
        // Of the session, which may do less than its user.
        role: who.role,
        email: user.accounts.first().map(String::as_str),
    }
}

/// A browser that came from an application, and who is in it.
struct Visit<'a> {
    state: &'a Shared,
    openid: &'a OpenId,
    caller: &'a Caller,
    headers: &'a HeaderMap,
    /// The address of the browser.
    from: String,
    now: u64,
}

/// Who is signed in, once they may enter.
struct Inside<'a> {
    session: &'a str,
    user: paapeos_core::roster::Person,
}

impl Visit<'_> {
    fn cx(&self) -> crate::views::Ctx<'_> {
        self.state.ctx(self.headers, self.caller, None)
    }

    /// Sends the browser on to `url` with a page: it comes with the cookie of
    /// the session to a page of this site, and no rule of this site's own
    /// about forms stands in the way to an application.
    fn go_on(&self, app: &str, url: &str) -> Response {
        moving_on(
            page(gate_view::forward_continuing(&self.cx(), app, url)),
            url,
        )
    }

    /// What was asked, or the answer when that is not good.
    fn read<'s>(&'s self, sent: &'s Sent) -> Result<Asked<'s>, Response> {
        match self.openid.clients().read(sent) {
            Ok(asked) => Ok(asked),
            Err(Refused::Here(unknown)) => {
                let id = sent.iter().find(|(name, _)| name == "client_id");
                let app = id.and_then(|(_, id)| Some(self.openid.client(id)?.shown(id)));
                let app = app.filter(|_| unknown == Unknown::Address);
                let markup = view::unknown(&self.cx(), app);
                Err((StatusCode::BAD_REQUEST, page(markup)).into_response())
            }
            Err(Refused::There {
                redirect_uri,
                state,
                error,
                why,
            }) => {
                let app = redirect_uri.split('/').nth(2).unwrap_or(redirect_uri);
                Err(self.go_on(app, &self.refusal(redirect_uri, state, error, Some(why))))
            }
        }
    }

    /// The address that tells an application of an error.
    fn refusal(&self, to: &str, state: Option<&str>, error: &str, why: Option<&str>) -> String {
        let mut told = vec![("error", error)];
        told.extend(why.map(|why| ("error_description", why)));
        told.extend(state.map(|state| ("state", state)));
        // Whose answer it is, for who has several providers (RFC 9207).
        told.push(("iss", self.openid.issuer()));
        with_query(to, &told)
    }

    /// Who is signed in and may open the application `asked` is of; else the
    /// answer. `path` is the page this is asked on.
    async fn inside(
        &self,
        asked: &Asked<'_>,
        sent: &Sent,
        path: &str,
    ) -> Result<Inside<'_>, Response> {
        let own = address(path, sent, &[]);
        let app = asked.client.shown(asked.client_id);
        let no = |error| {
            self.go_on(
                app,
                &self.refusal(asked.redirect_uri, asked.state, error, None),
            )
        };
        let (who, session) = match (
            self.caller.via,
            &self.caller.principal,
            &self.caller.session,
        ) {
            (Via::Nothing, ..) if !has(sent, AGAIN) => {
                // The session cookie is `SameSite=Strict`: it does not come
                // with a navigation that began at the application, and does
                // with one that begins here.
                return Err(self.go_on(app, &format!("{own}&{AGAIN}=1")));
            }
            (Via::Nothing, ..) if asked.silent => return Err(no("login_required")),
            (Via::Nothing, ..) => {
                let to = format!("/login?next={}", percent_encode(&own));
                return Err(Redirect::to(&to).into_response());
            }
            (Via::Session, Some(who), Some(session)) => (who, session),
            _ => {
                let error = Json(json!({ "error": "browser_session_required" }));
                return Err((StatusCode::FORBIDDEN, error).into_response());
            }
        };
        let user = user(self.state, who).filter(|_| granted(self.state, who, asked.client));
        if let Some(user) = user {
            return Ok(Inside { session, user });
        }
        let why = "the application is not granted to them";
        self.openid
            .refused(&who.name, asked.client_id, &self.from, why, self.now)
            .await;
        if asked.silent {
            return Err(no("access_denied"));
        }
        let again = format!("/login?next={}", percent_encode(&own));
        let roster = self.state.auth.roster();
        let shown = roster
            .get(&who.name)
            .map_or(who.name.as_str(), |user| user.shown());
        let markup = gate_view::forward_denied(&self.cx(), app, shown, &again);
        Err((StatusCode::FORBIDDEN, page(markup)).into_response())
    }

    /// When whoever is `inside` last proved who they are, as this application
    /// wants it proved, and whether that was with a code; else the answer
    /// that has them do it.
    async fn proof(
        &self,
        asked: &Asked<'_>,
        sent: &Sent,
        inside: &Inside<'_>,
    ) -> Result<(u64, bool), Response> {
        let opened = self
            .state
            .auth
            .age_of(inside.session)
            .await
            .map(|age| self.now.saturating_sub(age));
        let code = self.openid.proved_at(inside.session);
        let wants_code = asked.client.second_factor;
        let second = if wants_code {
            let second = self.state.auth.second_factor(&inside.user.name).await;
            second.map_err(|error| {
                eprintln!("paapeos-web: {error}");
                self.unavailable()
            })?
        } else {
            None
        };
        let last = if wants_code {
            // Of the second factor they have now: one that was turned off, or
            // was another telephone's, proves nothing any more.
            code.filter(|at| second.is_some_and(|second| *at >= second.since))
        } else {
            match (code, opened) {
                (Some(code), Some(opened)) => Some(code.max(opened)),
                (code, opened) => code.or(opened),
            }
        };
        let lasts = asked.client.proof_lasts(asked).map(|lasts| lasts.max(JUST));
        let good = last.filter(|at| {
            // What a clock that was ahead wrote is no newer than it is old.
            !asked.again && lasts.is_none_or(|lasts| self.now.abs_diff(*at) <= lasts)
        });
        if let Some(at) = good {
            return Ok((at, code == Some(at)));
        }
        let app = asked.client.shown(asked.client_id);
        if asked.silent {
            let to = self.refusal(asked.redirect_uri, asked.state, "login_required", None);
            return Err(self.go_on(app, &to));
        }
        // Asked once: the address they come back to says how old it may be,
        // and no more that it is to be done again.
        let without: &[&str] = if asked.again {
            &["prompt", "max_age"]
        } else {
            &[]
        };
        let mut back = address(paths::AUTHORIZE, sent, without);
        if asked.again {
            back.push_str("&max_age=0");
        }
        if !wants_code {
            let to = format!("/login?why=prove&next={}", percent_encode(&back));
            return Err(Redirect::to(&to).into_response());
        }
        if second.is_none() {
            // Turned on there, it comes back to this request.
            let asks = asked_by_an_application(self.state, self.caller, self.headers, &back);
            return Err(asks.await);
        }
        let query = back.split_once('?').map_or("", |(_, query)| query);
        let to = format!("{}?{query}", paths::CONFIRM);
        Err(Redirect::to(&to).into_response())
    }

    fn unavailable(&self) -> Response {
        let markup = gate_view::second_factor::unavailable(&self.cx());
        (StatusCode::SERVICE_UNAVAILABLE, page(markup)).into_response()
    }

    /// Sends the browser back to the application with a code, or says why not.
    async fn authorize(&self, sent: &Sent) -> Result<Response, Response> {
        let asked = self.read(sent)?;
        let inside = self.inside(&asked, sent, paths::AUTHORIZE).await?;
        let (proved_at, with_code) = self.proof(&asked, sent, &inside).await?;
        let grant = Grant {
            session: inside.session.to_string(),
            client: asked.client_id.to_string(),
            redirect_uri: asked.redirect_uri.to_string(),
            challenge: asked.challenge.to_string(),
            nonce: asked.nonce.map(str::to_string),
            scopes: asked.scopes,
            proved_at,
            with_code,
            place: self.from.clone(),
        };
        let code = self
            .openid
            .code(grant, self.now)
            .ok_or_else(|| self.unavailable())?;
        let mut told = vec![("code", code.as_str())];
        told.extend(asked.state.map(|state| ("state", state)));
        told.push(("iss", self.openid.issuer()));
        let app = asked.client.shown(asked.client_id);
        let url = with_query(asked.redirect_uri, &told);
        if has(sent, TURNED_ON) && with_code {
            // The end of turning the second factor on, which began here.
            let name = inside.user.shown();
            let markup = gate_view::continuing_turned_on(&self.cx(), app, &url, name);
            return Ok(moving_on(page(markup), &url));
        }
        Ok(self.go_on(app, &url))
    }

    /// The page where the code is typed, or what comes of the one that was.
    async fn confirm(
        &self,
        sent: &Sent,
        typed: Option<&ConfirmForm>,
        peer: Peer,
    ) -> Result<Response, Response> {
        let asked = self.read(sent)?;
        let inside = self.inside(&asked, sent, paths::CONFIRM).await?;
        let own = address(paths::CONFIRM, sent, &[]);
        let app = asked.client.shown(asked.client_id);
        let Some(typed) = typed else {
            let recovery = sent.iter().any(|(k, v)| k == "with" && v == "recovery");
            return Ok(page(view::asks(&self.cx(), app, &own, recovery, None)));
        };
        if !from_this_site(self.headers) || !self.caller.csrf_matches(&typed.csrf) {
            return Err(expired(self.state, self.caller, self.headers, &own));
        }
        let auth = &self.state.auth;
        let recovery = typed.with == "recovery";
        let wrong = match auth.check_code(&inside.user, &typed.code, &self.from).await {
            Ok(Some(with)) => {
                auth.came_in(&inside.user, &self.from, 1);
                if matches!(with, With::Recovery { .. }) {
                    let (from, _) =
                        super::device::place_of(self.state, self.headers, peer_of(peer));
                    let device = auth.device_of(inside.session).await;
                    tell_of_recovery(self.state, &inside.user.name, &device, &from).await;
                }
                self.openid.proved(inside.session, self.now);
                let back = address(paths::AUTHORIZE, sent, &[]);
                let back = format!("{back}&{AGAIN}=1");
                return Ok(Redirect::to(&back).into_response());
            }
            Ok(None) => {
                auth.refused_code(&self.from).await;
                if recovery {
                    Wrong::Recovery
                } else {
                    Wrong::Code
                }
            }
            Err(CodeError::TooMany(wait)) => Wrong::TooMany(wait),
            Err(CodeError::Unavailable) => Wrong::Unavailable,
        };
        let status = match wrong {
            Wrong::TooMany(_) => StatusCode::TOO_MANY_REQUESTS,
            Wrong::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::UNAUTHORIZED,
        };
        let markup = view::asks(&self.cx(), app, &own, recovery, Some(wrong));
        Ok((status, page(markup)).into_response())
    }
}

/// `GET /openid/authorize`: an application asks for its person to be signed
/// in. They sign in first when they have not, and type a code when the
/// application wants one.
pub(crate) async fn authorize(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    peer: Peer,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let Some(openid) = state.auth.openid.clone() else {
        return not_found(State(state), Some(Extension(caller)), headers, uri).await;
    };
    let visit = visit(&state, &openid, &caller, &headers, peer);
    let answer = visit.authorize(&sent_with(&uri)).await;
    answer.unwrap_or_else(|other| other)
}

/// `POST /openid/authorize`: the same, asked with a form of the application's
/// page. It is asked again from here, as an address.
pub(crate) async fn authorize_form(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(sent): Form<Sent>,
) -> Response {
    let url = format!("{}&{AGAIN}=1", address(paths::AUTHORIZE, &sent, &[]));
    let cx = state.ctx(&headers, &caller, None);
    moving_on(page(gate_view::sso_continue(&cx, &url)), &url)
}

fn visit<'a>(
    state: &'a Shared,
    openid: &'a OpenId,
    caller: &'a Caller,
    headers: &'a HeaderMap,
    peer: Peer,
) -> Visit<'a> {
    Visit {
        state,
        openid,
        caller,
        headers,
        from: place(state, headers, peer),
        now: time::now_unix(),
    }
}

/// `GET /openid/confirm`: the field of the code that an application asks for.
pub(crate) async fn confirm_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    peer: Peer,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let Some(openid) = state.auth.openid.clone() else {
        return not_found(State(state), Some(Extension(caller)), headers, uri).await;
    };
    let visit = visit(&state, &openid, &caller, &headers, peer);
    let answer = visit.confirm(&sent_with(&uri), None, peer).await;
    answer.unwrap_or_else(|other| other)
}

#[derive(Deserialize)]
pub(crate) struct ConfirmForm {
    #[serde(default)]
    csrf: String,
    #[serde(default)]
    code: String,
    /// `recovery`: the page of a recovery code sent it.
    #[serde(default)]
    with: String,
}

/// `POST /openid/confirm`: the code. The browser goes on to the application,
/// or types another one.
pub(crate) async fn confirmed(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    peer: Peer,
    headers: HeaderMap,
    uri: Uri,
    Form(form): Form<ConfirmForm>,
) -> Response {
    let Some(openid) = state.auth.openid.clone() else {
        return not_found(State(state), Some(Extension(caller)), headers, uri).await;
    };
    let visit = visit(&state, &openid, &caller, &headers, peer);
    let answer = visit.confirm(&sent_with(&uri), Some(&form), peer).await;
    answer.unwrap_or_else(|other| other)
}

/// Where a browser goes on to after signing out, when an application said
/// where and it is an address of its own.
fn after_sign_out(openid: &OpenId, sent: &Sent) -> Option<String> {
    let said = |name| {
        let value = sent.iter().find(|(known, _)| known == name);
        value.map(|(_, value)| value.as_str())
    };
    let to = said("post_logout_redirect_uri")?;
    if !openid.clients().may_go_on_to(said("client_id"), to) {
        return None;
    }
    let state = said("state").map(|state| ("state", state));
    Some(match state {
        Some(state) => with_query(to, &[state]),
        None => to.to_string(),
    })
}

/// `GET /openid/sign-out`: an application sends its person here to sign out.
/// They are asked: any page can hold this address.
pub(crate) async fn sign_out_page(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let Some(openid) = state.auth.openid.clone() else {
        return not_found(State(state), Some(Extension(caller)), headers, uri).await;
    };
    let sent = sent_with(&uri);
    let own = address(paths::SIGN_OUT, &sent, &[]);
    let to = after_sign_out(&openid, &sent);
    let cx = state.ctx(&headers, &caller, None);
    let go = |url: &str| moving_on(page(view::signing_out(&cx, url)), url);
    match caller.via {
        // As on the way in: the cookie comes with a navigation from here.
        Via::Nothing if !has(&sent, AGAIN) => go(&format!("{own}&{AGAIN}=1")),
        Via::Session => page(view::sign_out(&cx, &own, to.as_deref().unwrap_or("/"))),
        _ => match to {
            Some(to) => go(&to),
            None => Redirect::to("/login").into_response(),
        },
    }
}

#[derive(Deserialize)]
pub(crate) struct SignOutForm {
    #[serde(default)]
    csrf: String,
}

/// `POST /openid/sign-out`: signs out as "Sign out" does everywhere, and goes
/// on to where the application said.
pub(crate) async fn sign_out(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    uri: Uri,
    Form(form): Form<SignOutForm>,
) -> Response {
    let Some(openid) = state.auth.openid.clone() else {
        return not_found(State(state), Some(Extension(caller)), headers, uri).await;
    };
    let sent = sent_with(&uri);
    if !from_this_site(&headers) || !caller.csrf_matches(&form.csrf) {
        let own = address(paths::SIGN_OUT, &sent, &[]);
        return expired(&state, &caller, &headers, &own);
    }
    let to = after_sign_out(&openid, &sent);
    let markup = to
        .as_deref()
        .map(|to| view::signing_out(&state.ctx(&headers, &caller, None), to));
    let out = super::session::logout(
        State(state.clone()),
        Extension(caller),
        headers,
        Form(LogoutForm::sent_with(form.csrf)),
    )
    .await;
    let (Some(to), Some(markup)) = (to, markup) else {
        return out;
    };
    let mut response = moving_on(page(markup), &to);
    for cookie in out.headers().get_all(header::SET_COOKIE) {
        response
            .headers_mut()
            .append(header::SET_COOKIE, cookie.clone());
    }
    response
}

/// `GET /.well-known/openid-configuration`.
pub(crate) async fn discovery(State(state): State<Shared>) -> Response {
    let Some(openid) = &state.auth.openid else {
        return none_here();
    };
    match openid.discovery() {
        Ok(document) => Json(document).into_response(),
        Err(error) => broken(&error),
    }
}

/// `GET /openid/keys`.
pub(crate) async fn keys(State(state): State<Shared>) -> Response {
    let Some(openid) = &state.auth.openid else {
        return none_here();
    };
    match openid.keys(time::now_unix()).await {
        Ok(keys) => Json(keys).into_response(),
        Err(error) => broken(&error),
    }
}

fn none_here() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": "not_configured" })),
    )
        .into_response()
}

fn broken(error: &paapeos_core::ports::ProviderError) -> Response {
    eprintln!("paapeos-web: OpenID Connect: {error}");
    let error = Json(json!({ "error": "temporarily_unavailable" }));
    (StatusCode::SERVICE_UNAVAILABLE, error).into_response()
}

fn refuses(error: &TokenError) -> Response {
    let status = match error {
        TokenError::Client => StatusCode::UNAUTHORIZED,
        TokenError::Unavailable(why) => {
            eprintln!("paapeos-web: OpenID Connect: {why}");
            StatusCode::SERVICE_UNAVAILABLE
        }
        _ => StatusCode::BAD_REQUEST,
    };
    let body = Json(json!({ "error": error.slug(), "error_description": error.why() }));
    let mut response = (status, body).into_response();
    if status == StatusCode::UNAUTHORIZED {
        let how = HeaderValue::from_static("Basic realm=\"paapeos\"");
        response.headers_mut().insert(header::WWW_AUTHENTICATE, how);
    }
    response
}

/// The id and the secret of `Authorization: Basic`, as the protocol writes
/// them: each encoded as in a form. Neither may hold a character that this
/// would change ([`OpenId::new`]), so a client that forgets it is read too.
fn basic(headers: &HeaderMap) -> Option<Result<(String, String), TokenError>> {
    let value = headers.get(header::AUTHORIZATION)?;
    let read = || {
        let (scheme, pair) = value.to_str().ok()?.trim().split_once(' ')?;
        let pair = scheme
            .eq_ignore_ascii_case("basic")
            .then(|| STANDARD.decode(pair.trim()).ok())??;
        let pair = String::from_utf8(pair).ok()?;
        let (id, secret) = pair.split_once(':')?;
        let plain = |text: &str| {
            let text = percent_encoding::percent_decode_str(text).decode_utf8();
            text.ok().map(std::borrow::Cow::into_owned)
        };
        Some((plain(id)?, plain(secret)?))
    };
    Some(read().ok_or(TokenError::Client))
}

/// `POST /openid/token`: an application changes a code for who its person is.
pub(crate) async fn token(
    State(state): State<Shared>,
    peer: Peer,
    headers: HeaderMap,
    form: Result<Form<Sent>, FormRejection>,
) -> Response {
    let Some(openid) = &state.auth.openid else {
        return none_here();
    };
    let from = place(&state, &headers, peer);
    let now = time::now_unix();
    let answer = match form {
        Ok(Form(sent)) => exchange(&state, openid, &headers, &sent, now).await,
        Err(_) => Err((TokenError::Request("a form is read here"), String::new())),
    };
    match answer {
        Ok(tokens) => Json(tokens).into_response(),
        Err((error, client)) => {
            let why = match &error {
                TokenError::Grant(why) => why,
                other => other.why(),
            };
            openid
                .refused("application", &client, &from, why, now)
                .await;
            refuses(&error)
        }
    }
}

/// The tokens for the code in `sent`; else what is wrong and who asked.
async fn exchange(
    state: &Shared,
    openid: &OpenId,
    headers: &HeaderMap,
    sent: &Sent,
    now: u64,
) -> Result<serde_json::Value, (TokenError, String)> {
    let said = |name: &str| {
        let mut values = sent.iter().filter(|(known, _)| known == name);
        let value = values.next().map(|(_, value)| value.as_str());
        value.filter(|_| values.next().is_none())
    };
    let (id, secret) = match basic(headers) {
        Some(Ok((id, secret))) => {
            // A form that names another application is nobody's.
            if sent.iter().any(|(k, v)| k == "client_id" && *v != id) {
                return Err((TokenError::Client, id));
            }
            (id, secret)
        }
        Some(Err(error)) => return Err((error, String::new())),
        None => {
            let said = |name| said(name).unwrap_or_default().to_string();
            (said("client_id"), said("client_secret"))
        }
    };
    let no = |error| (error, id.clone());
    if said("grant_type") != Some("authorization_code") {
        // The secret first: whoever has none is told nothing else.
        let known = openid.redeem((&id, &secret), "", "", "", now);
        return Err(no(match known.err() {
            Some(TokenError::Client) => TokenError::Client,
            _ => TokenError::Kind,
        }));
    }
    let [code, back, verifier] =
        ["code", "redirect_uri", "code_verifier"].map(|name| said(name).unwrap_or_default());
    let redeemed = openid
        .redeem((&id, &secret), code, back, verifier, now)
        .map_err(no)?;
    let grant = &redeemed.grant;
    // The session may have ended, or the rule changed, since the code was
    // made.
    let who = behind(state, openid, grant, now).await;
    let (who, user) = who.ok_or_else(|| {
        no(TokenError::Grant(
            "a session that ended, or an application that is not granted",
        ))
    })?;
    openid
        .enter(redeemed, &told(&user, &who), now)
        .await
        .map_err(no)
}

/// Who signed in for `grant`, while their session lives and they are granted
/// its application.
async fn behind(
    state: &Shared,
    openid: &OpenId,
    grant: &Grant,
    now: u64,
) -> Option<(Principal, paapeos_core::roster::Person)> {
    let client = openid.client(&grant.client)?;
    let (who, _) = state.auth.behind_a_pass(&grant.session, now).await?;
    let user = user(state, &who).filter(|_| granted(state, &who, client))?;
    Some((who, user))
}

/// `GET` and `POST /openid/userinfo`: who somebody is, for the access token of
/// their application.
pub(crate) async fn userinfo(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let Some(openid) = &state.auth.openid else {
        return none_here();
    };
    let now = time::now_unix();
    let token = crate::bearer_token(&headers);
    if let Some(grant) = token.as_deref().and_then(|token| openid.reads(token, now)) {
        if let Some((who, user)) = behind(&state, openid, &grant, now).await {
            return match openid.who(&grant, &told(&user, &who)) {
                Ok(who) => Json(who).into_response(),
                Err(error) => broken(&error),
            };
        }
    }
    let how = match token {
        Some(_) => "Bearer error=\"invalid_token\"",
        None => "Bearer",
    };
    let error = Json(json!({ "error": "invalid_token" }));
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, how)],
        error,
    )
        .into_response()
}

/// What applies to every program: nothing goes in clear.
async fn never_in_clear(State(state): State<Shared>, mut request: Request, next: Next) -> Response {
    match crate::reach::before(&state, &mut request).await {
        Some(answer) => answer,
        None => next.run(request).await,
    }
}

/// The routes that applications ask by themselves, over `state` alone: no
/// layer that reads a credential of paapeOS comes before them.
pub(crate) fn routes(state: Shared) -> axum::Router {
    use axum::routing::{get, post};
    axum::Router::new()
        .route(paths::DISCOVERY, get(discovery))
        .route(paths::KEYS, get(keys))
        .route(paths::TOKEN, post(token))
        .route(paths::USERINFO, get(userinfo).post(userinfo))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            never_in_clear,
        ))
        .with_state(state)
        .layer(axum::middleware::from_fn(super::forward_auth::never_kept))
}
