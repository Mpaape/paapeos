//! Inbound adapter: the web interface and the JSON API.
//!
//! Pages are rendered on the server as plain HTML and CSS. There is no
//! client-side script, so the same pages work on a phone, a desktop browser
//! and a TV browser, and every module is also available as JSON under
//! `/api/v1/` for native clients.

mod context;
mod views;

use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Json, Router};
use maud::Markup;
use paapeos_app::{
    Code, Infra, MachineLearning, Media, Monitoring, Network, Overview, Service, Storage, Vault,
};
use paapeos_core::config::Config;
use paapeos_core::i18n::{I18n, Lang};
use paapeos_core::model::{Agent, App, Module};
use paapeos_core::Section;
use std::sync::Arc;
use views::Ctx;

const LANG_COOKIE: &str = "paapeos_lang";
const STYLESHEET: &str = include_str!("../assets/app.css");
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; \
     frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

pub struct AppState {
    pub service: Service,
    pub config: Config,
    pub i18n: I18n,
    pub version: &'static str,
}

type Shared = Arc<AppState>;

impl AppState {
    fn ctx(&self, headers: &HeaderMap, active: Module) -> Ctx<'_> {
        Ctx {
            lang: lang_from(headers, self.config.default_lang()),
            i18n: &self.i18n,
            title: &self.config.server.title,
            version: self.version,
            refresh_seconds: self.config.server.refresh_seconds,
            active,
        }
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(overview))
        .route("/apps", get(apps))
        .route("/media", get(media))
        .route("/code", get(code))
        .route("/agents", get(agents))
        .route("/infra", get(infra))
        .route("/network", get(network))
        .route("/storage", get(storage))
        .route("/monitoring", get(monitoring))
        .route("/ml", get(machine_learning))
        .route("/vault", get(vault))
        .route("/lang/{code}", get(set_lang))
        .route("/assets/app.css", get(stylesheet))
        .route("/healthz", get(healthz))
        .route("/api/v1/version", get(api_version))
        .route("/api/v1/context", get(api_context))
        .route("/context.md", get(api_context))
        .route("/api/v1/overview", get(api_overview))
        .route("/api/v1/apps", get(api_apps))
        .route("/api/v1/media", get(api_media))
        .route("/api/v1/code", get(api_code))
        .route("/api/v1/agents", get(api_agents))
        .route("/api/v1/infra", get(api_infra))
        .route("/api/v1/network", get(api_network))
        .route("/api/v1/storage", get(api_storage))
        .route("/api/v1/monitoring", get(api_monitoring))
        .route("/api/v1/ml", get(api_machine_learning))
        .route("/api/v1/vault", get(api_vault))
        .with_state(Arc::new(state))
        .layer(middleware::from_fn(answer_own_probes))
}

/// paapeOS may be listed among the apps it probes. Its own probe (recognised by
/// the user agent every provider request carries) gets a bare answer, so a
/// probe never renders a page that would probe again.
async fn answer_own_probes(request: Request, next: Next) -> Response {
    let own = request
        .headers()
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|agent| agent.starts_with("paapeos/"));
    if own {
        return StatusCode::NO_CONTENT.into_response();
    }
    next.run(request).await
}

