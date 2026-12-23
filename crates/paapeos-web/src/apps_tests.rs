//! Apps, sections, events and notifications over HTTP, with real use cases
//! over an in-memory store: who may do what, what an app's secret reaches,
//! and what a person receives.

use super::*;
use axum::body::Body;
use axum::http::Request;
use futures::StreamExt;
use paapeos_app::apps::{Apps, AppsSettings};
use paapeos_app::events::{Bus, Notifier};
use paapeos_app::{ActionLimit, Providers};
use paapeos_core::apps::{AppId, AppRecord, ManifestRevision};
use paapeos_core::config::AppPlatform;
use paapeos_core::ports::{AppStore, ManualClock, ProviderError, ProviderResult};
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::time::Duration;
use tower::ServiceExt;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";
const LINK: &str = include_str!("../../paapeos-core/src/apps/manifest/fixtures/link.toml");

struct Lab {
    router: Router,
    notifier: Arc<Notifier>,
}

async fn lab() -> Lab {
    lab_with("token", true).await
}

/// A lab whose sign-in mode is `mode` and whose app platform is on or off.
async fn lab_with(mode: &str, platform: bool) -> Lab {
    lab_on(mode, platform, None).await
}

/// A lab whose apps are kept in `apps_store` (the lab's own store when
/// `None`).
async fn lab_on(mode: &str, platform: bool, apps_store: Option<Arc<dyn AppStore>>) -> Lab {
    lab_ruled(mode, platform, apps_store, "").await
}

/// A lab with the rules `rules` of `[access]`.
async fn lab_ruled(
    mode: &str,
    platform: bool,
    apps_store: Option<Arc<dyn AppStore>>,
    rules: &str,
) -> Lab {
    let rules: paapeos_core::access::AccessPolicy = toml::from_str(rules).unwrap();
    let raw = format!(
        "mode = \"{mode}\"\n\
         [[tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n",
        auth::hash_token(OPERATOR),
        auth::hash_token(VIEWER)
    );
    let auth_settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(1_000_000));
    let finance: paapeos_core::sections::SectionDeclaration = toml::from_str(
        "id = \"finance\"\nicon = \"wallet\"\norder = 35\nnames = { en = \"Finance\", es = \"Finanzas\", pt = \"Finanças\" }\n",
    )
    .unwrap();
    let sections = SectionCatalog::new(vec![finance]).unwrap();
    let bus = Arc::new(
        Bus::new(store.clone(), clock.clone(), 1000, 8)
            .await
            .unwrap(),
    );
    let notifier = Arc::new(Notifier::new(
        bus.clone(),
        store.clone(),
        Some(store.clone()),
    ));
    let apps = Apps::new(
        apps_store.unwrap_or_else(|| store.clone()),
        store.clone(),
        clock,
        AppsSettings {
            platform: AppPlatform {
                enabled: platform,
                allowed_hosts: vec!["wiki.example.com".into()],
            },
            sections: sections.clone(),
            adapters: Vec::new(),
            services: Vec::new(),
            core: "0.10.0".parse().unwrap(),
            limit: Duration::from_secs(1),
            action_limit: ActionLimit::default(),
        },
    )
    .with_events(bus);
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone())
        .with_apps(Arc::new(apps))
        .with_notifier(notifier.clone())
        .with_access(rules.clone());
    notifier.set_access(rules);
    let router = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&auth_settings).unwrap().with_sessions(
            store.clone(),
            store.clone(),
            false,
        ),
        i18n: I18n::load().unwrap(),
        sections,
        version: "test",
    });
    Lab { router, notifier }
}

impl Lab {
    async fn call(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let body = match body {
            Some(body) => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let response = self
            .router
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn page(&self, path: &str) -> (StatusCode, String) {
        let request = Request::builder()
            .uri(path)
            .header("authorization", format!("Bearer {VIEWER}"))
            .body(Body::empty())
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&bytes).to_string())
    }

