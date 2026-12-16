//! Signing in with an OpenID Connect provider (ADR 17): the button on the
//! sign-in page starts the flow, the provider sends the browser back to the
//! callback, which opens the same kind of session a token opens, and the
//! provider may end sessions with a back-channel logout.

use crate::auth::{fresh_secret, Caller, OpenError, SessionCookie, Via};
use crate::views::{self, LoginProblem};
use crate::{cookie_value, page, safe_local_path, same_origin, Shared, CONTENT_SECURITY_POLICY};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{AppendHeaders, IntoResponse, Redirect, Response};
use axum::{Extension, Form, Json};
use maud::Markup;
use paapeos_app::sessions::SessionError;
use paapeos_app::sso::{Callback, Secrets, SsoError};
use paapeos_core::model::time;
use serde::Deserialize;
use serde_json::json;

/// The cookie that ties the provider's answer to the browser that started
/// the sign-in: it holds the `state`.
pub(crate) const SSO_COOKIE: &str = "paapeos_sso";
/// The path the state cookie is sent to: the start and the callback.
const SSO_PATH: &str = "/login/sso";

/// The `Set-Cookie` value of the state cookie. `SameSite=Lax`, because the
/// provider's answer is a navigation from another site, which a `Strict`
/// cookie would not reach.
fn state_cookie(state: &str) -> String {
    format!(
        "{SSO_COOKIE}={state}; Path={SSO_PATH}; Max-Age={}; HttpOnly; Secure; SameSite=Lax",
        paapeos_app::sso::PENDING_FOR
    )
}

fn clear_state_cookie() -> String {
    format!("{SSO_COOKIE}=; Path={SSO_PATH}; Max-Age=0; HttpOnly; Secure; SameSite=Lax")
}

/// The origin (`https://host:port`) of `url`.
fn origin_of(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme != "https" && scheme != "http" {
        return None;
    }
    let host_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let origin = &url[..scheme.len() + 3 + host_len];
    (host_len > 0 && !origin.contains([' ', '\'', ';', ','])).then_some(origin)
}

/// The content security policy of a page with the sign-in form: as every
/// page's, and the provider's authorization endpoint may be the end of a
/// form's redirect, which browsers check against `form-action`.
pub(crate) async fn login_policy(state: &Shared) -> Option<HeaderValue> {
    let sso = state.auth.sso()?;
    let metadata = sso.metadata(time::now_unix()).await.ok()?;
    let origin = origin_of(&metadata.authorization_endpoint)?;
    let policy = CONTENT_SECURITY_POLICY.replace(
        "form-action 'self'",
        &format!("form-action 'self' {origin}"),
    );
    HeaderValue::from_str(&policy).ok()
}

/// A page with the sign-in form, with the policy it needs.
pub(crate) async fn login_page_response(
    state: &Shared,
    status: StatusCode,
    markup: Markup,
) -> Response {
    let mut response = (status, page(markup)).into_response();
    if let Some(policy) = login_policy(state).await {
        response
            .headers_mut()
            .insert(header::CONTENT_SECURITY_POLICY, policy);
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
    let cx = state.ctx(headers, caller, None);
    let markup = views::login(&cx, &state.auth, next, problem);
    let mut response = login_page_response(state, status, markup).await;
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
}

/// `POST /login/sso`: sends the browser to the provider.
pub(crate) async fn start(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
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
    match sso
        .begin(&secrets, next.clone(), remember, time::now_unix())
        .await
    {
        Ok(started) => (
            [(header::SET_COOKIE, state_cookie(&secrets.state))],
            Redirect::to(&started.authorization_url),
        )
            .into_response(),
        Err(error) => {
            eprintln!("paapeos-web: single sign-on: {error}");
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
    let signed_in = match sso.finish(&answer, browser_state, time::now_unix()).await {
        Ok(signed_in) => signed_in,
        Err(error) => {
            eprintln!("paapeos-web: single sign-on: {error}");
            let (status, why) = match error {
                SsoError::State(_) => (StatusCode::BAD_REQUEST, LoginProblem::SsoExpired),
                SsoError::NotAllowed(_) => (StatusCode::FORBIDDEN, LoginProblem::SsoNotAllowed),
                SsoError::Provider(_) | SsoError::Config(_) => {
                    (StatusCode::BAD_GATEWAY, LoginProblem::SsoUnavailable)
                }
                SsoError::Refused(_) | SsoError::Token(_) => {
                    (StatusCode::UNAUTHORIZED, LoginProblem::SsoFailed)
                }
            };
            return problem(&state, &caller, &headers, "/", status, why).await;
        }
    };
    if state.auth.is_token_name(&signed_in.principal.name) {
        eprintln!(
            "paapeos-web: single sign-on: {} is also the name of an API token; refused",
            signed_in.principal.name
        );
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
    // As with a token: the session this browser had ends.
    if let (Via::Session, Some(old)) = (caller.via, &caller.session) {
        state.auth.end_session(old).await;
    }
    // The session cookie is `SameSite=Strict`, and this answer is the end
    // of a navigation that started at the provider: a redirect would arrive
    // without the cookie. A page that moves on by itself starts a new,
    // same-site navigation, which carries it.
    let next = safe_local_path(&signed_in.next);
    let cx = state.ctx(&headers, &caller, None);
    let mut response = (
        AppendHeaders([
            (header::SET_COOKIE, cookie.header()),
            (header::SET_COOKIE, clear_state_cookie()),
        ]),
        page(views::sso_continue(&cx, &next)),
    )
        .into_response();
    if let Ok(refresh) = HeaderValue::from_str(&format!("0;url={next}")) {
        response
            .headers_mut()
            .insert(header::HeaderName::from_static("refresh"), refresh);
    }
    response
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
    Form(form): Form<LogoutForm>,
) -> Response {
    let Some(sso) = state.auth.sso() else {
        return (StatusCode::NOT_FOUND, "single sign-on is not configured").into_response();
    };
    match sso
        .logout_target(&form.logout_token, time::now_unix())
        .await
    {
        Ok(target) => {
            let ended = state.auth.end_by_provider(&target).await;
            Json(json!({ "ended": ended })).into_response()
        }
        Err(error) => {
            eprintln!("paapeos-web: single sign-on: back-channel logout refused: {error}");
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
            page(views::signed_out_sso(&cx, name, &url)),
        )
            .into_response(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_origin_of_an_endpoint_is_its_scheme_host_and_port() {
        assert_eq!(
            origin_of("https://id.example.com:8443/realms/lab/auth?x=1"),
            Some("https://id.example.com:8443")
        );
        assert_eq!(
            origin_of("https://id.example.com"),
            Some("https://id.example.com")
        );
        assert_eq!(origin_of("javascript://x"), None);
        assert_eq!(origin_of("https://a.example.com; script-src *"), None);
        assert_eq!(origin_of("https:///path"), None);
    }
}