fn page(markup: Markup) -> Response {
    (
        [
            (header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::REFERRER_POLICY, "same-origin"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Html(markup.into_string()),
    )
        .into_response()
}

async fn overview(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.overview().await;
    page(views::overview(
        &state.ctx(&headers, Module::Overview),
        &data,
    ))
}

async fn apps(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.apps().await;
    page(views::apps(&state.ctx(&headers, Module::Apps), &data))
}

async fn media(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.media().await;
    page(views::media(&state.ctx(&headers, Module::Media), &data))
}

async fn code(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.code().await;
    page(views::code(&state.ctx(&headers, Module::Code), &data))
}

async fn agents(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.agents().await;
    page(views::agents(&state.ctx(&headers, Module::Agents), &data))
}

async fn network(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.network().await;
    page(views::network(&state.ctx(&headers, Module::Network), &data))
}

async fn infra(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.infra().await;
    page(views::infra(&state.ctx(&headers, Module::Infra), &data))
}

async fn storage(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.storage().await;
    page(views::storage(&state.ctx(&headers, Module::Storage), &data))
}

async fn monitoring(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.monitoring().await;
    page(views::monitoring(
        &state.ctx(&headers, Module::Monitoring),
        &data,
    ))
}

async fn machine_learning(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.machine_learning().await;
    page(views::machine_learning(
        &state.ctx(&headers, Module::Ml),
        &data,
    ))
}

async fn vault(State(state): State<Shared>, headers: HeaderMap) -> Response {
    let data = state.service.vault().await;
    page(views::vault(&state.ctx(&headers, Module::Vault), &data))
}

async fn api_overview(State(state): State<Shared>) -> Json<Overview> {
    Json(state.service.overview().await)
}

async fn api_apps(State(state): State<Shared>) -> Json<Section<Vec<App>>> {
    Json(state.service.apps().await)
}

async fn api_media(State(state): State<Shared>) -> Json<Media> {
    Json(state.service.media().await)
}

async fn api_code(State(state): State<Shared>) -> Json<Code> {
    Json(state.service.code().await)
}

async fn api_agents(State(state): State<Shared>) -> Json<Section<Vec<Agent>>> {
    Json(state.service.agents().await)
}

async fn api_network(State(state): State<Shared>) -> Json<Network> {
    Json(state.service.network().await)
}

async fn api_infra(State(state): State<Shared>) -> Json<Infra> {
    Json(state.service.infra().await)
}

async fn api_storage(State(state): State<Shared>) -> Json<Storage> {
    Json(state.service.storage().await)
}

async fn api_monitoring(State(state): State<Shared>) -> Json<Monitoring> {
    Json(state.service.monitoring().await)
}

async fn api_machine_learning(State(state): State<Shared>) -> Json<MachineLearning> {
    Json(state.service.machine_learning().await)
}

async fn api_vault(State(state): State<Shared>) -> Json<Vault> {
    Json(state.service.vault().await)
}

/// Everything an agent needs to work on this lab, as one Markdown document.
async fn api_context(State(state): State<Shared>) -> Response {
    let snapshot = state.service.snapshot().await;
    let notes = state
        .config
        .context
        .notes_file
        .as_ref()
        .map(|path| match std::fs::read_to_string(path) {
            Ok(notes) => notes,
            Err(error) => format!(
                "The notes file {} could not be read: {error}",
                path.display()
            ),
        });
    let body = context::render(
        &state.config.server.title,
        state.version,
        notes.as_deref(),
        &snapshot,
    );
    (
        [
            (header::CONTENT_TYPE, "text/markdown; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

async fn api_version(State(state): State<Shared>) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "name": "paapeos", "version": state.version }))
}

async fn healthz() -> &'static str {
    "ok"
}

async fn stylesheet() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        STYLESHEET,
    )
        .into_response()
}

