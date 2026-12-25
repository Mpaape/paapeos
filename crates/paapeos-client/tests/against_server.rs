//! The client against a real paapeOS router with fake providers, served on
//! a loopback port: every typed method must read what the server writes.

use paapeos_app::{Providers, Service};
use paapeos_client::{Client, ClientConfig, ClientError, DevicePoll};
use paapeos_core::async_trait;
use paapeos_core::config::{Actions, Config};
use paapeos_core::model::{
    App, AuditOutcome, ClusterNode, Module, Workload, WorkloadKind, WorkloadRef, WorkloadVerb,
};
use paapeos_core::ports::{ClusterProvider, ProviderResult, Sourced, WorkloadControl};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::session::{DeviceAuthorization, DeviceRefusal, SessionKind};
use paapeos_core::Section;
use paapeos_store::MemoryStore;
use paapeos_web::auth::{hash_token, Auth, AuthSettings};
use paapeos_web::{router, AppState, ServerSettings};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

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
            scope: "web".into(),
            name: "site".into(),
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

struct Control;

#[async_trait]
impl WorkloadControl for Control {
    async fn restart(&self, _: WorkloadKind, _: &WorkloadRef) -> ProviderResult<()> {
        Ok(())
    }
}

/// Serves a lab in token mode on a loopback port and returns its address.
async fn serve() -> String {
    let raw = format!(
        "mode = \"token\"\n\
         [[tokens]]\nname = \"laptop\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n",
        hash_token(OPERATOR),
        hash_token(VIEWER)
    );
    let settings: AuthSettings = toml::from_str(&raw).unwrap();
    let providers = Providers {
        cluster: vec![Sourced::new("cluster", Arc::new(Cluster))],
        control: vec![Sourced::new("cluster", Arc::new(Control))],
        ..Providers::default()
    };
    let store = Arc::new(MemoryStore::default());
    let service = Service::new(providers, Vec::new(), Duration::from_millis(500))
        .with_actions(Actions {
            restart_namespaces: vec!["web".into()],
            ..Actions::default()
        })
        .with_audit(store.clone());
    let app = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&settings)
            .unwrap()
            .with_sessions(store.clone(), store, true),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}")
}

fn client(url: &str, token: Option<&str>) -> Client {
    let mut config = ClientConfig::new(url)
        .unwrap()
        .system_proxy(false)
        .with_timeout(Duration::from_secs(5))
        .with_lang(Lang::Pt);
    if let Some(token) = token {
        config = config.with_token(token);
    }
    Client::new(config).unwrap()
}

#[tokio::test]
async fn every_typed_read_decodes_what_the_server_sends() {
    let url = serve().await;
    let client = client(&url, Some(VIEWER));

    assert_eq!(client.health().await.unwrap(), "ok");
    assert_eq!(client.version().await.unwrap().version, "test");
    // The real server is compatible with its own client, offers what the
    // contract lists, and serves its schema and reference.
    let server = client.compatibility().await.unwrap();
    assert!(server.has("schema") && server.has("docs"));
    assert!(client.schema().await.unwrap()["$defs"]["Screen"].is_object());
    assert!(client
        .doc("compatibility")
        .await
        .unwrap()
        .starts_with("# Compatibility"));
    assert!(matches!(
        client.doc("no-such-page").await,
        Err(ClientError::NotFound(_))
    ));
    let me = client.whoami().await.unwrap();
    assert_eq!(
        (me.name.as_deref(), me.role.as_deref()),
        (Some("tv"), Some("viewer"))
    );

    let routes = client.routes().await.unwrap();
    assert!(routes.iter().any(|route| route.path == "/api/v1/whoami"));

    client.overview().await.unwrap();
    client.apps().await.unwrap();
    client.media().await.unwrap();
    client.code().await.unwrap();
    client.agents().await.unwrap();
    let infra = client.infra().await.unwrap();
    match infra.workloads {
        Section::Ready(workloads) => assert_eq!(workloads[0].name, "site"),
        other => panic!("workloads: {other:?}"),
    }
    client.storage().await.unwrap();
    client.network().await.unwrap();
    client.monitoring().await.unwrap();
    client.machine_learning().await.unwrap();
    client.vault().await.unwrap();
    client.services().await.unwrap();
    client.inventory().await.unwrap();
    client.adapters().await.unwrap();
    client.audit(10).await.unwrap();
    assert!(client.context(false).await.unwrap().starts_with('#'));
    let full = client.context(true).await.unwrap();
    assert!(full.contains("## Routes"), "{full}");

    for module in Module::ALL {
        let screen = client.screen(module).await.unwrap();
        assert_eq!(screen.module, module);
    }
    assert!(client.get_json("api/v1/apps").await.unwrap().is_object());
}

