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
use paapeos_core::ports::{
    AppCall, AppClient, AppRequest, AppStore, FileGoing, ManualClock, Pieces, ProviderError,
    ProviderResult,
};
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tower::ServiceExt;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";
const MEMBER: &str = "paapeos_member-token-0123456789abcdef";
const LINK: &str = include_str!("../../paapeos-core/src/apps/manifest/fixtures/link.toml");

struct Lab {
    router: Router,
    notifier: Arc<Notifier>,
}

/// An app of the household, served over HTTP: whatever is asked of `tick`
/// succeeds, unless the quest is `lost`, is `cold`, which it says of its
/// parameter, or is `gone`, when it does not answer.
struct Quests;

const QUESTS: &str = r#"
manifest_version = 1
[app]
id = "quests"
version = "1.0.0"
name = "Quests"
section = "house"
icon = "apps"
levels = ["shortcut", "screen", "actions"]
audience = "member"
places = ["week", "all"]
[entry]
kind = "http"
protocol = "paapeos-app/1"
[[widgets]]
id = "week"
placement = "screen"
title = "This week"
titles = { es = "Esta semana" }
screen = "week"
blocks = ["cards", "table", "form"]
[[widgets]]
id = "all"
placement = "screen"
title = "Every quest"
screen = "all"
blocks = ["cards"]
[[widgets]]
id = "one"
placement = "screen"
title = "Quest"
screen = "one"
blocks = ["notice"]
[[widgets]]
id = "aside"
placement = "section"
title = "Aside"
screen = "aside"
blocks = ["notice"]
[[actions]]
id = "tick"
label = "Done"
role = "member"
undo = "untick"
personal = true
audit = { verb = "quest.tick", target = "{quest}" }
[[actions.params]]
name = "quest"
type = "string"
[[actions]]
id = "untick"
label = "Undo"
role = "member"
undo = "tick"
personal = true
audit = { verb = "quest.untick" }
[[actions]]
id = "plan"
label = "Plan the week"
role = "member"
confirm = "Plan the week?"
audit = { verb = "week.plan" }
[[actions]]
id = "clear"
label = "Clear the week"
role = "operator"
confirm = "Clear the week?"
audit = { verb = "week.clear" }
[[actions]]
id = "badge"
label = "Save the badge"
role = "member"
confirm = "Save it?"
audit = { verb = "badge.save" }
[[actions.params]]
name = "picture"
type = "photo"
max_megabytes = 1
[[actions.params]]
name = "name"
type = "string"
"#;

/// A picture, as far as its first bytes say.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n and the rest";

