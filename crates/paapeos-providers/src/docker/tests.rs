//! The adapter against a fake Engine API that serves two containers and
//! records what was asked.

use super::*;
use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::sync::{Arc, Mutex};

type Asked = Arc<Mutex<Vec<String>>>;

fn containers() -> Value {
    json!([
        {"Names": ["/shop-web-1"], "State": "running", "Status": "Up 2 hours (unhealthy)",
         "Labels": {"com.docker.compose.project": "shop"}},
        {"Names": ["/backup"], "State": "exited", "Status": "Exited (0) 3 hours ago", "Labels": {}},
        {"Names": ["/worker"], "State": "restarting", "Status": "Restarting (137) 5 seconds ago", "Labels": {}}
    ])
}

fn inspect(name: &str) -> Option<Value> {
    match name {
        "worker" => Some(json!({
            "Id": "abc123", "Name": "/worker", "RestartCount": 6,
            "Config": {"Labels": {}},
            "State": {"Status": "restarting", "ExitCode": 137, "OOMKilled": true, "Error": "",
                      "StartedAt": "2026-12-14T17:59:00Z", "FinishedAt": "2026-12-14T17:59:55Z"}
        })),
        "shop-web-1" => Some(json!({
            "Id": "def456", "Name": "/shop-web-1", "RestartCount": 0,
            "Config": {"Labels": {"com.docker.compose.project": "shop"}},
            "State": {"Status": "running", "ExitCode": 0, "OOMKilled": false, "Error": "",
                      "StartedAt": "2026-12-14T16:00:00Z", "FinishedAt": "0001-01-01T00:00:00Z",
                      "Health": {"Status": "unhealthy", "Log": [{"Output": "curl: (7) Failed to connect"}]}}
        })),
        _ => None,
    }
}

/// A multiplexed log: a frame on stdout, a frame on stderr.
fn framed_log() -> Vec<u8> {
    let mut body = Vec::new();
    for (stream, line) in [
        (1u8, "starting\n"),
        (2u8, "fatal: API_TOKEN=s3cr3t-value\n"),
    ] {
        body.extend_from_slice(&[stream, 0, 0, 0]);
        body.extend_from_slice(&u32::try_from(line.len()).unwrap().to_be_bytes());
        body.extend_from_slice(line.as_bytes());
    }
    body
}

