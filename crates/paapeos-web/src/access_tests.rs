//! The access policy end to end: tokens, sessions, CSRF, roles and audit.

use super::*;
use axum::body::Body;
use axum::http::Request;
use paapeos_app::Providers;
use paapeos_core::async_trait;
use paapeos_core::config::Actions;
use paapeos_core::model::{
    App, AuditOutcome, ClusterNode, Workload, WorkloadKind, WorkloadRef, WorkloadVerb,
};
use paapeos_core::ports::{AuditLog, ClusterProvider, ProviderResult, Sourced, WorkloadControl};
use paapeos_store::MemoryStore;
use std::sync::Mutex;
use std::time::Duration;
use tower::ServiceExt;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";

struct Cluster;

#[async_trait]
impl ClusterProvider for Cluster {
    async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>> {
        Ok(Vec::new())
    }
    async fn workloads(&self) -> ProviderResult<Vec<Workload>> {
        Ok(vec![Workload {
            source: "cluster".to_string(),
            scope: "web".to_string(),
            name: "site".to_string(),
            kind: WorkloadKind::Service,
            ready: 1,
            desired: 1,
            verbs: vec![
                WorkloadVerb::Restart,
                WorkloadVerb::Diagnose,
                WorkloadVerb::Logs,
            ],
            rollout: None,
        }])
    }
    async fn exposed_apps(&self) -> ProviderResult<Vec<App>> {
        Ok(Vec::new())
    }
}

#[derive(Default)]
struct Control(Mutex<Vec<String>>);

#[async_trait]
impl WorkloadControl for Control {
    async fn restart(&self, kind: WorkloadKind, workload: &WorkloadRef) -> ProviderResult<()> {
        self.0.lock().unwrap().push(format!("{kind} {workload}"));
        Ok(())
    }
}

struct Lab {
    router: Router,
    control: Arc<Control>,
    audit: Arc<MemoryStore>,
}

fn lab(mode: &str) -> Lab {
    lab_with(mode, "", "")
}

/// A lab with more `tokens`, and the rules of access `rules`.
fn lab_with(mode: &str, tokens: &str, rules: &str) -> Lab {
    let raw = format!(
        "mode = \"{mode}\"\n\
         [[tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n{tokens}",
        auth::hash_token(OPERATOR),
        auth::hash_token(VIEWER)
    );
    let settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
    let control = Arc::new(Control::default());
    let audit = Arc::new(MemoryStore::default());
    let providers = Providers {
        cluster: vec![Sourced::new("cluster", Arc::new(Cluster))],
        control: vec![Sourced::new("cluster", control.clone())],
        ..Providers::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_millis(200))
        .with_actions(Actions {
            restart_namespaces: vec!["web".to_string()],
            ..Actions::default()
        })
        .with_access(toml::from_str(rules).unwrap())
        .with_audit(paapeos_app::audit::stamped(audit.clone()));
    let router = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&settings).unwrap().with_sessions(
            audit.clone(),
            audit.clone(),
            false,
        ),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    Lab {
        router,
        control,
        audit,
    }
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Answer {
    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or(serde_json::Value::Null)
    }
}