/// Remembers the chosen language and returns to the page the person was on.
async fn set_lang(Path(code): Path<String>, headers: HeaderMap) -> Response {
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

/// The language cookie wins, then the browser's preference, then the default.
fn lang_from(headers: &HeaderMap, default: Lang) -> Lang {
    let from_cookie = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| {
            let (name, value) = pair.trim().split_once('=')?;
            if name == LANG_COOKIE {
                Lang::parse(value)
            } else {
                None
            }
        });
    from_cookie
        .or_else(|| {
            headers
                .get(header::ACCEPT_LANGUAGE)
                .and_then(|value| value.to_str().ok())
                .and_then(Lang::from_accept_language)
        })
        .unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use paapeos_app::Providers;
    use std::time::Duration;
    use tower::ServiceExt;

    fn app() -> Router {
        router(AppState {
            service: Service::new(Providers::default(), Vec::new(), Duration::from_millis(50)),
            config: Config::default(),
            i18n: I18n::load().expect("locales"),
            version: "test",
        })
    }

    async fn get_page(path: &str, header_name: &str, header_value: &str) -> (StatusCode, String) {
        let request = Request::builder()
            .uri(path)
            .header(header_name, header_value)
            .body(Body::empty())
            .unwrap();
        let response = app().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn every_module_page_renders_without_any_provider() {
        for module in Module::ALL {
            let (status, body) = get_page(module.path(), "accept-language", "en").await;
            assert_eq!(status, StatusCode::OK, "{}", module.path());
            assert!(body.contains("<main"), "{}", module.path());
        }
    }

    #[tokio::test]
    async fn the_page_language_follows_the_browser() {
        let i18n = I18n::load().unwrap();
        for lang in Lang::ALL {
            let (_, body) = get_page("/", "accept-language", lang.code()).await;
            assert!(body.contains(&format!("<html lang=\"{}\"", lang.code())));
            assert!(body.contains(i18n.t(lang, "nav.monitoring")));
        }
    }

    #[tokio::test]
    async fn the_language_cookie_wins_over_the_browser() {
        let request = Request::builder()
            .uri("/")
            .header("accept-language", "en")
            .header("cookie", "other=1; paapeos_lang=pt")
            .body(Body::empty())
            .unwrap();
        let response = app().oneshot(request).await.unwrap();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("<html lang=\"pt\""));
    }

    #[tokio::test]
    async fn choosing_a_language_sets_the_cookie_and_stays_on_site() {
        let request = Request::builder()
            .uri("/lang/es")
            .header("referer", "http://example.test/storage?x=1")
            .body(Body::empty())
            .unwrap();
        let response = app().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::LOCATION], "/storage?x=1");
        let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.starts_with("paapeos_lang=es;"));
    }

    #[tokio::test]
    async fn its_own_probe_gets_a_bare_answer() {
        let (status, body) = get_page("/", "user-agent", "paapeos/0.1.1").await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(body.is_empty());
    }

    #[tokio::test]
    async fn an_unknown_language_is_not_found() {
        let (status, _) = get_page("/lang/xx", "accept-language", "en").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_api_reports_unconfigured_sections_honestly() {
        let (status, body) = get_page("/api/v1/infra", "accept", "application/json").await;
        assert_eq!(status, StatusCode::OK);
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["machines"]["state"], "not_configured");
        for path in ["/api/v1/agents", "/api/v1/network"] {
            let (status, body) = get_page(path, "accept", "application/json").await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert!(body.contains("not_configured"), "{path}");
        }
    }

    #[tokio::test]
    async fn the_context_for_agents_is_markdown_with_honest_states() {
        for path in ["/api/v1/context", "/context.md"] {
            let (status, body) = get_page(path, "accept", "text/markdown").await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert!(body.starts_with("# paapeOS: context for agents"), "{path}");
            assert!(body.contains("Nothing needs attention."), "{path}");
            assert!(body.contains("## Machines\n\nNot configured."), "{path}");
        }
    }

    #[tokio::test]
    async fn the_owners_notes_come_before_the_live_state() {
        let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(50));
        let snapshot = service.snapshot().await;
        let body = context::render("Lab", "9.9.9", Some("Never reboot the NAS.\n\n"), &snapshot);
        let notes = body
            .find("Never reboot the NAS.")
            .expect("notes are included");
        let live = body.find("## Needs attention").expect("live state follows");
        assert!(notes < live);
        assert!(body.contains("paapeOS 9.9.9"));
    }

    #[test]
    fn redirects_never_leave_the_site() {
        assert_eq!(local_path("http://a.test/infra"), "/infra");
        assert_eq!(local_path("http://a.test"), "/");
        assert_eq!(local_path("http://a.test//evil.test"), "/");
        assert_eq!(local_path("nonsense"), "/");
    }

    #[test]
    fn every_text_key_used_by_the_views_is_translated() {
        const NAMESPACES: [&str; 16] = [
            "media",
            "code",
            "agents",
            "network",
            "nav",
            "a11y",
            "lang",
            "state",
            "health",
            "overview",
            "attention",
            "infra",
            "storage",
            "monitoring",
            "ml",
            "vault",
        ];
        let i18n = I18n::load().unwrap();
        let source = include_str!("views.rs");
        let mut found = 0;
        for literal in source.split('"') {
            let Some((namespace, rest)) = literal.split_once('.') else {
                continue;
            };
            let is_key = (NAMESPACES.contains(&namespace) || namespace == "common")
                && !rest.is_empty()
                && rest
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '_' || c == '.');
            if is_key {
                found += 1;
                for lang in Lang::ALL {
                    assert!(
                        i18n.has(lang, literal),
                        "{literal} missing in {}",
                        lang.code()
                    );
                }
            }
        }
        assert!(found > 30, "the scan found only {found} keys");
    }
}