#[tokio::test]
async fn errors_are_typed() {
    let url = serve().await;
    let anonymous = client(&url, None);
    assert!(matches!(
        anonymous.overview().await,
        Err(ClientError::Unauthorized(_))
    ));
    let wrong = client(&url, Some("paapeos_wrong-token-0000000000000000"));
    assert!(matches!(
        wrong.version().await,
        Err(ClientError::Unauthorized(_))
    ));
    let viewer = client(&url, Some(VIEWER));
    assert!(matches!(
        viewer.history("nothing", 5).await,
        Err(ClientError::NotFound(_))
    ));
    let nowhere = client("http://127.0.0.1:9", None);
    assert_eq!(nowhere.health().await.unwrap_err().kind(), "unreachable");
}

#[tokio::test]
async fn a_restart_comes_back_as_its_audit_event() {
    let url = serve().await;
    let target = WorkloadRef::new("cluster", "web", "site");
    let viewer = client(&url, Some(VIEWER));
    let refused = viewer
        .restart(WorkloadKind::Service, &target)
        .await
        .unwrap();
    assert_eq!(refused.status, 403);
    assert!(matches!(refused.event.outcome, AuditOutcome::Refused(_)));

    let operator = client(&url, Some(OPERATOR));
    let done = operator
        .restart(WorkloadKind::Service, &target)
        .await
        .unwrap();
    assert_eq!(done.status, 200);
    assert_eq!(done.event.outcome, AuditOutcome::Succeeded);

    match operator.audit(10).await.unwrap() {
        Section::Ready(events) => assert!(events.len() >= 2),
        other => panic!("audit: {other:?}"),
    }
}

#[tokio::test]
async fn mcp_tools_are_listed_and_called() {
    let url = serve().await;
    let operator = client(&url, Some(OPERATOR));
    let tools = operator.tools().await.unwrap();
    let restart = tools
        .iter()
        .find(|tool| tool.name == "restart_workload")
        .unwrap();
    assert!(restart.is_destructive());
    assert!(!tools
        .iter()
        .find(|t| t.name == "infra")
        .unwrap()
        .is_destructive());

    let infra = operator.call_tool("infra", json!({})).await.unwrap();
    assert!(!infra.is_error);
    assert!(infra.structured.unwrap()["workloads"].is_object());

    let unknown = operator.call_tool("nope", json!({})).await.unwrap_err();
    assert!(matches!(unknown, ClientError::Mcp { code: -32602, .. }));

    let restarted = operator
        .call_tool(
            "restart_workload",
            json!({"namespace": "web", "kind": "Deployment", "name": "site"}),
        )
        .await
        .unwrap();
    assert!(!restarted.is_error, "{}", restarted.text);
}

#[tokio::test]
async fn a_screen_comes_in_the_asked_language() {
    let url = serve().await;
    let viewer = client(&url, Some(VIEWER));
    let screen = viewer.screen(Module::Overview).await.unwrap();
    let english = Client::new(
        ClientConfig::new(&url)
            .unwrap()
            .system_proxy(false)
            .with_token(VIEWER)
            .with_lang(Lang::En),
    )
    .unwrap()
    .screen(Module::Overview)
    .await
    .unwrap();
    assert_ne!(screen.title, english.title);
}

