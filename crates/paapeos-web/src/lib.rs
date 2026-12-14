//! Inbound adapter: the web interface, the JSON API and the MCP endpoint.
//!
//! Pages are rendered on the server as plain HTML and CSS. There is no
//! client-side script, so the same pages work on a phone, a desktop browser
//! and a TV browser. Every module is also available as JSON under `/api/v1/`
//! for native clients, and as tools under `/mcp` for AI agents.
//!
//! No page knows a module's content. The kernel builds each screen as generic
//! blocks; `render` draws them, and `/api/v1/ui/{module}` hands the same
//! blocks to any other front end.
//!
//! Every route is declared once, in [`routes`]; controllers hold one function
//! per route and no logic.

// TODO(docs): document every public item, then remove this allowance.
#![allow(missing_docs, clippy::missing_errors_doc, clippy::missing_panics_doc)]

pub mod auth;
mod context;
mod controllers;
mod mcp;
mod render;
pub mod routes;
pub mod settings;
mod views;

use auth::{Auth, AuthMode, Caller, Via, SESSION_COOKIE};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::{Json, Router};
use maud::Markup;
use paapeos_app::screens::Texts;
use paapeos_app::Service;
use paapeos_core::config::Config;
use paapeos_core::model::{Module, Principal};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::service::AdapterInfo;
use routes::{Access, Kind};
pub use settings::ServerSettings;
use std::sync::Arc;
use views::Ctx;

pub(crate) const LANG_COOKIE: &str = "paapeos_lang";
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; \
     frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

pub struct AppState {
    /// The use cases. Shared, so the composition root can also sample
    /// health in the background.
    pub service: Arc<Service>,
    /// The kinds of service this build can talk to.
    pub adapters: Vec<AdapterInfo>,
    /// The kernel's part of the configuration.
    pub config: Config,
    /// The `[server]` section.
    pub server: ServerSettings,
    /// API tokens, sessions and the access mode (`[auth]`).
    pub auth: Auth,
    pub i18n: I18n,
    pub version: &'static str,
}

pub(crate) type Shared = Arc<AppState>;

impl AppState {
    pub(crate) fn ctx<'a>(
        &'a self,
        headers: &HeaderMap,
        caller: &'a Caller,
        active: Module,
    ) -> Ctx<'a> {
        Ctx {
            lang: lang_from(headers, self.server.default_lang),
            i18n: &self.i18n,
            title: &self.server.title,
            version: self.version,
            refresh_seconds: self.server.refresh_seconds,
            active,
            caller,
        }
    }

    /// What the kernel needs to write a screen in one language, for one caller.
    pub(crate) fn texts<'a>(&'a self, lang: Lang, caller: Option<&'a Principal>) -> Texts<'a> {
        Texts {
            i18n: &self.i18n,
            lang,
            site: &self.server.title,
            adapters: &self.adapters,
            caller,
        }
    }

    /// The document for agents: the owner's notes, then the live state.
    pub(crate) async fn context_document(&self) -> String {
        let snapshot = self.service.snapshot().await;
        let notes =
            self.config.context.notes_file.as_ref().map(|path| {
                match std::fs::read_to_string(path) {
                    Ok(notes) => notes,
                    Err(error) => format!(
                        "The notes file {} could not be read: {error}",
                        path.display()
                    ),
                }
            });
        let mut document = context::render(
            &self.server.title,
            self.version,
            notes.as_deref(),
            &snapshot,
        );
        document.push_str(&context::inventory(&self.config.inventory));
        document
    }
}

pub fn router(state: AppState) -> Router {
    let shared: Shared = Arc::new(state);
    let mut router: Router<Shared> = Router::new();
    for route in routes::catalog() {
        let (access, kind) = (route.access, route.kind);
        let handler = (route.handler)().route_layer(middleware::from_fn(
            move |request: Request, next: Next| guard(access, kind, request, next),
        ));
        router = router.route(route.path, handler);
    }
    router
        .layer(middleware::from_fn_with_state(shared.clone(), identify))
        .with_state(shared)
        .layer(middleware::from_fn(answer_own_probes))
}