    async fn install(&self) -> Value {
        let (status, body) = self
            .call(
                "POST",
                "/api/v1/apps/installed",
                Some(OPERATOR),
                Some(json!({ "manifest": LINK })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body
    }
}

#[tokio::test]
async fn an_operator_manages_apps_and_a_viewer_only_reads_them() {
    let lab = lab().await;
    let (status, body) = lab
        .call(
            "POST",
            "/api/v1/apps/installed",
            Some(VIEWER),
            Some(json!({ "manifest": LINK })),
        )
        .await;
    assert_eq!(
        (status, body["kind"].as_str()),
        (StatusCode::FORBIDDEN, Some("forbidden"))
    );
    let (status, _) = lab
        .call(
            "POST",
            "/api/v1/apps/installed",
            None,
            Some(json!({ "manifest": LINK })),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let installed = lab.install().await;
    assert!(installed["secret"]
        .as_str()
        .unwrap()
        .starts_with("paapeos_app_"));
    let (status, list) = lab
        .call("GET", "/api/v1/apps/installed", Some(VIEWER), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["enabled"], true);
    assert_eq!(list["apps"][0]["manifest"]["app"]["id"], "wiki");
    assert!(
        list["apps"][0].get("secret").is_none(),
        "a list never shows a secret"
    );
    let (status, detail) = lab
        .call("GET", "/api/v1/apps/installed/wiki", Some(VIEWER), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["manifests"].as_array().unwrap().len(), 1);
    let (status, body) = lab
        .call(
            "POST",
            "/api/v1/apps/installed/wiki/disable",
            Some(OPERATOR),
            None,
        )
        .await;
    assert_eq!(
        (status, &body["state"]),
        (StatusCode::OK, &json!("disabled"))
    );
    let (status, body) = lab
        .call(
            "POST",
            "/api/v1/apps/installed/wiki/disable",
            Some(OPERATOR),
            None,
        )
        .await;
    assert_eq!(
        (status, body["kind"].as_str()),
        (StatusCode::CONFLICT, Some("conflict"))
    );
    let (status, _) = lab
        .call("DELETE", "/api/v1/apps/installed/wiki", Some(VIEWER), None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = lab
        .call(
            "DELETE",
            "/api/v1/apps/installed/wiki",
            Some(OPERATOR),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = lab
        .call("GET", "/api/v1/apps/installed/wiki", Some(VIEWER), None)
        .await;
    assert_eq!(
        (status, body["kind"].as_str()),
        (StatusCode::NOT_FOUND, Some("not_found"))
    );
}

#[tokio::test]
async fn a_refusal_names_the_field_of_the_manifest() {
    let lab = lab().await;
    let bad = LINK.replace("section = \"apps\"", "section = \"games\"");
    let (status, body) = lab
        .call(
            "POST",
            "/api/v1/apps/installed",
            Some(OPERATOR),
            Some(json!({ "manifest": bad })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["field"], "app.section");
    assert_eq!(body["kind"], "invalid");
    assert!(body["error"].as_str().unwrap().contains("app.section"));
    let (status, _) = lab
        .call(
            "POST",
            "/api/v1/apps/installed",
            Some(OPERATOR),
            Some(json!({ "manifest": LINK, "root": true })),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an unknown key in the request"
    );
}

#[tokio::test]
async fn sections_are_served_and_drawn() {
    let lab = lab().await;
    let (status, body) = lab
        .call("GET", "/api/v1/sections", Some(VIEWER), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<&str> = body["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(&ids[..4], ["overview", "apps", "media", "finance"]);
    let (status, html) = lab.page("/sections/finance").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Finance") && html.contains("href=\"/sections/finance\""));
    let (status, _) = lab.page("/sections/nowhere").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    lab.install().await;
    let (status, screen) = lab
        .call("GET", "/api/v1/sections/apps/apps", Some(VIEWER), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(screen["blocks"][0]["cards"][0]["title"], "Wiki");
}

#[tokio::test]
async fn an_app_secret_reaches_only_the_app_route() {
    let lab = lab().await;
    let installed = lab.install().await;
    let secret = installed["secret"].as_str().unwrap();
    // A link app is not served over HTTP: it reads nothing back.
    let (status, body) = lab
        .call(
            "GET",
            "/api/v1/apps/self/capabilities/machines",
            Some(secret),
            None,
        )
        .await;
    assert_eq!(
        (status, body["kind"].as_str()),
        (StatusCode::BAD_REQUEST, Some("not_offered"))
    );
    let (status, body) = lab
        .call(
            "GET",
            "/api/v1/apps/self/capabilities/machines",
            Some("paapeos_app_guess"),
            None,
        )
        .await;
    assert_eq!(
        (status, body["kind"].as_str()),
        (StatusCode::FORBIDDEN, Some("forbidden"))
    );
    let (status, _) = lab
        .call("GET", "/api/v1/apps/self/capabilities/machines", None, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = lab
        .call(
            "GET",
            "/api/v1/apps/self/capabilities/root",
            Some(secret),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for path in [
        "/api/v1/overview",
        "/api/v1/apps/installed",
        "/api/v1/notifications",
    ] {
        let (status, _) = lab.call("GET", path, Some(secret), None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
    }
}

#[tokio::test]
async fn a_person_gets_the_notifications_they_subscribed_to() {
    let lab = lab().await;
    let (status, body) = lab
        .call(
            "PUT",
            "/api/v1/notifications/subscriptions",
            Some(VIEWER),
            Some(json!({ "topics": ["apps", "app:wiki"] })),
        )
        .await;
    assert_eq!(
        (status, &body["topics"]),
        (StatusCode::OK, &json!(["apps", "app:wiki"]))
    );
    let (status, _) = lab
        .call(
            "PUT",
            "/api/v1/notifications/subscriptions",
            Some(VIEWER),
            Some(json!({ "topics": ["everything"] })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    lab.install().await;
    lab.notifier.catch_up().await.unwrap();
    let (status, list) = lab
        .call("GET", "/api/v1/notifications", Some(VIEWER), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["unread"], 1);
    assert_eq!(list["notifications"][0]["event"]["kind"], "app_installed");
    let (_, operators) = lab
        .call("GET", "/api/v1/notifications", Some(OPERATOR), None)
        .await;
    assert_eq!(operators["unread"], 0, "the operator subscribed to nothing");
    let id = list["notifications"][0]["id"].as_u64().unwrap();
    let (status, marked) = lab
        .call(
            "POST",
            "/api/v1/notifications/read",
            Some(VIEWER),
            Some(json!({ "id": id })),
        )
        .await;
    assert_eq!((status, &marked["marked"]), (StatusCode::OK, &json!(1)));
    let (_, list) = lab
        .call(
            "GET",
            "/api/v1/notifications?unread=true",
            Some(VIEWER),
            None,
        )
        .await;
    assert!(list["notifications"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn events_are_paged_and_streamed() {
    let lab = lab().await;
    lab.install().await;
    let (status, page) = lab
        .call("GET", "/api/v1/events?after=0", Some(VIEWER), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let kinds: Vec<&str> = page["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["action_ran", "app_installed"]);
    let request = Request::builder()
        .uri("/api/v1/events/stream")
        .header("authorization", format!("Bearer {VIEWER}"))
        .header("last-event-id", "1")
        .body(Body::empty())
        .unwrap();
    let response = lab.router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers()["content-type"]
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));
    let mut body = response.into_body().into_data_stream();
    let chunk = tokio::time::timeout(Duration::from_secs(5), body.next())
        .await
        .expect("an event comes")
        .unwrap()
        .unwrap();
    let text = String::from_utf8_lossy(&chunk);
    assert!(
        text.contains("id: 2") && text.contains("event: app_installed"),
        "{text}"
    );
    let (status, _) = lab.call("GET", "/api/v1/events/stream", None, None).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "token mode closes the stream to strangers"
    );
}

/// Signs the viewer in and returns the session cookie and its CSRF token.
async fn signed_in(lab: &Lab) -> (String, String) {
    let request = Request::builder()
        .method("POST")
        .uri("/login")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(format!("token={VIEWER}&next=/")))
        .unwrap();
    let response = lab.router.clone().oneshot(request).await.unwrap();
    let cookie = response.headers()[axum::http::header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let request = Request::builder()
        .uri("/")
        .header("cookie", &cookie)
        .body(Body::empty())
        .unwrap();
    let response = lab.router.clone().oneshot(request).await.unwrap();
    let html = String::from_utf8(
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    let csrf = html
        .split("name=\"csrf\" value=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("the page carries the session's CSRF token")
        .to_string();
    (cookie, csrf)
}

#[tokio::test]
async fn a_stream_ends_once_its_session_is_over() {
    let lab = lab().await;
    let (cookie, csrf) = signed_in(&lab).await;
    let request = Request::builder()
        .uri("/api/v1/events/stream")
        .header("cookie", &cookie)
        .body(Body::empty())
        .unwrap();
    let response = lab.router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body().into_data_stream();
    // Signing out ends the session...
    let request = Request::builder()
        .method("POST")
        .uri("/logout")
        .header("cookie", &cookie)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(format!("csrf={csrf}")))
        .unwrap();
    let response = lab.router.clone().oneshot(request).await.unwrap();
    assert!(response.status().is_redirection(), "{}", response.status());
    // ...so what happens next is not sent, and the stream ends.
    lab.install().await;
    let next = tokio::time::timeout(Duration::from_secs(5), body.next())
        .await
        .expect("the stream ends rather than waiting");
    assert!(next.is_none(), "an event reached a signed-out session");
}

async fn open_stream(lab: &Lab, token: &str) -> axum::response::Response {
    let request = Request::builder()
        .uri("/api/v1/events/stream")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    lab.router.clone().oneshot(request).await.unwrap()
}

#[tokio::test]
async fn one_caller_cannot_take_every_event_stream() {
    let lab = lab().await;
    let mut held = Vec::new();
    for _ in 0..8 {
        let response = open_stream(&lab, VIEWER).await;
        assert_eq!(response.status(), StatusCode::OK);
        held.push(response);
    }
    let refused = open_stream(&lab, VIEWER).await;
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    let operator = open_stream(&lab, OPERATOR).await;
    assert_eq!(
        operator.status(),
        StatusCode::OK,
        "another caller still gets one"
    );
    drop(held.pop());
    assert_eq!(open_stream(&lab, VIEWER).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn mcp_marks_what_services_and_apps_wrote_as_untrusted() {
    let lab = lab().await;
    lab.install().await;
    for tool in ["inventory", "adapters", "routes", "sections"] {
        let body =
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool}});
        let (_, answer) = lab.call("POST", "/mcp", Some(VIEWER), Some(body)).await;
        let data = &answer["result"]["structuredContent"];
        assert!(data.is_object(), "{tool}: {answer}");
        assert!(data.get("untrusted").is_none(), "{tool}: our own words");
    }
    let others = crate::mcp::TOOLS
        .iter()
        .map(|tool| tool.name)
        .filter(|name| {
            !["lab_context", "inventory", "adapters", "routes", "sections"].contains(name)
        });
    for tool in others {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": {}}});
        let (status, answer) = lab.call("POST", "/mcp", Some(VIEWER), Some(body)).await;
        assert_eq!(status, StatusCode::OK);
        let data = &answer["result"]["structuredContent"];
        assert_eq!(data["untrusted"], crate::mcp::UNTRUSTED, "{tool}");
        let text = answer["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains(crate::mcp::UNTRUSTED),
            "{tool}: the text carries the warning"
        );
    }
}

#[tokio::test]
async fn an_app_prefixed_token_is_no_way_around_sign_in() {
    // With open reading, a token that is not valid is still refused: an
    // app-prefixed one is not taken for "nobody" on a reading route.
    let lab = lab_with("open", true).await;
    let installed = lab.install().await;
    let secret = installed["secret"].as_str().unwrap().to_owned();
    for token in [secret.as_str(), "paapeos_app_guess"] {
        for path in ["/api/v1/overview", "/api/v1/sections", "/healthz"] {
            let (status, _) = lab.call("GET", path, Some(token), None).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
        }
    }
    let (status, _) = lab.call("GET", "/api/v1/overview", None, None).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "open reading still works without a token"
    );
    // With the platform off, the prefix means nothing: the token is simply
    // not valid, on the apps' route too.
    let lab = lab_with("open", false).await;
    for path in [
        "/api/v1/overview",
        "/api/v1/apps/self/capabilities/machines",
    ] {
        let (status, _) = lab.call("GET", path, Some("paapeos_app_guess"), None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
    }
}

/// A store of apps that cannot be read.
struct Unreadable;

#[paapeos_core::async_trait]
impl AppStore for Unreadable {
    async fn apps(&self) -> ProviderResult<Vec<AppRecord>> {
        Err(ProviderError::Unreachable("the disk is gone".into()))
    }
    async fn app(&self, _: &AppId) -> ProviderResult<Option<AppRecord>> {
        Err(ProviderError::Unreachable("the disk is gone".into()))
    }
    async fn put_app(&self, _: AppRecord, _: Option<u64>) -> ProviderResult<bool> {
        Err(ProviderError::Unreachable("the disk is gone".into()))
    }
    async fn remove_app(&self, _: &AppId, _: u64) -> ProviderResult<bool> {
        Err(ProviderError::Unreachable("the disk is gone".into()))
    }
    async fn manifests(&self, _: &AppId) -> ProviderResult<Vec<ManifestRevision>> {
        Err(ProviderError::Unreachable("the disk is gone".into()))
    }
    async fn person_salt(&self, _: [u8; 32]) -> ProviderResult<[u8; 32]> {
        Err(ProviderError::Unreachable("the disk is gone".into()))
    }
}

#[tokio::test]
async fn a_section_whose_apps_cannot_be_read_says_so() {
    let lab = lab_on("open", true, Some(Arc::new(Unreadable))).await;
    let (status, html) = lab.page("/sections/finance").await;
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "not a 404: the section exists"
    );
    assert!(html.contains("could not be read") && html.contains("Finance"));
    let (status, _) = lab.page("/sections/nowhere").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_app_in_a_built_in_section_shows_on_its_module_page() {
    let lab = lab_with("open", true).await;
    let (status, before) = lab.page("/media").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !before.contains("Installed apps"),
        "with no app placed there the page is what it was"
    );
    let manifest = LINK.replace("section = \"apps\"", "section = \"media\"");
    let (status, body) = lab
        .call(
            "POST",
            "/api/v1/apps/installed",
            Some(OPERATOR),
            Some(json!({ "manifest": manifest })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, after) = lab.page("/media").await;
    assert_eq!(status, StatusCode::OK);
    assert!(after.contains("Installed apps") && after.contains("https://wiki.example.com"));
    let (status, _) = lab
        .call(
            "POST",
            "/api/v1/apps/installed/wiki/disable",
            Some(OPERATOR),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, disabled) = lab.page("/media").await;
    assert!(
        !disabled.contains("Installed apps"),
        "a disabled app is not shown"
    );
}

#[tokio::test]
async fn the_mcp_events_tool_reads_on_from_its_cursor() {
    let lab = lab().await;
    lab.install().await;
    let read = |after: Option<u64>| {
        let mut arguments = json!({ "limit": 1 });
        if let Some(after) = after {
            arguments["after"] = after.into();
        }
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "events", "arguments": arguments}})
    };
    let (_, first) = lab
        .call("POST", "/mcp", Some(VIEWER), Some(read(Some(0))))
        .await;
    let page = &first["result"]["structuredContent"];
    assert_eq!(page["events"].as_array().unwrap().len(), 1, "{first}");
    let next = page["next"].as_u64().unwrap();
    assert_eq!(page["events"][0]["seq"], next);
    assert_eq!(page["untrusted"], crate::mcp::UNTRUSTED);
    let (_, second) = lab
        .call("POST", "/mcp", Some(VIEWER), Some(read(Some(next))))
        .await;
    let page = &second["result"]["structuredContent"];
    if let Some(event) = page["events"].as_array().unwrap().first() {
        assert!(event["seq"].as_u64().unwrap() > next);
    } else {
        assert_eq!(page["next"], next, "nothing new: the same cursor");
    }
    // Without after: the newest.
    let (_, newest) = lab
        .call("POST", "/mcp", Some(VIEWER), Some(read(None)))
        .await;
    assert!(
        newest["result"]["structuredContent"]["next"]
            .as_u64()
            .unwrap()
            >= next
    );
}

#[tokio::test]
async fn a_stream_opened_before_a_revocation_stops_naming_the_service() {
    use paapeos_core::events::EventKind;
    use paapeos_core::model::Health;
    use paapeos_core::ports::EventSink;
    let lab = lab().await;
    let down = |subject: &str| EventKind::HealthChanged {
        subject: subject.into(),
        from: Health::Up,
        to: Health::Down,
    };
    let bus = lab.notifier.bus().clone();
    let mut body = open_stream(&lab, VIEWER)
        .await
        .into_body()
        .into_data_stream();
    let mut next = async || {
        let chunk = tokio::time::timeout(Duration::from_secs(5), body.next()).await;
        let chunk = chunk.expect("an event comes").unwrap().unwrap();
        String::from_utf8_lossy(&chunk).into_owned()
    };
    bus.publish(down("diary")).await.unwrap();
    assert!(next().await.contains("diary"));
    let rules = "[services.diary.people]\nphone = \"operate\"\n";
    lab.notifier.set_access(toml::from_str(rules).unwrap());
    bus.publish(down("diary")).await.unwrap();
    bus.publish(down("wiki")).await.unwrap();
    let after = next().await;
    assert!(
        after.contains("wiki") && !after.contains("diary"),
        "{after}"
    );
    // The log and the tool of agents say the same.
    let (_, page) = lab
        .call("GET", "/api/v1/events?after=0", Some(VIEWER), None)
        .await;
    assert_eq!(page["events"].as_array().unwrap().len(), 1, "{page}");
    assert_eq!(page["next"], 3);
    let asked = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "events", "arguments": {}}});
    let (_, told) = lab
        .call("POST", "/mcp", Some(VIEWER), Some(asked.clone()))
        .await;
    assert!(!told.to_string().contains("diary"), "{told}");
    let (_, told) = lab.call("POST", "/mcp", Some(OPERATOR), Some(asked)).await;
    assert!(told.to_string().contains("diary"), "{told}");
}

#[tokio::test]
async fn an_installed_app_hidden_by_a_rule_is_in_no_answer() {
    let rules = "[apps.wiki.people]\nphone = \"operate\"\n";
    let lab = lab_ruled("token", true, None, rules).await;
    lab.install().await;
    let tool = |name: &str| {
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": name, "arguments": {}}})
    };
    for (token, seen) in [(OPERATOR, true), (VIEWER, false)] {
        for path in [
            "/api/v1/apps/installed",
            "/api/v1/sections/apps/apps",
            "/api/v1/events?after=0",
            "/api/v1/audit",
        ] {
            let (status, answer) = lab.call("GET", path, Some(token), None).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            let named = answer.to_string().to_lowercase().contains("wiki");
            assert_eq!(named, seen, "{path}: {answer}");
        }
        for name in ["installed_apps", "events"] {
            let (_, answer) = lab
                .call("POST", "/mcp", Some(token), Some(tool(name)))
                .await;
            let named = answer.to_string().to_lowercase().contains("wiki");
            assert_eq!(named, seen, "{name}: {answer}");
        }
    }
    let ask = |id: &'static str| {
        let path = format!("/api/v1/apps/installed/{id}");
        let lab = &lab;
        async move { lab.call("GET", &path, Some(VIEWER), None).await }
    };
    let (hidden, absent) = (ask("wiki").await, ask("absent").await);
    assert_eq!(hidden.0, StatusCode::NOT_FOUND);
    assert_eq!(
        hidden.1.to_string().replace("wiki", "absent"),
        absent.1.to_string()
    );
}
