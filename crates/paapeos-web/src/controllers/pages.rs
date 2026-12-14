//! Pages: every module as server-rendered HTML.

use crate::{page, render, Shared, LANG_COOKIE};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use paapeos_core::model::Module;
use paapeos_core::presentation::i18n::Lang;

/// Every module page is the same three steps: ask the kernel for the screen,
/// in the reader's language, and draw its blocks.
async fn show(state: &Shared, headers: &HeaderMap, module: Module) -> Response {
    let cx = state.ctx(headers, module);
    let screen = state.service.screen(module, &state.texts(cx.lang)).await;
    page(render::screen(&cx, &screen))
}

pub(crate) async fn overview(State(state): State<Shared>, headers: HeaderMap) -> Response {
    show(&state, &headers, Module::Overview).await
}

pub(crate) async fn apps(State(state): State<Shared>, headers: HeaderMap) -> Response {
    show(&state, &headers, Module::Apps).await
}

pub(crate) async fn media(State(state): State<Shared>, headers: HeaderMap) -> Response {
    show(&state, &headers, Module::Media).await
}

pub(crate) async fn code(State(state): State<Shared>, headers: HeaderMap) -> Response {
    show(&state, &headers, Module::Code).await
}

pub(crate) async fn agents(State(state): State<Shared>, headers: HeaderMap) -> Response {
    show(&state, &headers, Module::Agents).await
}

pub(crate) async fn network(State(state): State<Shared>, headers: HeaderMap) -> Response {
    show(&state, &headers, Module::Network).await
}

pub(crate) async fn infra(State(state): State<Shared>, headers: HeaderMap) -> Response {
    show(&state, &headers, Module::Infra).await
}

pub(crate) async fn storage(State(state): State<Shared>, headers: HeaderMap) -> Response {
    show(&state, &headers, Module::Storage).await
}

pub(crate) async fn monitoring(State(state): State<Shared>, headers: HeaderMap) -> Response {
    show(&state, &headers, Module::Monitoring).await
}

pub(crate) async fn machine_learning(State(state): State<Shared>, headers: HeaderMap) -> Response {
    show(&state, &headers, Module::Ml).await
}

pub(crate) async fn vault(State(state): State<Shared>, headers: HeaderMap) -> Response {
    show(&state, &headers, Module::Vault).await
}

pub(crate) async fn services(State(state): State<Shared>, headers: HeaderMap) -> Response {
    show(&state, &headers, Module::Services).await
}

/// Remembers the chosen language and returns to the page the person was on.
pub(crate) async fn set_lang(Path(code): Path<String>, headers: HeaderMap) -> Response {
    let Some(lang) = Lang::parse(&code) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let back = headers
        .get(header::REFERER)
        .and_then(|value| value.to_str().ok())
        .map(local_path)
        .unwrap_or_else(|| "/".to_string());
    let cookie = format!(
        "{LANG_COOKIE}={}; Path=/; Max-Age=31536000; SameSite=Lax",
        lang.code()
    );
    ([(header::SET_COOKIE, cookie)], Redirect::to(&back)).into_response()
}

/// Only the path of the referring page is kept, so the redirect stays on this site.
fn local_path(referer: &str) -> String {
    let after_scheme = referer
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(referer);
    match after_scheme.find('/') {
        Some(index) if !after_scheme[index..].starts_with("//") => {
            after_scheme[index..].to_string()
        }
        _ => "/".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_never_leave_the_site() {
        assert_eq!(local_path("http://a.test/infra"), "/infra");
        assert_eq!(local_path("http://a.test"), "/");
        assert_eq!(local_path("http://a.test//evil.test"), "/");
        assert_eq!(local_path("nonsense"), "/");
    }
}