async fn call(lab: &Lab, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Answer {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = lab
        .router
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    Answer {
        status,
        headers,
        body: String::from_utf8_lossy(&bytes).to_string(),
    }
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

const RESTART: &str = r#"{"namespace":"web","kind":"Deployment","name":"site"}"#;

#[tokio::test]
async fn token_mode_closes_everything_but_health_and_sign_in() {
    let lab = lab("token");
    for path in [
        "/api/v1/infra",
        "/api/v1/context",
        "/context.md",
        "/api/v1/inventory",
        "/api/v1/audit",
    ] {
        let answer = call(&lab, "GET", path, &[], "").await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{path}");
        assert!(
            answer.headers.contains_key(header::WWW_AUTHENTICATE),
            "{path}"
        );
    }
    let mcp = call(
        &lab,
        "POST",
        "/mcp",
        &[("content-type", "application/json")],
        r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
    )
    .await;
    assert_eq!(mcp.status, StatusCode::UNAUTHORIZED);
    for path in ["/healthz", "/login", "/assets/app.css", "/api/v1/version"] {
        assert_eq!(
            call(&lab, "GET", path, &[], "").await.status,
            StatusCode::OK,
            "{path}"
        );
    }
    let page = call(&lab, "GET", "/infra?x=1", &[], "").await;
    assert_eq!(page.status, StatusCode::SEE_OTHER);
    assert_eq!(page.headers[header::LOCATION], "/login?next=/infra%3Fx%3D1");
}

#[tokio::test]
async fn a_wrong_token_is_refused_everywhere() {
    let lab = lab("open");
    let answer = call(
        &lab,
        "GET",
        "/api/v1/infra",
        &[("authorization", &bearer("nope"))],
        "",
    )
    .await;
    assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
    assert!(answer.headers[header::WWW_AUTHENTICATE]
        .to_str()
        .unwrap()
        .contains("invalid_token"));
}

#[tokio::test]
async fn another_authorization_scheme_is_ignored() {
    // A reverse proxy with HTTP Basic in front passes its `Authorization`
    // header on: it is not ours, and must not close the site or `/healthz`.
    let lab = lab("open");
    for scheme in [
        "Basic dXNlcjpwYXNz",
        "Digest username=\"x\"",
        "Negotiate abc",
    ] {
        for path in ["/healthz", "/", "/api/v1/infra"] {
            let answer = call(&lab, "GET", path, &[("authorization", scheme)], "").await;
            assert_eq!(answer.status, StatusCode::OK, "{scheme} on {path}");
        }
    }
}

/// In token mode another scheme counts as no credentials: public routes
/// answer, the rest ask for a token.
#[tokio::test]
async fn another_scheme_in_token_mode_is_no_credentials() {
    let lab = lab("token");
    let basic = [("authorization", "Basic dXNlcjpwYXNz")];
    assert_eq!(
        call(&lab, "GET", "/healthz", &basic, "").await.status,
        StatusCode::OK
    );
    let read = call(&lab, "GET", "/api/v1/infra", &basic, "").await;
    assert_eq!(read.status, StatusCode::UNAUTHORIZED);
    assert!(!read
        .headers
        .get(header::WWW_AUTHENTICATE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .contains("invalid_token"));
}

#[tokio::test]
async fn the_bearer_scheme_is_case_insensitive() {
    let lab = lab("token");
    for scheme in ["Bearer", "bearer", "BEARER", "BeArEr"] {
        let header = format!("{scheme} {VIEWER}");
        let answer = call(
            &lab,
            "GET",
            "/api/v1/infra",
            &[("authorization", &header)],
            "",
        )
        .await;
        assert_eq!(answer.status, StatusCode::OK, "{scheme}");
    }
    for value in ["BEARER nope", "Bearer", "Bearer "] {
        let answer = call(&lab, "GET", "/healthz", &[("authorization", value)], "").await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{value:?}");
    }
}

#[tokio::test]
async fn a_viewer_reads_but_its_restart_is_refused_and_audited() {
    let lab = lab("token");
    let auth = bearer(VIEWER);
    let read = call(
        &lab,
        "GET",
        "/api/v1/infra",
        &[("authorization", &auth)],
        "",
    )
    .await;
    assert_eq!(read.status, StatusCode::OK);
    let who = call(
        &lab,
        "GET",
        "/api/v1/whoami",
        &[("authorization", &auth)],
        "",
    )
    .await;
    assert_eq!(who.json()["name"], "tv");
    assert_eq!(who.json()["role"], "viewer");
    assert_eq!(who.json()["mode"], "token");
    let restart = call(
        &lab,
        "POST",
        "/api/v1/actions/restart",
        &[
            ("authorization", &auth),
            ("content-type", "application/json"),
        ],
        RESTART,
    )
    .await;
    assert_eq!(restart.status, StatusCode::FORBIDDEN);
    assert_eq!(restart.json()["outcome"]["result"], "refused");
    assert!(lab.control.0.lock().unwrap().is_empty());
    let log = lab.audit.recent(10).await.unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].actor, "tv");
    assert!(matches!(log[0].outcome, AuditOutcome::Refused(_)));
}

#[tokio::test]
async fn a_flood_of_restarts_is_turned_away_and_not_recorded() {
    let lab = lab("token");
    let auth = bearer(VIEWER);
    let headers = [
        ("authorization", auth.as_str()),
        ("content-type", "application/json"),
    ];
    let mut statuses = Vec::new();
    for _ in 0..40 {
        let answer = call(&lab, "POST", "/api/v1/actions/restart", &headers, RESTART).await;
        if answer.status == StatusCode::TOO_MANY_REQUESTS {
            assert!(answer.headers.contains_key(header::RETRY_AFTER));
        }
        statuses.push(answer.status);
    }
    let burst = paapeos_app::ActionLimit::default().burst as usize;
    assert!(statuses[..burst]
        .iter()
        .all(|status| *status == StatusCode::FORBIDDEN));
    assert!(statuses[burst..]
        .iter()
        .all(|status| *status == StatusCode::TOO_MANY_REQUESTS));
    // The refusals within the limit and one note of the flood; the rest of
    // the flood leaves no trace.
    assert_eq!(lab.audit.recent(100).await.unwrap().len(), burst + 1);
}

#[tokio::test]
async fn an_operator_restarts_and_the_audit_log_shows_it() {
    let lab = lab("token");
    let auth = bearer(OPERATOR);
    let restart = call(
        &lab,
        "POST",
        "/api/v1/actions/restart",
        &[
            ("authorization", &auth),
            ("content-type", "application/json"),
        ],
        RESTART,
    )
    .await;
    assert_eq!(restart.status, StatusCode::OK, "{}", restart.body);
    assert_eq!(restart.json()["outcome"]["result"], "succeeded");
    assert_eq!(restart.json()["actor"], "phone");
    assert_eq!(
        *lab.control.0.lock().unwrap(),
        vec!["service cluster/web/site"]
    );
    let audit = call(
        &lab,
        "GET",
        "/api/v1/audit?limit=5",
        &[("authorization", &auth)],
        "",
    )
    .await;
    let events = audit.json()["data"].as_array().cloned().unwrap_or_default();
    let results: Vec<&str> = events
        .iter()
        .map(|event| event["outcome"]["result"].as_str().unwrap())
        .collect();
    assert_eq!(results, vec!["succeeded", "requested"], "{}", audit.body);
    let bad = call(
        &lab,
        "POST",
        "/api/v1/actions/restart",
        &[
            ("authorization", &auth),
            ("content-type", "application/json"),
        ],
        r#"{"namespace":"web","kind":"Pod","name":"site"}"#,
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn open_mode_reads_freely_warns_and_still_needs_a_token_to_act() {
    let lab = lab("open");
    assert_eq!(
        call(&lab, "GET", "/api/v1/infra", &[], "").await.status,
        StatusCode::OK
    );
    let page = call(&lab, "GET", "/infra", &[("accept-language", "en")], "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("class=\"banner warn\""));
    assert!(
        !page.body.contains("/actions/restart"),
        "no button without a session"
    );
    let restart = call(
        &lab,
        "POST",
        "/api/v1/actions/restart",
        &[("content-type", "application/json")],
        RESTART,
    )
    .await;
    assert_eq!(restart.status, StatusCode::UNAUTHORIZED);
    assert!(lab.audit.recent(10).await.unwrap().is_empty());
    let who = call(&lab, "GET", "/api/v1/whoami", &[], "").await;
    assert_eq!(who.json()["signed_in"], false);
    assert_eq!(who.json()["mode"], "open");
}

/// How a television tells that the address written on it is a paapeOS, before
/// anybody signed in there (`house::recognised` of `paapeos-tv`).
#[tokio::test]
async fn a_house_that_lets_nobody_in_still_says_it_is_there() {
    let lab = lab("token");
    let alive = call(&lab, "GET", "/healthz", &[], "").await;
    assert_eq!((alive.status, alive.body.as_str()), (StatusCode::OK, "ok"));
    let forgotten = bearer("a-credential-that-was-ended");
    for headers in [&[][..], &[("authorization", forgotten.as_str())][..]] {
        let who = call(&lab, "GET", "/api/v1/whoami", headers, "").await;
        assert_eq!(who.status, StatusCode::UNAUTHORIZED);
        assert!(who.json()["error"].is_string(), "{}", who.body);
    }
}

/// Signs in with a token; returns the `name=value` of the session cookie.
async fn sign_in(lab: &Lab, token: &str) -> String {
    let answer = call(
        lab,
        "POST",
        "/login",
        &[("content-type", "application/x-www-form-urlencoded")],
        &format!("token={token}&next=%2Finfra"),
    )
    .await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER);
    assert_eq!(answer.headers[header::LOCATION], "/infra?sent=1");
    let cookie = answer.headers[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .to_string();
    for attribute in ["HttpOnly", "Secure", "SameSite=Strict", "Path=/"] {
        assert!(cookie.contains(attribute), "{cookie}");
    }
    cookie.split(';').next().unwrap().to_string()
}

fn csrf_in(page: &str) -> String {
    let start = page
        .find("name=\"csrf\" value=\"")
        .expect("a form with a CSRF token")
        + "name=\"csrf\" value=\"".len();
    page[start..start + 64].to_string()
}

#[tokio::test]
async fn a_browser_signs_in_and_restarts_with_its_csrf_token() {
    let lab = lab("token");
    let wrong = call(
        &lab,
        "POST",
        "/login",
        &[("content-type", "application/x-www-form-urlencoded")],
        "token=wrong&next=%2F",
    )
    .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    let cookie = sign_in(&lab, OPERATOR).await;
    let page = call(&lab, "GET", "/infra", &[("cookie", &cookie)], "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("action=\"/actions/restart\""));
    assert!(!page.body.contains("banner warn"));
    let csrf = csrf_in(&page.body);
    let form = "content-type";
    let urlencoded = "application/x-www-form-urlencoded";
    let forged = call(
        &lab,
        "POST",
        "/actions/restart",
        &[("cookie", &cookie), (form, urlencoded)],
        "namespace=web&kind=Deployment&name=site&csrf=forged",
    )
    .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    let cross_site = call(
        &lab,
        "POST",
        "/actions/restart",
        &[
            ("cookie", &cookie),
            (form, urlencoded),
            ("host", "lab.test"),
            ("origin", "https://evil.test"),
        ],
        &format!("namespace=web&kind=Deployment&name=site&csrf={csrf}"),
    )
    .await;
    assert_eq!(cross_site.status, StatusCode::FORBIDDEN);
    assert!(lab.control.0.lock().unwrap().is_empty());
    let done = call(
        &lab,
        "POST",
        "/actions/restart",
        &[("cookie", &cookie), (form, urlencoded)],
        &format!("namespace=web&kind=Deployment&name=site&csrf={csrf}"),
    )
    .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    assert_eq!(lab.control.0.lock().unwrap().len(), 1);
    let api_without_header = call(
        &lab,
        "POST",
        "/api/v1/actions/restart",
        &[("cookie", &cookie), ("content-type", "application/json")],
        RESTART,
    )
    .await;
    assert_eq!(api_without_header.status, StatusCode::FORBIDDEN);
    let signed_out = call(
        &lab,
        "POST",
        "/logout",
        &[("cookie", &cookie), (form, urlencoded)],
        &format!("csrf={csrf}"),
    )
    .await;
    assert_eq!(signed_out.status, StatusCode::SEE_OTHER);
    let after = call(&lab, "GET", "/api/v1/infra", &[("cookie", &cookie)], "").await;
    assert_eq!(after.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_viewer_session_gets_no_restart_button() {
    let lab = lab("token");
    let cookie = sign_in(&lab, VIEWER).await;
    let page = call(&lab, "GET", "/infra", &[("cookie", &cookie)], "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(!page.body.contains("action=\"/actions/restart\""));
    assert!(page.body.contains("action=\"/logout\""));
}

/// `operate` on one service, for a member and for a viewer: the call and
/// the button; `read` for an operator takes both away. The catalogue stays
/// the server's, for viewers and above.
#[tokio::test]
async fn a_rule_of_access_opens_one_services_actions_and_closes_them() {
    const KID: &str = "a-member-token-of-the-test-0123456789";
    let kid = format!(
        "[[tokens]]\nname = \"kid\"\nrole = \"member\"\nsha256 = \"{}\"\n",
        auth::hash_token(KID)
    );
    let button = "action=\"/actions/restart\"";
    for (rules, acts) in [
        // phone (operator), tv (viewer), kid (member).
        ("", [true, false, false]),
        (
            "[services.cluster.people]\nphone = \"read\"\ntv = \"operate\"\nkid = \"operate\"\n",
            [false, true, true],
        ),
        (
            "[services.cluster.people]\nphone = \"operate\"\ntv = \"read\"\nkid = \"read\"\n",
            [true, false, false],
        ),
        (
            "[services.other.people]\ntv = \"operate\"\nkid = \"operate\"\n",
            [true, false, false],
        ),
    ] {
        let lab = lab_with("token", &kid, rules);
        for (token, acts) in [OPERATOR, VIEWER, KID].into_iter().zip(acts) {
            let bearer = bearer(token);
            let headers = [("authorization", bearer.as_str())];
            let before = lab.control.0.lock().unwrap().len();
            let tried = call_restart(&lab, &headers, &restart_call(true)).await;
            assert_eq!(
                tried.status == StatusCode::OK,
                acts,
                "{rules}: {}",
                tried.body
            );
            let ran = call_restart(&lab, &headers, &restart_call(false)).await;
            let status = if acts {
                StatusCode::ACCEPTED
            } else {
                StatusCode::FORBIDDEN
            };
            assert_eq!(ran.status, status, "{rules}: {}", ran.body);
            let restarted = lab.control.0.lock().unwrap().len() - before;
            assert_eq!(restarted, usize::from(acts), "{rules}");

            let cookie = sign_in(&lab, token).await;
            let cookie = [("cookie", cookie.as_str())];
            let infra = call(&lab, "GET", "/infra", &cookie, "").await;
            let listed = call(&lab, "GET", "/api/v1/actions", &headers, "").await;
            if token == KID {
                assert_eq!(infra.status, StatusCode::FORBIDDEN);
                assert_eq!(listed.status, StatusCode::FORBIDDEN);
            } else {
                assert_eq!(infra.status, StatusCode::OK);
                assert_eq!(infra.body.contains(button), acts, "{rules} {token}");
                assert!(listed.body.contains("restart_workload"));
            }
        }
    }
}

async fn mcp_restart(lab: &Lab, headers: &[(&str, &str)]) -> serde_json::Value {
    let body = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"restart_workload","arguments":{RESTART}}}}}"#
    );
    let mut all = vec![("content-type", "application/json")];
    all.extend_from_slice(headers);
    call(lab, "POST", "/mcp", &all, &body).await.json()
}