#[paapeos_core::async_trait]
impl AppClient for Quests {
    async fn ask(&self, _: AppCall<'_>, request: AppRequest<'_>) -> ProviderResult<Vec<u8>> {
        let answer = match request {
            AppRequest::Manifest => {
                let manifest = paapeos_core::apps::Manifest::from_toml(QUESTS).unwrap();
                serde_json::to_value(manifest).unwrap()
            }
            AppRequest::Action { body, .. } if String::from_utf8_lossy(body).contains("lost") => {
                json!({ "outcome": "failed", "message": "the river was too cold" })
            }
            AppRequest::Action { body, .. } if String::from_utf8_lossy(body).contains("cold") => {
                json!({ "outcome": "failed", "message": "Wear a coat.", "param": "quest" })
            }
            AppRequest::Action { body, .. } if String::from_utf8_lossy(body).contains("gone") => {
                return Err(ProviderError::Timeout("slow".into()))
            }
            AppRequest::Action { .. } => json!({ "outcome": "succeeded" }),
            AppRequest::Screen { screen: "week", .. } => {
                let one = json!({ "kind": "app_screen", "app": "quests", "screen": "one", "item": "run" });
                json!({ "blocks": [
                    { "type": "cards", "title": "", "style": "row", "cards": [
                        { "title": "Run", "lines": [], "meters": [], "target": one }] },
                    { "type": "table", "title": "Due", "note": null,
                      "columns": [{ "label": "", "numeric": false }],
                      "rows": [[{ "type": "command", "label": "", "command": {
                          "action": "call", "id": "app.quests.plan", "arguments": {} } }]] },
                    { "type": "main" },
                    { "type": "form", "title": "One more", "note": null, "submit": "", "error": null,
                      "command": { "action": "call", "id": "app.quests.tick", "arguments": {} },
                      "fields": [] }
                ] })
            }
            AppRequest::Screen {
                screen: "one",
                item,
            } => json!({ "title": "One quest", "blocks": [
                { "type": "notice", "title": "", "tone": "good", "text": format!("about {item:?}"),
                  "detail": null, "code": null }
            ] }),
            _ => return Err(ProviderError::NotFound("nothing there".into())),
        };
        Ok(answer.to_string().into_bytes())
    }
    /// It keeps nothing, and calls a file by its type and size.
    async fn send_file(
        &self,
        _: AppCall<'_>,
        file: FileGoing<'_>,
        pieces: &mut dyn Pieces,
    ) -> ProviderResult<Vec<u8>> {
        let mut size = 0;
        while let Some(piece) = pieces.next().await? {
            size += piece.len();
        }
        let kind = file.content_type.replace('/', ".");
        Ok(json!({ "file": format!("{kind}-{size}") })
            .to_string()
            .into_bytes())
    }
    async fn picture(&self, _: AppCall<'_>, id: &str, _: usize) -> ProviderResult<Vec<u8>> {
        match id {
            "badge" => Ok(PNG.to_vec()),
            "page" => Ok(b"<script>alert(1)</script>".to_vec()),
            _ => Err(ProviderError::NotFound("nothing there".into())),
        }
    }
    async fn is_up(&self, _: &str, _: &paapeos_core::apps::HealthCheck) -> ProviderResult<bool> {
        Ok(true)
    }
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
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"kid\"\nrole = \"member\"\nsha256 = \"{}\"\n",
        auth::hash_token(OPERATOR),
        auth::hash_token(VIEWER),
        auth::hash_token(MEMBER)
    );
    let auth_settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(1_000_000));
    let finance: paapeos_core::sections::SectionDeclaration = toml::from_str(
        "id = \"finance\"\nicon = \"wallet\"\norder = 35\nnames = { en = \"Finance\", es = \"Finanzas\", pt = \"Finanças\" }\n",
    )
    .unwrap();
    let house: paapeos_core::sections::SectionDeclaration = toml::from_str(
        "id = \"house\"\nicon = \"home\"\norder = 36\naudience = \"member\"\nnames = { en = \"House\", es = \"Casa\", pt = \"Casa\" }\n",
    )
    .unwrap();
    let sections = SectionCatalog::new(vec![finance, house]).unwrap();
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
                allowed_hosts: vec!["wiki.example.com".into(), "192.0.2.40:8080".into()],
            },
            sections: sections.clone(),
            adapters: Vec::new(),
            services: Vec::new(),
            core: "0.10.0".parse().unwrap(),
            limit: Duration::from_secs(1),
            action_limit: ActionLimit::default(),
        },
    )
    .with_client(Arc::new(Quests))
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
        server: ServerSettings {
            shell: true,
            ..ServerSettings::default()
        },
        auth: Auth::from_settings(&auth_settings)
            .unwrap()
            .with_sessions(store.clone(), store.clone(), false)
            .with_credentials(store.clone(), store.clone()),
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
        .uri("/overview")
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