/// Finds out who is calling: a bearer token, else a session cookie, else
/// nobody. A bearer token that is not valid is refused here, whatever the
/// route, so a client with a wrong token learns it at once.
async fn identify(State(state): State<Shared>, mut request: Request, next: Next) -> Response {
    let mode = state.auth.mode();
    let bearer = request
        .headers()
        .get(header::AUTHORIZATION)
        .map(|value| value.to_str().unwrap_or_default().to_string());
    let caller = if let Some(value) = bearer {
        let principal = value
            .strip_prefix("Bearer ")
            .or_else(|| value.strip_prefix("bearer "))
            .and_then(|token| state.auth.verify(token));
        let Some(principal) = principal else {
            return unauthorized("invalid_token", "the bearer token is not valid");
        };
        Caller {
            principal: Some(principal),
            via: Via::Token,
            csrf: None,
            mode,
        }
    } else {
        match cookie_value(request.headers(), SESSION_COOKIE).and_then(|c| state.auth.session(c)) {
            Some(session) => Caller {
                principal: Some(session.principal),
                via: Via::Session,
                csrf: Some(session.csrf),
                mode,
            },
            None => Caller {
                principal: None,
                via: Via::Nothing,
                csrf: None,
                mode,
            },
        }
    };
    request.extensions_mut().insert(caller);
    next.run(request).await
}

/// Applies one route's access rule to the caller `identify` found.
async fn guard(access: Access, kind: Kind, request: Request, next: Next) -> Response {
    let caller = request.extensions().get::<Caller>().cloned();
    let allowed = match (access, &caller) {
        (Access::Public, _) => true,
        (Access::Read, Some(caller)) => caller.may_read(),
        (Access::Act, Some(caller)) => caller.principal.is_some(),
        _ => false,
    };
    if allowed {
        return next.run(request).await;
    }
    if kind == Kind::Page {
        let back = if request.method() == Method::GET {
            request
                .uri()
                .path_and_query()
                .map_or("/", |path| path.as_str())
                .to_string()
        } else {
            "/".to_string()
        };
        return Redirect::to(&format!("/login?next={}", percent_encode(&back))).into_response();
    }
    unauthorized(
        "invalid_request",
        "sign in: send an API token as Authorization: Bearer",
    )
}

fn unauthorized(code: &str, message: &str) -> Response {
    let mut response = (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({ "error": message })),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&format!("Bearer realm=\"paapeos\", error=\"{code}\""))
    {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, value);
    }
    response
}

/// Percent-encodes everything but unreserved characters and `/`.
fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// A path on this site to go back to, or `/`: it must start with one `/`
/// and hold no backslash or control character, so a redirect never leaves.
pub(crate) fn safe_local_path(path: &str) -> String {
    let local = path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains('\\')
        && !path.chars().any(char::is_control);
    if local {
        path.to_string()
    } else {
        "/".to_string()
    }
}

/// The value of one cookie.
pub(crate) fn cookie_value<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| {
            let (key, value) = pair.trim().split_once('=')?;
            (key == name).then_some(value)
        })
}

/// A page on another site must not drive this server through the browser.
/// Clients that are not browsers send no `Origin` and pass.
pub(crate) fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    origin
        .split_once("://")
        .is_some_and(|(_, origin_host)| !host.is_empty() && origin_host.eq_ignore_ascii_case(host))
}

