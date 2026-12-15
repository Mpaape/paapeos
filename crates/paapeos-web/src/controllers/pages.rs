//! Pages: every module as server-rendered HTML.

use crate::auth::{AuthMode, Caller, Via};
use crate::prefs::{self, Theme, REFRESH_COOKIE, THEME_COOKIE};
use crate::{page, render, views, Shared, LANG_COOKIE};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Json, Redirect, Response};
use axum::Extension;
use paapeos_app::screens::pool::{self as screens, FormState, PoolOverview, TaskPage};
use paapeos_core::api::pool::PoolRefusalKind;
use paapeos_core::model::{time, Module};
use paapeos_core::pool::TaskId;
use paapeos_core::presentation::forms;
use paapeos_core::presentation::i18n::{Lang, TextKey};

/// Every module page is the same three steps: ask the kernel for the screen,
/// in the reader's language, and draw its blocks.
///
/// The screen is built in a task of its own. When it takes longer than the
/// request's deadline, the reader gets a page that says so and asks again in
/// a moment, while the task finishes and fills the use cases' caches.
async fn show(state: &Shared, headers: &HeaderMap, caller: &Caller, module: Module) -> Response {
    let cx = state.ctx(headers, caller, Some(module));
    let task = {
        let (state, caller, lang) = (state.clone(), caller.clone(), cx.lang);
        tokio::spawn(async move {
            let texts = state.texts(lang, caller.principal.as_ref());
            state.service.screen(module, &texts).await
        })
    };
    match tokio::time::timeout(state.server.deadline(), task).await {
        Ok(Ok(screen)) => page(render::screen(&cx, &screen)),
        Ok(Err(_)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            page(views::loading(&cx, cx.t(module.text_key()))),
        )
            .into_response(),
        Err(_) => page(views::loading(&cx, cx.t(module.text_key()))),
    }
}

pub(crate) async fn overview(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Overview).await
}

pub(crate) async fn apps(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Apps).await
}

pub(crate) async fn media(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Media).await
}

pub(crate) async fn code(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Code).await
}

pub(crate) async fn agents(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Agents).await
}

pub(crate) async fn network(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Network).await
}

pub(crate) async fn infra(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Infra).await
}

pub(crate) async fn storage(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Storage).await
}

pub(crate) async fn monitoring(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Monitoring).await
}

pub(crate) async fn machine_learning(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Ml).await
}

pub(crate) async fn vault(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Vault).await
}

pub(crate) async fn services(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Services).await
}

pub(crate) async fn pool(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    show(&state, &headers, &caller, Module::Pool).await
}

/// `GET /pool/tasks/{id}`: one task, its attempts and its output.
pub(crate) async fn pool_task(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Pool));
    let Ok(id) = id.parse::<u64>().map(TaskId) else {
        return (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response();
    };
    let tx = state.texts(cx.lang, caller.principal.as_ref());
    let now = time::now_unix();
    let (status, screen) = match state.pool() {
        None => (
            StatusCode::NOT_FOUND,
            screens::overview(&tx, &PoolOverview::off(now)),
        ),
        Some(pool) => match TaskPage::load(pool, id, now).await {
            Ok(task) => (StatusCode::OK, screens::task(&tx, &task)),
            Err(error) => {
                let status = match error.kind() {
                    Some(PoolRefusalKind::NotFound) => StatusCode::NOT_FOUND,
                    Some(kind) => crate::controllers::pool::status_of(kind),
                    None => StatusCode::SERVICE_UNAVAILABLE,
                };
                (status, screens::task_failed(&tx, id, &error))
            }
        },
    };
    (status, page(render::screen(&cx, &screen))).into_response()
}

/// The status of a form's page: a refusal for a caller who may not use it.
fn form_status(caller: &Caller) -> StatusCode {
    let operates = caller
        .principal
        .as_ref()
        .is_some_and(|principal| principal.role.may_act());
    if operates {
        StatusCode::OK
    } else {
        StatusCode::FORBIDDEN
    }
}

/// `GET /pool/enrol`: the form that creates an enrolment token.
pub(crate) async fn pool_enrol(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Pool));
    let tx = state.texts(cx.lang, caller.principal.as_ref());
    let (status, screen) = match state.pool() {
        // Like a module's page: what is missing, not an error.
        None => (
            StatusCode::OK,
            screens::overview(&tx, &PoolOverview::off(time::now_unix())),
        ),
        Some(pool) => (
            form_status(&caller),
            screens::enrolment_form(
                &tx,
                pool.settings().enrolment_ttl_seconds,
                &FormState::default(),
            ),
        ),
    };
    (status, page(render::still_screen(&cx, &screen))).into_response()
}

