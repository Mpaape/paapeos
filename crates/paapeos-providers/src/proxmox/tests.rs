//! The adapter against a fake API that serves the fixtures and records what
//! was asked, and with which `Authorization`.

use super::*;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const RESOURCES: &str = include_str!("../../tests/fixtures/proxmox/resources.json");
const STATUS: &str = include_str!("../../tests/fixtures/proxmox/status.json");
const TASKS: &str = include_str!("../../tests/fixtures/proxmox/tasks.json");
const TOKEN: &str = "audit@pve!paapeos=00000000-1111-2222-3333-444444444444";

/// Each request as `METHOD path?query authorization`.
type Asked = Arc<Mutex<Vec<String>>>;

#[derive(Clone)]
struct Fake {
    asked: Asked,
    resources: &'static str,
}

fn fixture(body: &str) -> Value {
    serde_json::from_str(body).unwrap()
}

async fn api(State(fake): State<Fake>, method: Method, uri: Uri, headers: HeaderMap) -> Response {
    let authorization = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    fake.asked
        .lock()
        .unwrap()
        .push(format!("{method} {uri} {authorization}"));
    let path = uri.path().trim_start_matches("/api2/json");
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    match segments.as_slice() {
        ["cluster", "resources"] => axum::Json(fixture(fake.resources)).into_response(),
        ["version"] => {
            axum::Json(json!({"data": {"version": "9.2.2", "release": "9.2"}})).into_response()
        }
        ["nodes", "pve1", _, _, "status", "current"] => axum::Json(fixture(STATUS)).into_response(),
        ["nodes", "pve1", "tasks"] => axum::Json(fixture(TASKS)).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// A token file of one test, removed with it.
struct TokenFile(PathBuf);

impl TokenFile {
    fn new() -> TokenFile {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "paapeos-proxmox-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&path, format!("{TOKEN}\n")).unwrap();
        TokenFile(path)
    }
}

impl Drop for TokenFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The adapter for a server that lists `resources`, and its token file.
async fn serve_with(resources: &'static str) -> (Proxmox, Asked, TokenFile) {
    let asked: Asked = Arc::default();
    let app = axum::Router::new().fallback(api).with_state(Fake {
        asked: asked.clone(),
        resources,
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let token = TokenFile::new();
    let proxmox = Proxmox::from_settings(
        &format!("http://{address}/"),
        token.0.clone(),
        None,
        &HttpSettings::default(),
    )
    .unwrap();
    (proxmox, asked, token)
}

async fn serve() -> (Proxmox, Asked, TokenFile) {
    serve_with(RESOURCES).await
}

#[tokio::test]
async fn guests_are_workloads_of_their_node_and_every_call_carries_the_token() {
    let (proxmox, asked, _token) = serve().await;
    let workloads = proxmox.workloads().await.unwrap();
    let rows: Vec<String> = workloads
        .iter()
        .map(|w| {
            format!(
                "{}/{} {} {}/{}",
                w.scope, w.name, w.kind, w.ready, w.desired
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            "pve1/101 virtual_machine 0/0", // one of two guests named "twin"
            "pve1/102 unit 1/1",            // the other
            "pve1/103 virtual_machine 0/1", // a space in its name; paused
            "pve1/dns unit 0/0",
            "pve1/files virtual_machine 0/1", // high availability wants it
            "pve1/web virtual_machine 1/1",
            "pve2/proxy unit 0/1", // its node is offline
        ],
        "and the template is left out"
    );
    assert!(workloads
        .iter()
        .all(|w| w.verbs == [WorkloadVerb::Diagnose]));
    let nodes = proxmox.nodes().await.unwrap();
    let nodes: Vec<(&str, bool, &str)> = nodes
        .iter()
        .map(|n| (n.name.as_str(), n.ready, n.version.as_str()))
        .collect();
    assert_eq!(nodes, [("pve1", true, "9.2.2"), ("pve2", false, "")]);
    let asked = asked.lock().unwrap();
    let header = format!(" PVEAPIToken={TOKEN}");
    assert!(!asked.is_empty());
    assert!(
        asked
            .iter()
            .all(|line| line.starts_with("GET /api2/json/") && line.ends_with(&header)),
        "{asked:?}"
    );
}

#[tokio::test]
async fn nodes_are_machines_and_an_offline_one_has_no_numbers() {
    let (proxmox, _, _token) = serve().await;
    let machines = proxmox.machines().await.unwrap();
    assert_eq!(machines.len(), 2);
    let up = &machines[0];
    assert_eq!((up.name.as_str(), up.up), ("pve1", true));
    assert_eq!(up.cpu_percent, Some(25.0));
    assert_eq!(up.memory_percent, Some(25.0));
    assert_eq!(up.memory_total_bytes, Some(34_359_738_368));
    assert_eq!(up.root_size_bytes, Some(107_374_182_400));
    assert_eq!(up.root_avail_bytes, Some(96_636_764_160));
    let down = &machines[1];
    assert!(!down.up);
    assert_eq!(
        (
            down.cpu_percent,
            down.memory_total_bytes,
            down.root_size_bytes
        ),
        (None, None, None)
    );
    assert!(matches!(
        proxmox.filesystems().await,
        Err(ProviderError::Unsupported(_))
    ));
}

#[tokio::test]
async fn a_guest_that_failed_to_start_says_so_with_its_tasks() {
    let (proxmox, asked, _token) = serve().await;
    let diagnosis = proxmox
        .diagnose(&WorkloadRef::new("lab", "pve1", "files"))
        .await
        .unwrap();
    assert_eq!(diagnosis.kind, WorkloadKind::VirtualMachine);
    assert_eq!(diagnosis.verbs, [WorkloadVerb::Diagnose]);
    let instance = &diagnosis.instances[0];
    assert_eq!(instance.phase, Phase::Failed);
    assert_eq!(instance.machine.as_deref(), Some("pve1"));
    assert_eq!(instance.reason, Some(Reason::Other));
    assert_eq!(
        instance.detail.as_deref(),
        Some("start failed: QEMU exited with code 1")
    );
    assert_eq!(instance.started_at, None);
    let events: Vec<(&str, bool)> = diagnosis
        .events
        .iter()
        .map(|e| (e.reason.as_str(), e.warning))
        .collect();
    assert_eq!(
        events,
        [("vzdump", false), ("qmstart", true), ("qmshutdown", false)],
        "newest first"
    );
    assert_eq!(diagnosis.events[0].message, "vzdump: running");
    let asked = asked.lock().unwrap();
    assert!(asked
        .iter()
        .any(|line| line.contains("/nodes/pve1/qemu/104/status/current ")));
    assert!(asked
        .iter()
        .any(|line| line.contains("/nodes/pve1/tasks?vmid=104&limit=50&source=all ")));
}

#[tokio::test]
async fn a_guest_outside_its_node_is_refused_and_an_offline_node_is_not_asked() {
    let (proxmox, asked, _token) = serve().await;
    for (scope, name) in [("pve2", "web"), ("pve1", "base"), ("pve1", "900")] {
        let refused = proxmox
            .diagnose(&WorkloadRef::new("lab", scope, name))
            .await;
        assert!(
            matches!(refused, Err(ProviderError::NotFound(_))),
            "{scope}/{name}"
        );
    }
    let before = asked.lock().unwrap().len();
    for bad in ["../version", "a b", "a%2Fb"] {
        let refused = proxmox
            .diagnose(&WorkloadRef::new("lab", "pve1", bad))
            .await;
        assert!(matches!(refused, Err(ProviderError::Invalid(_))), "{bad}");
    }
    assert_eq!(asked.lock().unwrap().len(), before, "nothing was sent");
    let diagnosis = proxmox
        .diagnose(&WorkloadRef::new("lab", "pve2", "proxy"))
        .await
        .unwrap();
    assert_eq!(diagnosis.instances[0].phase, Phase::Unknown);
    assert_eq!(
        diagnosis.instances[0].detail.as_deref(),
        Some("node offline")
    );
    assert!(
        asked
            .lock()
            .unwrap()
            .iter()
            .all(|line| !line.contains("/nodes/")),
        "no call about a guest was made"
    );
    let logs = proxmox
        .logs(
            &WorkloadRef::new("lab", "pve1", "web"),
            LogLimits::tail(None),
        )
        .await;
    assert!(matches!(logs, Err(ProviderError::Unsupported(_))));
}

#[tokio::test]
async fn an_answer_without_a_node_names_the_role_and_is_never_an_empty_lab() {
    for body in [
        r#"{"data": []}"#,
        r#"{"data": [{"type": "qemu", "vmid": 1, "node": "pve1"}]}"#,
    ] {
        let (proxmox, _, _token) = serve_with(body).await;
        for error in [
            proxmox.nodes().await.unwrap_err(),
            proxmox.workloads().await.unwrap_err(),
            proxmox.machines().await.unwrap_err(),
        ] {
            assert!(
                matches!(&error, ProviderError::Unauthorized(m) if m.contains("PVEAuditor")),
                "{error}"
            );
        }
    }
    let (proxmox, _, _token) = serve_with(r#"{"errors": "?"}"#).await;
    assert!(matches!(
        proxmox.workloads().await,
        Err(ProviderError::Invalid(_))
    ));
}

#[test]
fn a_running_guest_says_since_when_and_a_paused_one_that_it_is() {
    let resources = parse_resources(&fixture(RESOURCES)["data"]).unwrap();
    let web = resources.guests.iter().find(|g| g.name == "web").unwrap();
    let running = instance(
        web,
        &json!({"status": "running", "qmpstatus": "running", "uptime": "60", "lock": "backup"}),
        &[],
        1_797_440_460,
    );
    assert!(running.ready);
    assert_eq!(running.phase, Phase::Running);
    assert_eq!(running.detail.as_deref(), Some("lock: backup"));
    assert_eq!(running.started_at, Some(time::rfc3339(1_797_440_400)));
    let paused = instance(
        web,
        &json!({"status": "running", "qmpstatus": "paused", "uptime": 60}),
        &[],
        1_797_440_460,
    );
    assert!(!paused.ready);
    assert_eq!(paused.phase, Phase::Stopped);
    assert_eq!(paused.detail.as_deref(), Some("paused"));
}

#[test]
fn a_start_that_runs_now_has_not_failed() {
    let resources = parse_resources(&fixture(RESOURCES)["data"]).unwrap();
    let files = resources.guests.iter().find(|g| g.name == "files").unwrap();
    let tasks = [
        json!({"type": "qmstart", "starttime": 1_797_440_400, "endtime": 1_797_440_405,
               "status": "start failed: QEMU exited with code 1"}),
        json!({"type": "qmstart", "starttime": 1_797_440_500, "status": "RUNNING"}),
    ];
    let starting = instance(files, &json!({"status": "stopped"}), &tasks, 1_797_440_501);
    assert_ne!(starting.phase, Phase::Failed);
    assert_ne!(starting.detail.as_deref(), Some("RUNNING"));
    let events = events(&tasks, "files");
    assert_eq!(
        (events[0].message.as_str(), events[0].warning),
        ("qmstart: running", false)
    );
}