/// Whether the server runs in open mode: for the warning on every page.
pub(crate) fn is_open(caller: &Caller) -> bool {
    caller.mode == AuthMode::Open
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

pub(crate) fn page(markup: Markup) -> Response {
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

/// The language cookie wins, then the browser's preference, then the default.
pub(crate) fn lang_from(headers: &HeaderMap, default: Lang) -> Lang {
    cookie_value(headers, LANG_COOKIE)
        .and_then(Lang::parse)
        .or_else(|| {
            headers
                .get(header::ACCEPT_LANGUAGE)
                .and_then(|value| value.to_str().ok())
                .and_then(accept_language)
        })
        .unwrap_or(default)
}

/// The first supported language of an `Accept-Language` header, by quality.
pub(crate) fn accept_language(header: &str) -> Option<Lang> {
    let mut candidates: Vec<(f32, usize, Lang)> = header
        .split(',')
        .enumerate()
        .filter_map(|(position, part)| {
            let mut pieces = part.split(';');
            let lang = Lang::parse(pieces.next()?)?;
            let quality = pieces
                .find_map(|p| p.trim().strip_prefix("q="))
                .and_then(|q| q.trim().parse::<f32>().ok())
                .unwrap_or(1.0);
            Some((quality, position, lang))
        })
        .collect();
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    candidates.first().map(|candidate| candidate.2)
}

#[cfg(test)]
mod access_tests;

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
            service: Arc::new(Service::new(
                Providers::default(),
                Vec::new(),
                Duration::from_millis(50),
            )),
            adapters: Vec::new(),
            config: Config::default(),
            server: ServerSettings::default(),
            auth: Auth::default(),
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

    async fn post_mcp(body: &str) -> (StatusCode, serde_json::Value) {
        let request = Request::builder()
            .method("POST")
            .uri("/mcp")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = app().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, json)
    }

    #[tokio::test]
    async fn every_route_in_the_catalog_is_served() {
        for route in routes::catalog() {
            if route.method != "GET" || route.path.contains('{') {
                continue;
            }
            let (status, _) = get_page(route.path, "accept-language", "en").await;
            assert_eq!(status, StatusCode::OK, "{}", route.path);
        }
    }

    #[tokio::test]
    async fn the_catalog_is_served_and_lists_itself() {
        let (status, body) = get_page("/api/v1/routes", "accept", "application/json").await;
        assert_eq!(status, StatusCode::OK);
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        let routes = json.as_array().expect("an array of routes");
        assert_eq!(routes.len(), routes::catalog().len());
        assert!(routes
            .iter()
            .any(|r| r["path"] == "/api/v1/routes" && r["method"] == "GET" && r["kind"] == "api"));
        assert!(routes
            .iter()
            .any(|r| r["path"] == "/mcp" && r["method"] == "POST"));
    }

    #[tokio::test]
    async fn mcp_initializes_with_a_version_the_client_asked_for() {
        let (status, json) = post_mcp(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(json["id"], 1);
        assert_eq!(json["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(json["result"]["serverInfo"]["name"], "paapeos");
        let (_, json) = post_mcp(
            r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#,
        )
        .await;
        assert_eq!(json["result"]["protocolVersion"], "2025-06-18");
    }

    #[tokio::test]
    async fn mcp_lists_every_tool_and_each_one_answers() {
        let (_, json) = post_mcp(r#"{"jsonrpc":"2.0","id":"a","method":"tools/list"}"#).await;
        let tools = json["result"]["tools"].as_array().expect("tools");
        assert_eq!(tools.len(), mcp::TOOLS.len() + 1);
        let restart = tools
            .iter()
            .find(|tool| tool["name"] == mcp::RESTART_TOOL)
            .expect("the restart tool is listed");
        assert_eq!(restart["annotations"]["destructiveHint"], true);
        assert_eq!(restart["annotations"]["readOnlyHint"], false);
        for tool in mcp::TOOLS.iter() {
            let body = format!(
                r#"{{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{{"name":"{}","arguments":{{}}}}}}"#,
                tool.name
            );
            let (status, json) = post_mcp(&body).await;
            assert_eq!(status, StatusCode::OK, "{}", tool.name);
            assert_eq!(json["result"]["isError"], false, "{}", tool.name);
            let text = json["result"]["content"][0]["text"].as_str().unwrap_or("");
            assert!(!text.is_empty(), "{}", tool.name);
        }
    }

    #[tokio::test]
    async fn mcp_refuses_what_it_does_not_know() {
        let (_, json) = post_mcp(r#"{"jsonrpc":"2.0","id":1,"method":"resources/list"}"#).await;
        assert_eq!(json["error"]["code"], -32601);
        let (_, json) = post_mcp(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"reboot"}}"#,
        )
        .await;
        assert_eq!(json["error"]["code"], -32602);
        let (status, json) = post_mcp("not json").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(json["error"]["code"], -32700);
    }

    #[tokio::test]
    async fn mcp_notifications_get_no_answer_and_get_is_not_offered() {
        let (status, json) =
            post_mcp(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert!(json.is_null());
        let (status, _) = get_page("/mcp", "accept", "text/event-stream").await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    }

    #[tokio::test]
    async fn the_service_map_is_a_page_an_endpoint_and_a_tool() {
        let (status, body) = get_page("/services", "accept-language", "en").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            body.contains("[[services]]"),
            "an empty map says how to add one"
        );
        let (status, body) = get_page("/api/v1/services", "accept", "application/json").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.trim(), "[]");
        let (status, body) = get_page("/api/v1/adapters", "accept", "application/json").await;
        assert_eq!(status, StatusCode::OK);
        assert!(serde_json::from_str::<serde_json::Value>(&body)
            .unwrap()
            .is_array());
    }

    #[tokio::test]
    async fn every_module_page_renders_without_any_provider() {
        for module in Module::ALL {
            let (status, body) = get_page(routes::page_path(module), "accept-language", "en").await;
            assert_eq!(status, StatusCode::OK, "{}", routes::page_path(module));
            assert!(body.contains("<main"), "{}", routes::page_path(module));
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
            assert!(
                body.contains("## Inventory\n\nNo machine is declared."),
                "{path}"
            );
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

    #[tokio::test]
    async fn every_screen_is_served_as_blocks_for_other_front_ends() {
        for module in Module::ALL {
            let path = format!("/api/v1/ui/{}", module.slug());
            let (status, body) = get_page(&path, "accept-language", "pt").await;
            assert_eq!(status, StatusCode::OK, "{path}");
            let json: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(json["module"], module.slug(), "{path}");
            assert!(json["title"].is_string(), "{path}");
            assert!(
                json["blocks"]
                    .as_array()
                    .is_some_and(|blocks| !blocks.is_empty()),
                "{path}"
            );
        }
        let (status, _) = get_page("/api/v1/ui/nonsense", "accept-language", "en").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[test]
    fn the_inventory_lists_what_the_owner_declared() {
        let host = paapeos_core::config::HostEntry {
            name: "nas".to_string(),
            address: Some("10.0.0.2".to_string()),
            role: Some("storage".to_string()),
            os: None,
            hardware: None,
            access: Some("ssh by key".to_string()),
            runs: vec!["media server".to_string()],
            notes: None,
        };
        let text = context::inventory(&[host]);
        assert!(text.contains("- **nas** · 10.0.0.2 · storage\n"));
        assert!(text.contains("  - runs: media server\n"));
        assert!(text.contains("  - access: ssh by key\n"));
    }

    #[tokio::test]
    async fn the_inventory_is_an_endpoint() {
        let (status, body) = get_page("/api/v1/inventory", "accept", "application/json").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.trim(), "[]");
    }

    #[tokio::test]
    async fn a_screen_is_written_in_the_language_asked_for() {
        let i18n = I18n::load().unwrap();
        for lang in Lang::ALL {
            let (_, body) = get_page("/api/v1/ui/vault", "accept-language", lang.code()).await;
            let json: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(json["title"], i18n.t(lang, "nav.vault"));
        }
    }

    #[test]
    fn accept_language_honours_quality_then_order() {
        assert_eq!(
            accept_language("de-DE,pt-BR;q=0.8,en;q=0.9"),
            Some(Lang::En)
        );
        assert_eq!(accept_language("es,en"), Some(Lang::Es));
        assert_eq!(accept_language("de,fr"), None);
    }
}
