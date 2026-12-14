//! Signing in and out with a browser: a token is exchanged for a session
//! cookie on the sign-in form.

use crate::auth::{AuthMode, Caller, SESSION_COOKIE};
use crate::{cookie_value, page, safe_local_path, same_origin, views, Shared};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Form};
use paapeos_core::model::Module;
use serde::Deserialize;

#[derive(Deserialize)]
pub(crate) struct NextQuery {
    next: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct LoginForm {
    token: String,
    #[serde(default)]
    next: String,
}

#[derive(Deserialize)]
pub(crate) struct CsrfForm {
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
    let cx = state.ctx(&headers, &caller, Module::Overview);
    page(views::login(&cx, &next, false))
}

/// Checks the token and opens a session.
pub(crate) async fn login(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(form): Form<LoginForm>,
) -> Response {
    if !same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let next = safe_local_path(&form.next);
    let Some(principal) = state.auth.verify(&form.token) else {
        let cx = state.ctx(&headers, &caller, Module::Overview);
        return (
            StatusCode::UNAUTHORIZED,
            page(views::login(&cx, &next, true)),
        )
            .into_response();
    };
    match state.auth.start_session(principal) {
        Ok(cookie) => {
            let cookie = format!(
                "{SESSION_COOKIE}={cookie}; Path=/; Max-Age={}; HttpOnly; Secure; SameSite=Strict",
                state.auth.session_ttl().as_secs()
            );
            ([(header::SET_COOKIE, cookie)], Redirect::to(&next)).into_response()
        }
        Err(_) => (StatusCode::SERVICE_UNAVAILABLE, "no randomness available").into_response(),
    }
}

/// Closes the session. Needs the session's CSRF token, so another site
/// cannot sign anyone out.
pub(crate) async fn logout(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Form(form): Form<CsrfForm>,
) -> Response {
    if !same_origin(&headers) || !caller.csrf_matches(&form.csrf) {
        return (StatusCode::FORBIDDEN, "this form has expired").into_response();
    }
    if let Some(cookie) = cookie_value(&headers, SESSION_COOKIE) {
        state.auth.end_session(cookie);
    }
    let clear = format!("{SESSION_COOKIE}=; Path=/; Max-Age=0; HttpOnly; Secure; SameSite=Strict");
    let to = match state.auth.mode() {
        AuthMode::Token => "/login",
        AuthMode::Open => "/",
    };
    ([(header::SET_COOKIE, clear)], Redirect::to(to)).into_response()
}
