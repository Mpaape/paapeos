//! Pages: every module as server-rendered HTML.

use crate::{page, render, views, Shared, LANG_COOKIE};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use paapeos_app::screens::{self, Texts};
use paapeos_core::i18n::Lang;
use paapeos_core::model::Module;

pub(crate) async fn overview(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.overview().await;
    page(views::overview(
        &state.ctx(&headers, Module::Overview),
        &data,
    ))
}

pub(crate) async fn apps(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.apps().await;
    page(views::apps(&state.ctx(&headers, Module::Apps), &data))
}

pub(crate) async fn media(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.media().await;
    page(views::media(&state.ctx(&headers, Module::Media), &data))
}

pub(crate) async fn code(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.code().await;
    page(views::code(&state.ctx(&headers, Module::Code), &data))
}

pub(crate) async fn agents(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.agents().await;
    page(views::agents(&state.ctx(&headers, Module::Agents), &data))
}

pub(crate) async fn network(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.network().await;
    page(views::network(&state.ctx(&headers, Module::Network), &data))
}

pub(crate) async fn infra(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.infra().await;
    page(views::infra(&state.ctx(&headers, Module::Infra), &data))
}

pub(crate) async fn storage(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.storage().await;
    page(views::storage(&state.ctx(&headers, Module::Storage), &data))
}

pub(crate) async fn monitoring(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.monitoring().await;
    page(views::monitoring(
        &state.ctx(&headers, Module::Monitoring),
        &data,
    ))
}

pub(crate) async fn machine_learning(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.machine_learning().await;
    page(views::machine_learning(
        &state.ctx(&headers, Module::Ml),
        &data,
    ))
}

pub(crate) async fn vault(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.vault().await;
    page(views::vault(&state.ctx(&headers, Module::Vault), &data))
}

/// The service map, drawn from a screen the kernel built.
pub(crate) async fn services(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let cx = state.ctx(&headers, Module::Services);
    let data = state.service.services().await;
    let texts = Texts {
        i18n: &state.i18n,
        lang: cx.lang,
    };
    let screen = screens::services(&texts, &data, &state.adapters);
    page(render::screen(&cx, &screen))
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