async fn engine(State(asked): State<Asked>, uri: Uri) -> Response {
    asked.lock().unwrap().push(uri.to_string());
    let path = uri.path();
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    match segments.as_slice() {
        ["info"] => axum::Json(json!({"Name": "engine-1", "ServerVersion": "27.3.1"})).into_response(),
        ["containers", "json"] => axum::Json(containers()).into_response(),
        ["containers", name, "json"] => match inspect(name) {
            Some(body) => axum::Json(body).into_response(),
            None => (StatusCode::NOT_FOUND, "no such container").into_response(),
        },
        ["containers", _, "logs"] => framed_log().into_response(),
        ["events"] => concat!(
            "{\"Action\":\"die\",\"time\":1797440395,\"Actor\":{\"Attributes\":{\"exitCode\":\"137\"}}}\n",
            "{\"Action\":\"oom\",\"time\":1797440394,\"Actor\":{\"Attributes\":{}}}\n",
            "{\"Action\":\"start\",\"time\":1797440340,\"Actor\":{\"Attributes\":{}}}\n"
        )
        .into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn serve() -> (Docker, Asked) {
    let asked: Asked = Arc::default();
    let app = axum::Router::new()
        .fallback(engine)
        .with_state(asked.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let docker =
        Docker::from_settings(&format!("http://{address}"), None, &HttpSettings::default())
            .unwrap();
    (docker, asked)
}

#[tokio::test]
async fn containers_are_units_in_their_projects_and_only_read() {
    let (docker, asked) = serve().await;
    let workloads = docker.workloads().await.unwrap();
    let names: Vec<String> = workloads
        .iter()
        .map(|w| format!("{}/{}", w.scope, w.name))
        .collect();
    assert_eq!(names, ["_/backup", "_/worker", "shop/shop-web-1"]);
    assert!(workloads.iter().all(|w| w.kind == WorkloadKind::Unit));
    assert!(workloads.iter().all(|w| !w.can(WorkloadVerb::Restart)));
    let backup = &workloads[0];
    assert_eq!(
        (backup.ready, backup.desired),
        (0, 0),
        "a clean exit is wanted by no one"
    );
    let web = &workloads[2];
    assert_eq!((web.ready, web.desired), (0, 1), "unhealthy is not ready");
    let nodes = docker.nodes().await.unwrap();
    assert_eq!(nodes[0].version, "27.3.1");
    assert!(asked
        .lock()
        .unwrap()
        .iter()
        .all(|uri| !uri.contains("/start") && !uri.contains("/stop") && !uri.contains("/restart")));
}

#[tokio::test]
async fn a_container_killed_for_memory_is_diagnosed_with_its_events() {
    let (docker, _) = serve().await;
    let diagnosis = docker
        .diagnose(&WorkloadRef::new("engine", NO_PROJECT, "worker"))
        .await
        .unwrap();
    let instance = &diagnosis.instances[0];
    assert_eq!(instance.reason, Some(Reason::OutOfMemory));
    assert_eq!(instance.restarts, 6);
    assert_eq!(instance.phase, Phase::Running);
    assert_eq!(
        instance.last_termination.as_ref().unwrap().exit_code,
        Some(137)
    );
    assert_eq!(diagnosis.events[0].reason, "die");
    assert!(diagnosis.events[0].warning);
    assert_eq!(diagnosis.events[0].message, "die (exit 137)");
    assert_eq!(diagnosis.reason(), Some(Reason::OutOfMemory));
    let web = docker
        .diagnose(&WorkloadRef::new("engine", "shop", "shop-web-1"))
        .await
        .unwrap();
    assert!(!web.instances[0].ready);
    assert_eq!(
        web.instances[0].detail.as_deref(),
        Some("curl: (7) Failed to connect")
    );
}

#[tokio::test]
async fn the_scope_must_match_and_names_are_checked_before_any_request() {
    let (docker, asked) = serve().await;
    let elsewhere = docker
        .diagnose(&WorkloadRef::new("engine", "shop", "worker"))
        .await;
    assert!(matches!(elsewhere, Err(ProviderError::NotFound(_))));
    let before = asked.lock().unwrap().len();
    for bad in ["../info", "_x", "a b", "a%2Fb"] {
        let refused = docker.diagnose(&WorkloadRef::new("engine", "_", bad)).await;
        assert!(matches!(refused, Err(ProviderError::Invalid(_))), "{bad}");
    }
    assert_eq!(asked.lock().unwrap().len(), before, "nothing was sent");
}

#[tokio::test]
async fn logs_are_demultiplexed_and_asked_within_the_limits() {
    let (docker, asked) = serve().await;
    let logs = docker
        .logs(
            &WorkloadRef::new("engine", NO_PROJECT, "worker"),
            LogLimits::tail(Some(20)),
        )
        .await
        .unwrap();
    assert_eq!(
        logs[0].lines,
        ["starting", "fatal: API_TOKEN=s3cr3t-value"],
        "the adapter gives lines as they are; the use case redacts"
    );
    let asked = asked.lock().unwrap();
    let request = asked.iter().find(|uri| uri.contains("/logs")).unwrap();
    assert!(request.contains("tail=20"), "{request}");
    assert!(request.contains("since="), "{request}");
}

#[test]
fn a_terminal_log_is_read_as_text() {
    assert_eq!(log_lines(b"one\ntwo\n"), ["one", "two"]);
    assert!(container_name("web_1.a-b") && !container_name("-x") && !container_name(""));
}