/// Approves `asked` from a browser signed in with `token`, as the approval
/// page's form does, with the verification code the device shows; returns the
/// HTTP status of the decision.
async fn approve_in_a_browser(
    url: &str,
    token: &str,
    asked: &DeviceAuthorization,
    role: &str,
) -> u16 {
    let user_code = asked.user_code.as_str();
    let shown = asked.verification().expect("the code to compare");
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .unwrap();
    let signed_in = http
        .post(format!("{url}/login"))
        .header(
            "user-agent",
            "Mozilla/5.0 (Android 14; Mobile) Firefox/133.0",
        )
        .form(&[("token", token), ("next", "/"), ("remember", "on")])
        .send()
        .await
        .unwrap();
    let cookie = signed_in.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let page = http
        .get(format!("{url}/device?code={user_code}"))
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let marker = "name=\"csrf\" value=\"";
    let start = page.find(marker).expect("the approval form") + marker.len();
    let csrf = &page[start..start + 64];
    http.post(format!("{url}/device"))
        .header("cookie", &cookie)
        .form(&[
            ("code", user_code),
            ("role", role),
            ("typed", &shown),
            ("decision", "approve"),
            ("csrf", csrf),
        ])
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test]
async fn a_device_signs_in_when_another_approves_it_and_is_revoked() {
    let url = serve().await;
    let anonymous = client(&url, None);
    let asked = anonymous.device_code("laptop").await.unwrap();
    assert_eq!(asked.interval, 5);
    assert!(asked.verification_uri.ends_with("/device"));
    assert!(asked
        .qr_svg
        .as_deref()
        .unwrap_or_default()
        .starts_with("<svg"));
    let first = anonymous.device_token(&asked.device_code).await.unwrap();
    assert_eq!(first.refusal(), Some(DeviceRefusal::AuthorizationPending));
    assert!(first.refusal().unwrap().keep_polling());
    let forged = anonymous.device_token("nothing").await.unwrap();
    assert_eq!(forged.refusal(), Some(DeviceRefusal::InvalidGrant));

    assert_eq!(
        approve_in_a_browser(&url, VIEWER, &asked, "viewer").await,
        200
    );
    let DevicePoll::Approved(credential) =
        anonymous.device_token(&asked.device_code).await.unwrap()
    else {
        panic!("approved");
    };
    // An actor of its own, under its approver (ADR 22).
    assert!(
        credential.name.starts_with("tv/program-"),
        "{}",
        credential.name
    );
    assert!(!format!("{credential:?}").contains(&credential.access_token));

    let device = client(&url, Some(&credential.access_token));
    let me = device.whoami().await.unwrap();
    assert_eq!(me.name.as_deref(), Some(credential.name.as_str()));
    assert_eq!(me.role.as_deref(), Some("viewer"));
    let list = device.sessions().await.unwrap();
    assert!(list.persistent);
    let Section::Ready(sessions) = list.sessions else {
        panic!("sessions");
    };
    let mine = sessions.iter().find(|session| session.current).unwrap();
    assert_eq!(mine.kind, SessionKind::Device);
    assert_eq!(mine.id, credential.session);

    // An operator revokes it; the credential stops working.
    let operator = client(&url, Some(OPERATOR));
    let event = operator.revoke_session(&credential.session).await.unwrap();
    assert_eq!(event.outcome, AuditOutcome::Succeeded);
    assert!(matches!(
        device.whoami().await,
        Err(ClientError::Unauthorized(_))
    ));
    assert!(matches!(
        operator.revoke_session(&credential.session).await,
        Err(ClientError::NotFound(_))
    ));
}

#[tokio::test]
async fn the_action_catalog_runs_once_per_key_and_refuses_with_its_envelope() {
    use paapeos_client::Called;
    use paapeos_core::api::actions::{CallRequest, ErrorKind, OperationState};
    let url = serve().await;
    let operator = client(&url, Some(OPERATOR));
    let catalog = operator.actions().await.unwrap();
    assert!(catalog
        .actions
        .iter()
        .any(|spec| spec.id == "restart_workload" && spec.dry_run));
    let request = CallRequest {
        arguments: json!({ "namespace": "web", "kind": "Deployment", "name": "site" })
            .as_object()
            .cloned()
            .unwrap(),
        dry_run: false,
    };
    let Called::Ran(first) = operator
        .call_action("restart_workload", &request, Some("site-1"))
        .await
        .unwrap()
    else {
        panic!("not a run")
    };
    assert_eq!(first.operation.state, OperationState::Running);
    let Called::Ran(again) = operator
        .call_action("restart_workload", &request, Some("site-1"))
        .await
        .unwrap()
    else {
        panic!("not a run")
    };
    assert!(again.replayed);
    let read = operator.operation(&first.operation.id.0).await.unwrap();
    assert_eq!(read.id, first.operation.id);
    let dry = CallRequest {
        dry_run: true,
        ..request.clone()
    };
    assert!(matches!(
        operator
            .call_action("restart_workload", &dry, None)
            .await
            .unwrap(),
        Called::DryRun(_)
    ));
    let viewer = client(&url, Some(VIEWER));
    let refused = viewer
        .call_action("restart_workload", &request, None)
        .await
        .unwrap_err();
    let envelope = refused.envelope().expect("the error envelope");
    assert_eq!(envelope.kind, ErrorKind::Forbidden);
    assert_eq!(envelope.needs.as_deref(), Some("role operator"));
    let missing = viewer.operation("op-0000000000000000").await.unwrap_err();
    assert_eq!(missing.envelope().unwrap().kind, ErrorKind::NotFound);
}
