//! The client against a real paapeOS router with fake providers, served on
//! a loopback port: every typed method must read what the server writes.

use paapeos_app::{Providers, Service};
use paapeos_client::{Client, ClientConfig, ClientError};
use paapeos_core::async_trait;
use paapeos_core::config::{Actions, Config};
use paapeos_core::model::{
    App, AuditOutcome, ClusterNode, Module, Workload, WorkloadKind, WorkloadRef,
};
use paapeos_core::ports::{ClusterProvider, ProviderResult, WorkloadControl};
use paapeos_core::presentation::i18n::{I18n, Lang};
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
            namespace: "web".into(),
            name: "site".into(),
            kind: "Deployment".into(),
            ready: 1,
            desired: 1,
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
        cluster: Some(Arc::new(Cluster)),
        control: Some(Arc::new(Control)),
        ..Providers::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_millis(500))
        .with_actions(Actions {
            restart_namespaces: vec!["web".into()],
        })
        .with_audit(Arc::new(MemoryStore::default()));
    let app = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&settings).unwrap(),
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
    assert!(client.context().await.unwrap().starts_with('#'));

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
    let target = WorkloadRef {
        namespace: "web".into(),
        name: "site".into(),
    };
    let viewer = client(&url, Some(VIEWER));
    let refused = viewer
        .restart(WorkloadKind::Deployment, &target)
        .await
        .unwrap();
    assert_eq!(refused.status, 403);
    assert!(matches!(refused.event.outcome, AuditOutcome::Refused(_)));

    let operator = client(&url, Some(OPERATOR));
    let done = operator
        .restart(WorkloadKind::Deployment, &target)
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