#[tokio::test]
async fn the_mcp_restart_tool_needs_an_operator_token() {
    let lab = lab("open");
    let anonymous = mcp_restart(&lab, &[]).await;
    assert_eq!(anonymous["result"]["isError"], true);
    let viewer = bearer(VIEWER);
    let refused = mcp_restart(&lab, &[("authorization", &viewer)]).await;
    assert_eq!(refused["result"]["isError"], true);
    assert_eq!(
        refused["result"]["structuredContent"]["outcome"]["result"],
        "refused"
    );
    let operator = bearer(OPERATOR);
    let done = mcp_restart(&lab, &[("authorization", &operator)]).await;
    assert_eq!(done["result"]["isError"], false, "{done}");
    assert_eq!(lab.control.0.lock().unwrap().len(), 1);
    assert_eq!(lab.audit.recent(10).await.unwrap().len(), 3);
}

#[tokio::test]
async fn the_history_of_an_unknown_service_is_not_found() {
    let lab = lab("open");
    let answer = call(&lab, "GET", "/api/v1/history/nothing", &[], "").await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
}

#[test]
fn redirects_after_sign_in_stay_on_the_site() {
    assert_eq!(safe_local_path("/infra?x=1"), "/infra?x=1");
    for outside in [
        "//evil.test",
        "/\\evil.test",
        "https://evil.test",
        "",
        "/a\nb",
    ] {
        assert_eq!(safe_local_path(outside), "/", "{outside:?}");
    }
    assert_eq!(percent_encode("/a b?c=d&e"), "/a%20b%3Fc%3Dd%26e");
}