impl Lab {
    /// Installs [`Quests`], granted every action it asks for but those in
    /// `without`.
    async fn install_quests(&self, without: &[&str]) {
        let actions: Vec<&str> = ["tick", "untick", "plan", "clear", "badge"]
            .into_iter()
            .filter(|action| !without.contains(action))
            .collect();
        let (status, body) = self
            .call(
                "POST",
                "/api/v1/apps/installed",
                Some(OPERATOR),
                Some(json!({
                    "endpoint": "http://192.0.2.40:8080",
                    "grants": { "actions": actions },
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }

    async fn run(&self, token: &str, action: &str, arguments: Value) -> (StatusCode, Value) {
        self.call(
            "POST",
            &format!("/api/v1/actions/app.quests.{action}"),
            Some(token),
            Some(json!({ "arguments": arguments })),
        )
        .await
    }

    /// The newest audit entry, as the operator reads it.
    async fn last_audited(&self) -> Value {
        let (_, audit) = self
            .call("GET", "/api/v1/audit?limit=1", Some(OPERATOR), None)
            .await;
        audit["data"][0].clone()
    }
}

/// The fields of an app's form carry the core's own names: they are read back
/// in one place, and nothing else a front end sends is a parameter.
#[tokio::test]
async fn an_apps_form_is_sent_by_the_names_the_core_gave_its_fields() {
    let lab = lab().await;
    lab.install_quests(&[]).await;
    let send = |id: &'static str, fields: Value| {
        let command = json!({ "action": "call", "id": id, "arguments": {} });
        let body = json!({ "command": command, "fields": fields });
        lab.call("POST", "/api/v1/commands", Some(MEMBER), Some(body))
    };
    let tick = "app.quests.tick";
    let (status, body) = send(tick, json!({ "p.quest": "run" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Without the prefix it is no field of the form, and nothing runs.
    for fields in [
        json!({ "quest": "run" }),
        json!({ "p.quest": "run", "quest.of": "run" }),
    ] {
        let (status, body) = send(tick, fields).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body.to_string().contains("no form of an app has"), "{body}");
    }
    let (status, body) = send(tick, json!({ "p.quest": "run", "p.force": "1" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // A value that is refused comes back in its field, with why.
    for (value, why) in [
        ("", "Fill this in."),
        ("x".repeat(257).as_str(), "At most 256"),
    ] {
        let (status, body) = send(tick, json!({ "p.quest": value })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        let form = &body["screen"]["blocks"][0];
        assert_eq!(form["type"], "form");
        let field = &form["fields"][0];
        assert_eq!(
            (&field["name"], &field["value"]),
            (&json!("p.quest"), &json!(value))
        );
        assert!(field["error"].as_str().unwrap().starts_with(why), "{field}");
    }

    // So does one the app says it could not do: its sentence in the form,
    // and no operation's id.
    let above = json!("the river was too cold");
    for (value, form_error, field_error) in [
        ("lost", above, Value::Null),
        ("cold", Value::Null, json!("Wear a coat.")),
    ] {
        let (status, body) = send(tick, json!({ "p.quest": value })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        let form = &body["screen"]["blocks"][0];
        assert_eq!(
            (&form["type"], &form["error"]),
            (&json!("form"), &form_error)
        );
        let field = &form["fields"][0];
        assert_eq!(
            (&field["value"], &field["error"]),
            (&json!(value), &field_error)
        );
        assert!(!body.to_string().contains("op-"), "{body}");
    }
    // Nobody knows what one that did not answer did: no form to send again.
    let (status, body) = send(tick, json!({ "p.quest": "gone" })).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert_eq!(body["screen"]["blocks"][0]["type"], "notice");
}

#[tokio::test]
async fn a_member_runs_an_apps_action_for_members_over_http() {
    let lab = lab().await;
    lab.install_quests(&["plan"]).await;
    let (status, body) = lab.run(MEMBER, "tick", json!({ "quest": "river" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // One for operators, refused and recorded.
    let (status, body) = lab.run(MEMBER, "clear", json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let last = lab.last_audited().await;
    assert_eq!(last["actor"], "kid", "{last}");
    assert_eq!(last["outcome"]["result"], "refused", "{last}");
    // One the operator did not grant is not in the catalog.
    let (status, _) = lab.run(MEMBER, "plan", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // The catalog itself stays closed to members.
    let (status, _) = lab.call("GET", "/api/v1/actions", Some(MEMBER), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_program_issued_to_read_runs_no_action_of_the_household() {
    let lab = lab().await;
    lab.install_quests(&[]).await;
    // Two programs of the same person: one let to open their apps.
    let mut tokens = Vec::new();
    for (name, reads) in [("reader", json!([])), ("tablet", json!(["apps"]))] {
        let request = json!({ "name": name, "kind": "agent", "role": "viewer", "reads": reads });
        let (status, issued) = lab
            .call("POST", "/api/v1/credentials", Some(VIEWER), Some(request))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{issued}");
        tokens.push(issued["token"].as_str().unwrap().to_string());
    }
    let (reader, tablet) = (tokens[0].as_str(), tokens[1].as_str());
    for (action, arguments) in [("tick", json!({ "quest": "river" })), ("plan", json!({}))] {
        let (status, body) = lab.run(reader, action, arguments.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{action} {body}");
        assert_eq!(lab.last_audited().await["outcome"]["result"], "refused");
        let path = format!("/api/v1/apps/installed/quests/actions/{action}");
        let body = json!({ "params": arguments });
        let (status, body) = lab.call("POST", &path, Some(reader), Some(body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{action} {body}");
    }
    let (status, body) = lab.run(tablet, "tick", json!({ "quest": "river" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Nor is it offered one; its person and their other program are.
    for (token, offered) in [(reader, 1), (tablet, 5), (VIEWER, 5)] {
        let (_, list) = lab.call("GET", "/api/v1/actions", Some(token), None).await;
        let of_the_app = list["actions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|spec| spec["id"].as_str().unwrap().starts_with("app.quests."));
        assert_eq!(of_the_app.count(), offered);
    }
}

#[tokio::test]
async fn a_viewer_finds_nothing_of_another_persons_personal_action() {
    let lab = lab().await;
    lab.install_quests(&[]).await;
    let everything = || async {
        let mut read = Vec::new();
        for path in [
            "/api/v1/audit?limit=1000",
            "/api/v1/audit?action=app.quests.personal",
            "/api/v1/audit?actor=kid",
            "/api/v1/events?after=0",
        ] {
            let (status, body) = lab.call("GET", path, Some(VIEWER), None).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            read.push(body.to_string());
        }
        read
    };
    let before = everything().await;
    let (status, body) = lab.run(MEMBER, "tick", json!({ "quest": "river" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(everything().await, before, "after a success");
    let (status, body) = lab.run(MEMBER, "tick", json!({ "quest": "lost" })).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    assert!(
        body.to_string().contains("too cold"),
        "the app's words are for who asked: {body}"
    );
    assert_eq!(everything().await, before, "after a failure");
    let (status, _) = lab.run(MEMBER, "tick", json!({ "river": 1 })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(everything().await, before, "after a refusal");

    // An operator reads that it happened, not what it was.
    let (_, audit) = lab
        .call("GET", "/api/v1/audit?actor=kid", Some(OPERATOR), None)
        .await;
    let entries = audit["data"].as_array().unwrap();
    assert_eq!(entries.len(), 5, "{audit}");
    for entry in entries {
        assert_eq!(entry["action"], "app.quests.personal");
        assert_eq!(entry["target"], "quests");
    }
    let text = audit.to_string();
    for word in ["tick", "river", "lost", "cold"] {
        assert!(!text.contains(word), "{word} in {text}");
    }
}

/// Sends `request` and reads the whole answer.
async fn answer(lab: &Lab, request: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
    let response = lab.router.clone().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    (parts.status, parts.headers, bytes.to_vec())
}

#[tokio::test]
async fn a_file_for_an_app_is_sent_raw_and_refused_with_its_field() {
    let lab = lab().await;
    lab.install_quests(&[]).await;
    let put = async |query: &str, token: Option<&str>, bytes: Vec<u8>| {
        let mut request = Request::put(format!("/api/v1/files/sent?{query}"))
            // What a device says it is decides nothing.
            .header("content-type", "text/html")
            .header("content-length", bytes.len());
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let (status, _, body) = answer(&lab, request.body(Body::from(bytes)).unwrap()).await;
        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        (status, body)
    };
    let badge = "action=app.quests.badge&field=p.picture";
    let (status, body) = put(badge, Some(MEMBER), PNG.to_vec()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({ "file": format!("image.png-{}", PNG.len()) }));

    let mut large = PNG.to_vec();
    large.resize(1024 * 1024 + 1, 0);
    for (query, token, bytes, status, kind) in [
        (badge, MEMBER, b"PK\x03\x04".to_vec(), 415, "not_accepted"),
        (badge, MEMBER, large, 413, "too_large"),
        (
            "action=app.quests.badge&field=p.name",
            MEMBER,
            PNG.to_vec(),
            404,
            "not_found",
        ),
        (
            "action=app.quests.badge&field=picture",
            MEMBER,
            PNG.to_vec(),
            404,
            "not_found",
        ),
        (
            "action=app.other.badge&field=p.picture",
            MEMBER,
            PNG.to_vec(),
            404,
            "not_found",
        ),
        (
            "action=restart_workload&field=p.name",
            OPERATOR,
            PNG.to_vec(),
            404,
            "not_found",
        ),
    ] {
        let (found, body) = put(query, Some(token), bytes).await;
        assert_eq!(found.as_u16(), status, "{query}: {body}");
        assert_eq!(body["kind"], kind, "{query}: {body}");
        assert_eq!(body["error"], body["message"]);
        if status == 415 || status == 413 {
            assert_eq!(body["field"], "p.picture");
        }
    }
    let (status, _) = put(badge, None, PNG.to_vec()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // A browser's session sends its token, as for a command.
    let (cookie, csrf) = signed_in(&lab).await;
    for (token, status) in [(None, StatusCode::FORBIDDEN), (Some(&csrf), StatusCode::OK)] {
        let mut request =
            Request::put(format!("/api/v1/files/sent?{badge}")).header("cookie", &cookie);
        if let Some(token) = token {
            request = request.header("x-csrf-token", token);
        }
        let sent = answer(&lab, request.body(Body::from(PNG)).unwrap()).await;
        assert_eq!(sent.0, status);
    }
}

/// A device that is still sending when it is refused reads why.
#[tokio::test]
async fn the_rest_of_a_refused_file_is_read_and_dropped() {
    let lab = lab().await;
    lab.install_quests(&[]).await;
    let taken = Arc::new(AtomicUsize::new(0));
    let count = taken.clone();
    let pieces = (0..40).map(move |_| {
        count.fetch_add(1, Ordering::Relaxed);
        Ok::<_, std::io::Error>([&b"PK\x03\x04"[..], &[0; 1000]].concat())
    });
    let request = Request::put("/api/v1/files/sent?action=app.quests.badge&field=p.picture")
        .header("authorization", format!("Bearer {MEMBER}"))
        .body(Body::from_stream(futures::stream::iter(pieces)))
        .unwrap();
    let (status, _, _) = answer(&lab, request).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(taken.load(Ordering::Relaxed), 40);
}

#[tokio::test]
async fn a_picture_of_an_app_is_kept_nowhere_and_runs_nothing() {
    let lab = lab().await;
    lab.install_quests(&[]).await;
    let get = async |path: &str, token: &str| {
        let request = Request::get(format!("/api/v1/apps/installed/{path}"))
            .header("authorization", format!("Bearer {token}"));
        answer(&lab, request.body(Body::empty()).unwrap()).await
    };
    let (status, headers, body) = get("quests/pictures/badge", MEMBER).await;
    assert_eq!((status, &*body), (StatusCode::OK, PNG));
    for (name, value) in [
        ("content-type", "image/png"),
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("content-security-policy", "default-src 'none'; sandbox"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        let all: Vec<_> = headers.get_all(name).iter().collect();
        assert_eq!(all, [value], "{name}");
    }
    assert!(headers.get("content-disposition").is_none());
    let none = get("nowhere/pictures/badge", MEMBER).await;
    assert_eq!(none.0, StatusCode::NOT_FOUND);
    for path in [
        "quests/pictures/page",
        "quests/pictures/gone",
        "quests/pictures/a%2Fb",
    ] {
        let other = get(path, MEMBER).await;
        assert_eq!((other.0, other.2), (none.0, none.2.clone()), "{path}");
    }
}

/// A body whose pieces come one after another and never all at once, as from a
/// connection: a reader takes whatever is there.
fn as_a_device_sends(body: &[u8]) -> Body {
    let pieces = body.chunks(64 * 1024).map(<[u8]>::to_vec).enumerate();
    let pieces = futures::stream::iter(pieces.collect::<Vec<_>>());
    let coming = futures::StreamExt::then(pieces, |(at, piece)| async move {
        if at > 0 {
            tokio::task::yield_now().await;
        }
        Ok::<_, std::io::Error>(piece)
    });
    Body::from_stream(coming)
}

/// A form in parts, each `(name, file name, value)`.
fn in_parts(parts: &[(&str, Option<&str>, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, file, value) in parts {
        let file = file.map_or(String::new(), |file| {
            format!("; filename=\"{file}\"\r\nContent-Type: image/png")
        });
        let head =
            format!("--edge\r\nContent-Disposition: form-data; name=\"{name}\"{file}\r\n\r\n");
        body.extend_from_slice(head.as_bytes());
        body.extend_from_slice(value);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"--edge--\r\n");
    body
}

#[tokio::test]
async fn a_form_with_a_file_works_without_a_script() {
    let lab = lab().await;
    lab.install_quests(&[]).await;
    let (cookie, csrf) = signed_in(&lab).await;
    let command =
        json!({ "action": "call", "id": "app.quests.badge", "arguments": {} }).to_string();
    let send = async |parts: &[(&str, Option<&str>, &[u8])]| {
        let request = Request::post("/actions/command")
            .header("cookie", &cookie)
            .header("content-type", "multipart/form-data; boundary=edge")
            .body(as_a_device_sends(&in_parts(parts)))
            .unwrap();
        let (status, _, body) = answer(&lab, request).await;
        (status, String::from_utf8(body).unwrap())
    };
    let own = [
        ("csrf", None, csrf.as_bytes()),
        ("command", None, command.as_bytes()),
    ];
    let back = ("_back", None, &b"/apps"[..]);
    let picture = ("p.picture", Some("cat.txt"), PNG);
    let name = ("p.name", None, &b"Cat"[..]);

    let (status, page) = send(&[own[0], own[1], back, picture, name]).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
    let audited = lab.last_audited().await;
    assert_eq!(audited["action"], "app.quests.badge.save", "{audited}");

    // A file before the page's own two is not read, whatever it is.
    for parts in [
        &[picture, own[0], own[1], name][..],
        &[own[0], picture, own[1], name],
        &[name, own[0], own[1], picture],
    ] {
        assert_eq!(send(parts).await.0, StatusCode::BAD_REQUEST);
    }
    // Nor with the token of another session.
    let forged = ("csrf", None, &b"forged"[..]);
    let (status, _) = send(&[forged, own[1], picture, name]).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(lab.last_audited().await, audited, "nothing was asked");

    // One that is refused comes back in its field, with what was written.
    let page_as_picture = ("p.picture", Some("cat.png"), &b"<html>"[..]);
    let (status, page) = send(&[own[0], own[1], page_as_picture, name]).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{page}");
    assert!(page.contains("This file is not accepted. Accepted: picture."));
    assert!(page.contains("enctype=\"multipart/form-data\""), "{page}");
    assert!(
        page.contains("name=\"p.name\" type=\"text\" value=\"Cat\""),
        "{page}"
    );

    // Also one larger than any form may be.
    let mut large = PNG.to_vec();
    large.resize(18 * 1024 * 1024, 0);
    let large = ("p.picture", Some("cat.png"), &large[..]);
    let (status, page) = send(&[own[0], own[1], name, large]).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{page}");
    assert!(page.contains("The file is larger than 1 MB."), "{page}");
    assert!(page.contains("value=\"Cat\""), "{page}");

    // No file chosen is a field that was not given.
    let empty = ("p.picture", Some(""), &b""[..]);
    let (status, page) = send(&[own[0], own[1], empty, name]).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(page.contains("Fill this in."), "{page}");

    // What the app already holds stays when another field was wrong.
    let nameless = ("p.name", None, &b""[..]);
    let (status, page) = send(&[own[0], own[1], picture, nameless]).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let held = format!("image.png-{}", PNG.len());
    let kept = format!("<input type=\"hidden\" name=\"p.picture\" value=\"{held}\">");
    assert!(
        page.contains(&kept) && page.contains("File received."),
        "{page}"
    );
    let kept = ("p.picture", None, held.as_bytes());
    let (status, page) = send(&[own[0], own[1], back, kept, empty, name]).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{page}");
}

/// What a page holds besides its navigation.
fn main_of(html: &str) -> &str {
    let after = html.split("<main").nth(1).unwrap();
    after.split("</main>").next().unwrap()
}

/// A screen of an app's own as a page (ADR 87), with no script: whose it is
/// and the way back, the bar, a row that opens a detail, and the main button.
#[tokio::test]
async fn a_place_of_an_app_is_a_page_in_a_frame() {
    let lab = lab().await;
    lab.install_quests(&[]).await;
    let (cookie, _) = signed_in(&lab).await;
    let read = async |path: &str, lang: &str| {
        let request = Request::builder()
            .uri(path)
            .header("cookie", format!("{cookie}; {LANG_COOKIE}={lang}"))
            .body(Body::empty())
            .unwrap();
        let response = lab.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&bytes).to_string())
    };
    let (status, html) = read("/apps/quests/screens/week", "en").await;
    assert_eq!(status, StatusCode::OK, "{html}");
    let main = main_of(&html);
    for held in [
        r#"<p class="place-app"><a href="/sections/house">"#,
        "<h1>This week</h1>",
        r#"aria-label="Screens of Quests""#,
        r#"<a href="/apps/quests/screens/week" aria-current="page">This week</a>"#,
        r#"<a href="/apps/quests/screens/all">Every quest</a>"#,
        r#"href="/apps/quests/screens/one?item=run""#,
        // A table and a form of the app under its name keep their titles.
        "<h2>Due</h2>",
        "<h2>One more</h2>",
        // The fields stand where the form does, and its button in reach.
        r#"<form id="main-form""#,
        r#"name="p.quest""#,
        r#"<div class="place-act">"#,
        r#"form="main-form""#,
    ] {
        assert!(main.contains(held), "{held}: {main}");
    }
    // The reader's theme comes after the page's own style, and the page does
    // not load itself again over what is being typed.
    let (own, theme) = (html.find("/assets/app.css"), html.find("/theme.css"));
    assert!(own.is_some() && own < theme, "{html}");
    assert!(!html.contains("http-equiv=\"refresh\""), "{html}");
    let (_, html) = read("/apps/quests/screens/week", "es").await;
    assert!(html.contains("Pantallas de Quests"), "{html}");
    assert!(html.contains("<h1>Esta semana</h1>"), "{html}");

    // A detail is none of the places, takes its own title and goes back to the
    // first one.
    let (status, html) = read("/apps/quests/screens/one?item=run", "en").await;
    assert_eq!(status, StatusCode::OK);
    let main = main_of(&html);
    assert!(main.contains("<h1>One quest</h1>"), "{main}");
    assert!(main.contains("about Some(&quot;run&quot;)"), "{main}");
    assert!(!main.contains("aria-current"), "{main}");
    let back = r#"<p class="place-app"><a href="/apps/quests/screens/week">"#;
    assert!(main.contains(back), "{main}");
    let (_, html) = read("/apps/quests/screens/one?item=a%2Fb", "en").await;
    assert!(html.contains("about None"), "an item that is none is none");

    // One the app does not answer says so, and is not a page that is missing.
    let (status, html) = read("/apps/quests/screens/all", "en").await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(html.contains("This application did not answer."), "{html}");

    // Another widget, another app and no app at all are one and the same.
    let missing = read("/apps/nothing/screens/week", "en").await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    for path in ["/apps/quests/screens/aside", "/apps/quests/screens/none"] {
        assert_eq!(read(path, "en").await, missing, "{path}");
    }
}

/// `POST /api/v1/ui/open` answers the same screen, and one answer for what the
/// caller does not see.
#[tokio::test]
async fn a_place_of_an_app_opens_for_whom_the_app_is_for() {
    let lab = lab_ruled(
        "token",
        true,
        None,
        "[apps.quests.people]\ntv = \"none\"\nkid = \"read\"\n",
    )
    .await;
    lab.install_quests(&[]).await;
    let open = |token: &'static str, app: &'static str, screen: &'static str| {
        let place = json!({ "kind": "app_screen", "app": app, "screen": screen });
        lab.call("POST", "/api/v1/ui/open", Some(token), Some(place))
    };
    let (status, body) = open(MEMBER, "quests", "week").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["blocks"][0]["type"], "places");
    assert_eq!(body["blocks"][0]["places"][0]["current"], true);
    let (status, detail) = open(MEMBER, "quests", "one").await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["title"], "One quest");
    let missing = open(VIEWER, "nothing", "week").await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    for (token, app, screen) in [
        (VIEWER, "quests", "week"),
        (MEMBER, "quests", "aside"),
        (MEMBER, "quests", "none"),
    ] {
        assert_eq!(open(token, app, screen).await, missing, "{app} {screen}");
    }
}