/// `GET /pool/tasks/new`: the form that submits a task, with a new
/// idempotency key, so sending it twice submits one task.
pub(crate) async fn pool_task_form(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
) -> Response {
    let cx = state.ctx(&headers, &caller, Some(Module::Pool));
    let tx = state.texts(cx.lang, caller.principal.as_ref());
    let (status, screen) = match state.pool() {
        // Like a module's page: what is missing, not an error.
        None => (
            StatusCode::OK,
            screens::overview(&tx, &PoolOverview::off(time::now_unix())),
        ),
        Some(pool) => {
            let profiles: Vec<String> = pool.settings().profiles.keys().cloned().collect();
            let mut values = forms::task::defaults();
            match crate::auth::random_hex() {
                Ok(key) => {
                    values.insert(forms::task::KEY.into(), key);
                }
                Err(_) => {
                    return StatusCode::SERVICE_UNAVAILABLE.into_response();
                }
            }
            (
                form_status(&caller),
                screens::task_form(&tx, &profiles, &FormState::new(values)),
            )
        }
    };
    (status, page(render::still_screen(&cx, &screen))).into_response()
}

/// Sets a preference cookie and returns to the page the person was on.
fn remember(headers: &HeaderMap, cookie: String) -> Response {
    let back = headers
        .get(header::REFERER)
        .and_then(|value| value.to_str().ok())
        .map(local_path)
        .unwrap_or_else(|| "/".to_string());
    ([(header::SET_COOKIE, cookie)], Redirect::to(&back)).into_response()
}

/// Remembers the chosen language and returns to the page the person was on.
pub(crate) async fn set_lang(Path(code): Path<String>, headers: HeaderMap) -> Response {
    let Some(lang) = Lang::parse(&code) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    remember(&headers, prefs::cookie(LANG_COOKIE, lang.code()))
}

/// Remembers the chosen theme: `auto`, `light` or `dark`.
pub(crate) async fn set_theme(Path(slug): Path<String>, headers: HeaderMap) -> Response {
    let Some(theme) = Theme::parse(&slug) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    remember(&headers, prefs::cookie(THEME_COOKIE, theme.slug()))
}

/// Turns the automatic refresh `on` or `off` for this browser.
pub(crate) async fn set_refresh(Path(state): Path<String>, headers: HeaderMap) -> Response {
    match state.as_str() {
        "on" | "off" => remember(&headers, prefs::cookie(REFRESH_COOKIE, &state)),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// What the installed app shows when the server cannot be reached. The
/// service worker keeps a copy; it names nothing about the installation.
pub(crate) async fn offline(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let nobody = Caller {
        principal: None,
        via: Via::Nothing,
        csrf: None,
        mode: AuthMode::Token,
        machine: None,
    };
    let cx = state.ctx(&headers, &nobody, None);
    page(views::offline(&cx))
}

/// Any address no route answers: a page for people, JSON for clients.
pub(crate) async fn not_found(
    State(state): State<Shared>,
    caller: Option<Extension<Caller>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let path = uri.path();
    let wants_json = path.starts_with("/api/")
        || path == "/mcp"
        || headers
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|accept| accept.contains("json") && !accept.contains("html"));
    if wants_json {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "not_found", "path": path })),
        )
            .into_response();
    }
    let nobody;
    let caller = match &caller {
        Some(Extension(caller)) => caller,
        None => {
            nobody = Caller {
                principal: None,
                via: Via::Nothing,
                csrf: None,
                mode: AuthMode::Token,
                machine: None,
            };
            &nobody
        }
    };
    let cx = state.ctx(&headers, caller, None);
    (StatusCode::NOT_FOUND, page(views::not_found(&cx))).into_response()
}

/// Only the path of the referring page is kept, so the redirect stays on this site.
fn local_path(referer: &str) -> String {
    let after_scheme = referer
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(referer);
    match after_scheme.find('/') {
        Some(index) => crate::safe_local_path(&after_scheme[index..]),
        None => "/".to_string(),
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
        assert_eq!(local_path("http://a.test/\\evil.test"), "/");
        assert_eq!(local_path("http://a.test/\tevil.test"), "/");
        assert_eq!(local_path("http://a.test/a\\..\\b"), "/");
    }
}