/// `POST /api/v1/actions/restart_workload` with `headers` and `body`.
async fn call_restart(lab: &Lab, headers: &[(&str, &str)], body: &str) -> Answer {
    let mut all = vec![("content-type", "application/json")];
    all.extend_from_slice(headers);
    call(lab, "POST", "/api/v1/actions/restart_workload", &all, body).await
}

fn restart_call(dry_run: bool) -> String {
    format!(r#"{{"arguments":{RESTART},"dry_run":{dry_run}}}"#)
}

#[tokio::test]
async fn the_catalog_lists_the_actions_and_runs_a_call_once_per_key() {
    let lab = lab("token");
    let viewer = bearer(VIEWER);
    let operator = bearer(OPERATOR);
    let listed = call(
        &lab,
        "GET",
        "/api/v1/actions",
        &[("authorization", &viewer)],
        "",
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK);
    let restart = listed.json()["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["id"] == "restart_workload")
        .cloned()
        .expect("the restart is in the catalog");
    assert_eq!(restart["role"], "operator");
    assert_eq!(restart["dry_run"], true);
    let key = ("idempotency-key", "restart-site-2026-12-17");
    let first = call_restart(
        &lab,
        &[("authorization", &operator), key],
        &restart_call(false),
    )
    .await;
    assert_eq!(first.status, StatusCode::ACCEPTED, "{}", first.body);
    let operation = first.json()["operation"].clone();
    assert_eq!(operation["state"], "running");
    assert_eq!(operation["result"]["outcome"]["result"], "succeeded");
    let again = call_restart(
        &lab,
        &[("authorization", &operator), key],
        &restart_call(false),
    )
    .await;
    assert_eq!(again.status, StatusCode::OK);
    assert_eq!(again.json()["replayed"], true);
    assert_eq!(again.json()["operation"]["id"], operation["id"]);
    assert_eq!(lab.control.0.lock().unwrap().len(), 1, "restarted once");
    // The operation is its caller's.
    let path = format!("/api/v1/operations/{}", operation["id"].as_str().unwrap());
    let read = call(&lab, "GET", &path, &[("authorization", &operator)], "").await;
    assert_eq!(read.status, StatusCode::OK);
    assert_eq!(read.json()["id"], operation["id"]);
    let other = call(&lab, "GET", &path, &[("authorization", &viewer)], "").await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);
    assert_eq!(other.json()["kind"], "not_found");
    let nobody = call(&lab, "GET", &path, &[], "").await;
    assert_eq!(nobody.status, StatusCode::UNAUTHORIZED);
    // The requested event carries the operation's id.
    let events = lab.audit.recent(10).await.unwrap();
    assert!(events
        .iter()
        .any(|event| event.outcome == AuditOutcome::Requested
            && event.operation.as_deref() == operation["id"].as_str()));
}

#[tokio::test]
async fn calling_an_action_is_as_strict_as_its_own_route() {
    let lab = lab("open");
    // Nobody: open reading does not open actions (the access layer says
    // so before the route runs).
    let nobody = call_restart(&lab, &[], &restart_call(false)).await;
    assert_eq!(nobody.status, StatusCode::UNAUTHORIZED);
    // A viewer: refused by the use case, and audited.
    let viewer = bearer(VIEWER);
    let refused = call_restart(&lab, &[("authorization", &viewer)], &restart_call(false)).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let body = refused.json();
    assert_eq!(body["kind"], "forbidden");
    assert_eq!(body["needs"], "role operator");
    assert!(body["hint"].as_str().is_some_and(|hint| !hint.is_empty()));
    assert_eq!(body["error"], body["message"]);
    let audited = lab.audit.recent(10).await.unwrap();
    assert!(audited.iter().any(
        |event| matches!(event.outcome, AuditOutcome::Refused(_)) && event.operation.is_some()
    ));
    // A viewer may not dry run an operator's action either.
    let dry = call_restart(&lab, &[("authorization", &viewer)], &restart_call(true)).await;
    assert_eq!(dry.status, StatusCode::FORBIDDEN);
    // A browser session must send its CSRF token, from this site.
    let cookie = sign_in(&lab, OPERATOR).await;
    let page = call(&lab, "GET", "/infra", &[("cookie", &cookie)], "").await;
    let csrf = csrf_in(&page.body);
    let without = call_restart(&lab, &[("cookie", &cookie)], &restart_call(false)).await;
    assert_eq!(without.status, StatusCode::FORBIDDEN);
    assert_eq!(without.json()["needs"], "X-CSRF-Token");
    let forged = call_restart(
        &lab,
        &[("cookie", &cookie), ("x-csrf-token", "forged")],
        &restart_call(false),
    )
    .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    let cross_site = call_restart(
        &lab,
        &[
            ("cookie", &cookie),
            ("x-csrf-token", &csrf),
            ("host", "lab.test"),
            ("origin", "https://evil.test"),
        ],
        &restart_call(false),
    )
    .await;
    assert_eq!(cross_site.status, StatusCode::FORBIDDEN);
    assert!(lab.control.0.lock().unwrap().is_empty());
    let done = call_restart(
        &lab,
        &[("cookie", &cookie), ("x-csrf-token", &csrf)],
        &restart_call(false),
    )
    .await;
    assert_eq!(done.status, StatusCode::ACCEPTED, "{}", done.body);
    assert_eq!(lab.control.0.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_dry_run_restarts_nothing_and_a_flood_is_told_when_to_come_back() {
    let lab = lab("token");
    let operator = bearer(OPERATOR);
    let dry = call_restart(&lab, &[("authorization", &operator)], &restart_call(true)).await;
    assert_eq!(dry.status, StatusCode::OK, "{}", dry.body);
    assert_eq!(dry.json()["dry_run"], true);
    assert_eq!(dry.json()["plan"]["ready"], 1);
    assert!(lab.control.0.lock().unwrap().is_empty());
    assert!(lab.audit.recent(10).await.unwrap().is_empty());
    let mut last = None;
    for _ in 0..12 {
        last =
            Some(call_restart(&lab, &[("authorization", &operator)], &restart_call(false)).await);
    }
    let last = last.unwrap();
    assert_eq!(last.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(last.json()["kind"], "too_many");
    assert!(last.json()["retry_after"].as_u64().is_some());
    assert!(last.headers.contains_key(header::RETRY_AFTER));
    let unknown = call(
        &lab,
        "POST",
        "/api/v1/actions/format_disk",
        &[("authorization", &operator)],
        "{}",
    )
    .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown.json()["kind"], "unknown_action");
}

async fn mcp_call(
    lab: &Lab,
    token: &str,
    name: &str,
    arguments: serde_json::Value,
) -> serde_json::Value {
    let body = serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": name, "arguments": arguments },
    });
    let authorization = bearer(token);
    call(
        lab,
        "POST",
        "/mcp",
        &[
            ("content-type", "application/json"),
            ("authorization", &authorization),
        ],
        &body.to_string(),
    )
    .await
    .json()
}

#[tokio::test]
async fn the_reason_an_agent_gives_is_in_the_audit_log_with_the_operation() {
    let lab = lab("token");
    let mut arguments: serde_json::Value = serde_json::from_str(RESTART).unwrap();
    arguments["reason"] = "out of\u{1b} memory".into();
    let answer = mcp_call(&lab, OPERATOR, "restart_workload", arguments).await;
    assert_eq!(answer["result"]["isError"], false, "{answer}");
    let operation = answer["result"]["structuredContent"]["operation"]["id"]
        .as_str()
        .unwrap();
    let events = lab.audit.recent(10).await.unwrap();
    assert!(!events.is_empty());
    for event in events {
        assert_eq!(event.via, Some(paapeos_core::model::AuditVia::Mcp));
        assert_eq!(event.reason.as_deref(), Some("out of  memory"));
        assert_eq!(event.operation.as_deref(), Some(operation));
    }
    let mut wrong: serde_json::Value = serde_json::from_str(RESTART).unwrap();
    wrong["reason"] = 7.into();
    let refused = mcp_call(&lab, OPERATOR, "restart_workload", wrong).await;
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
}

#[tokio::test]
async fn an_agent_sends_a_restart_again_with_its_key_and_asks_what_became_of_it() {
    let lab = lab("token");
    let mut arguments: serde_json::Value = serde_json::from_str(RESTART).unwrap();
    arguments["idempotency_key"] = "agent-restart-1".into();
    let first = mcp_call(&lab, OPERATOR, "restart_workload", arguments.clone()).await;
    let result = &first["result"]["structuredContent"];
    assert_eq!(first["result"]["isError"], false, "{first}");
    assert_eq!(result["untrusted"], crate::mcp::UNTRUSTED);
    assert_eq!(
        result["outcome"]["result"], "succeeded",
        "the 0.9 fields stay"
    );
    let id = result["operation"]["id"].as_str().unwrap().to_string();
    // The call timed out on the agent's side: it sends it again.
    let again = mcp_call(&lab, OPERATOR, "restart_workload", arguments).await;
    assert_eq!(again["result"]["structuredContent"]["replayed"], true);
    assert_eq!(
        again["result"]["structuredContent"]["operation"]["id"],
        id.as_str()
    );
    assert_eq!(lab.control.0.lock().unwrap().len(), 1, "restarted once");
    let asked = mcp_call(
        &lab,
        OPERATOR,
        "operations",
        serde_json::json!({ "id": id }),
    )
    .await;
    assert_eq!(asked["result"]["structuredContent"]["id"], id.as_str());
    assert_eq!(
        asked["result"]["structuredContent"]["untrusted"],
        crate::mcp::UNTRUSTED
    );
    let latest = mcp_call(&lab, OPERATOR, "operations", serde_json::json!({})).await;
    assert_eq!(
        latest["result"]["structuredContent"]["operations"][0]["id"],
        id.as_str()
    );
    // Another person does not see it.
    let other = mcp_call(&lab, VIEWER, "operations", serde_json::json!({ "id": id })).await;
    assert_eq!(other["result"]["isError"], true);
    assert_eq!(other["result"]["structuredContent"]["kind"], "not_found");
    // A dry run restarts nothing; arguments that do not fit name what is wrong.
    let mut dry: serde_json::Value = serde_json::from_str(RESTART).unwrap();
    dry["dry_run"] = true.into();
    let tried = mcp_call(&lab, OPERATOR, "restart_workload", dry).await;
    assert_eq!(
        tried["result"]["structuredContent"]["dry_run"], true,
        "{tried}"
    );
    assert_eq!(lab.control.0.lock().unwrap().len(), 1);
    let wrong = mcp_call(
        &lab,
        OPERATOR,
        "restart_workload",
        serde_json::json!({ "namespace": "web" }),
    )
    .await;
    assert_eq!(wrong["result"]["isError"], true);
    let envelope = &wrong["result"]["structuredContent"];
    assert_eq!(envelope["kind"], "invalid");
    assert!(envelope["needs"].is_string());
    assert!(envelope["hint"].is_string());
    assert_eq!(envelope["untrusted"], crate::mcp::UNTRUSTED);
    // The pool is off here: its tools answer which setting turns it on.
    let off = mcp_call(
        &lab,
        OPERATOR,
        "pool_cancel",
        serde_json::json!({ "task": 1 }),
    )
    .await;
    assert_eq!(off["result"]["structuredContent"]["kind"], "disabled");
    assert_eq!(
        off["result"]["structuredContent"]["needs"],
        "[pool] enabled"
    );
    // Reads take a cursor and answer the next one.
    let events = mcp_call(
        &lab,
        VIEWER,
        "events",
        serde_json::json!({ "after": 5, "limit": 10 }),
    )
    .await;
    assert_eq!(events["result"]["isError"], false, "{events}");
    assert!(events["result"]["structuredContent"]["next"].is_u64());
}

#[tokio::test]
async fn a_command_with_a_place_goes_there_while_it_still_runs() {
    use paapeos_core::model::Module;
    use paapeos_core::presentation::ui::{Command, Target};
    let lab = lab("token");
    let restart = Command::call("restart_workload", serde_json::from_str(RESTART).unwrap()).then(
        Target::Module {
            module: Module::Infra,
        },
    );
    let json = serde_json::to_string(&restart).unwrap();
    let cookie = sign_in(&lab, OPERATOR).await;
    let csrf = csrf_in(
        &call(&lab, "GET", "/infra", &[("cookie", &cookie)], "")
            .await
            .body,
    );
    let form = format!("csrf={csrf}&command={}", crate::routes::query_value(&json));
    let urlencoded = ("content-type", "application/x-www-form-urlencoded");
    let went = call(
        &lab,
        "POST",
        "/actions/command",
        &[("cookie", &cookie), urlencoded],
        &form,
    )
    .await;
    assert_eq!(went.status, StatusCode::SEE_OTHER, "{}", went.body);
    assert_eq!(went.headers[header::LOCATION], "/infra?said=running");
    let shown = call(
        &lab,
        "GET",
        "/infra?said=running",
        &[("cookie", &cookie)],
        "",
    )
    .await;
    assert!(
        shown.body.contains("Requested; still in progress."),
        "{}",
        shown.body
    );
    // Said once: the page loads itself again without the word.
    assert!(!shown.body.contains("said=running"), "{}", shown.body);
    let unknown = call(&lab, "GET", "/infra?said=hello", &[("cookie", &cookie)], "").await;
    assert_eq!(unknown.status, StatusCode::OK);
    assert!(!unknown.body.contains("banner said") && !unknown.body.contains("hello"));

    let lab = self::lab("token");
    let answer = call(
        &lab,
        "POST",
        "/api/v1/commands",
        &[
            ("authorization", &bearer(OPERATOR)),
            ("content-type", "application/json"),
        ],
        &serde_json::json!({ "command": restart }).to_string(),
    )
    .await;
    assert_eq!(answer.status, StatusCode::ACCEPTED, "{}", answer.body);
    let answer = answer.json();
    assert_eq!(answer["outcome"], "done");
    assert_eq!(answer["target"]["module"], "infra");
    assert_eq!(
        answer["message"],
        "the cluster accepted the restart: waiting for every replica to be ready"
    );
}
