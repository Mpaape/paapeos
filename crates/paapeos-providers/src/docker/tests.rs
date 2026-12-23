//! The adapter against a fake Engine API that serves two containers and
//! records what was asked.

use super::*;
use axum::extract::State;
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::sync::{Arc, Mutex};

pub(crate) type Asked = Arc<Mutex<Vec<String>>>;

fn containers() -> Value {
    json!([
        {"Id": "def456", "Names": ["/shop-web-1"], "State": "running", "Status": "Up 2 hours (unhealthy)",
         "Labels": {"com.docker.compose.project": "shop", "com.docker.compose.service": "web", "com.docker.compose.oneoff": "False"}},
        {"Id": "aaa111", "Names": ["/shop-db-1"], "State": "running", "Status": "Up 2 hours (healthy)",
         "Labels": {"com.docker.compose.project": "shop", "com.docker.compose.service": "db", "com.docker.compose.oneoff": "False"}},
        {"Id": "bbb222", "Names": ["/shop-web-run-1"], "State": "running", "Status": "Up 1 minute",
         "Labels": {"com.docker.compose.project": "shop", "com.docker.compose.service": "web", "com.docker.compose.oneoff": "True"}},
        {"Id": "ccc333", "Names": ["/backup"], "State": "exited", "Status": "Exited (0) 3 hours ago", "Labels": {}},
        {"Id": "abc123", "Names": ["/worker"], "State": "restarting", "Status": "Restarting (137) 5 seconds ago", "Labels": {}}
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
        "shop-db-1" | "aaa111" => Some(json!({
            "Id": "aaa111", "Name": "/shop-db-1", "RestartCount": 1, "Image": format!("sha256:{}", "b".repeat(64)),
            "Config": {"Image": "postgres:16.1", "Labels": {"com.docker.compose.project": "shop", "com.docker.compose.service": "db"}},
            "Mounts": [{"Type": "volume", "Name": "shop_data", "Destination": "/var/lib/postgresql/data", "RW": true}],
            "State": {"Status": "running", "ExitCode": 0, "OOMKilled": false, "Error": "",
                      "StartedAt": "2026-12-14T16:00:00Z", "FinishedAt": "0001-01-01T00:00:00Z",
                      "Health": {"Status": "healthy", "Log": []}}
        })),
        "shop-web-1" | "def456" => Some(json!({
            "Id": "def456", "Name": "/shop-web-1", "RestartCount": 0, "Image": format!("sha256:{}", "a".repeat(64)),
            "Config": {"Image": "registry.example.org/lab/site:1.0.0", "Labels": {"com.docker.compose.project": "shop", "com.docker.compose.service": "web"}},
            "Mounts": [{"Type": "bind", "Source": "/srv/shop/site.conf", "Destination": "/etc/site.conf", "RW": false}],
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

/// The events the filter asks for, as Docker Engine 29.10.2 answers: one
/// JSON object a line, the health checks' own commands among them. A name
/// in the filter also matches what follows its colon.
fn events(query: &str) -> String {
    let filters: Value = url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == "filters")
        .map(|(_, value)| serde_json::from_str(&value).unwrap())
        .unwrap();
    [
        json!({"Type": "container", "Action": "start", "time": 1_797_440_340, "Actor": {"ID": "abc123", "Attributes": {"name": "worker"}}}),
        json!({"Type": "container", "Action": "health_status: unhealthy", "time": 1_797_440_390, "Actor": {"ID": "abc123", "Attributes": {"name": "worker"}}}),
        json!({"Type": "container", "Action": "oom", "time": 1_797_440_394, "Actor": {"ID": "abc123", "Attributes": {"name": "worker"}}}),
        json!({"Type": "container", "Action": "die", "time": 1_797_440_395, "Actor": {"ID": "abc123", "Attributes": {"execDuration": "55", "exitCode": "137", "name": "worker"}}}),
        json!({"Type": "container", "Action": "exec_create: /bin/sh -c true", "time": 1_797_440_396, "Actor": {"ID": "abc123", "Attributes": {"execID": "e1", "name": "worker"}}}),
        json!({"Type": "container", "Action": "exec_start: /bin/sh -c true", "time": 1_797_440_396, "Actor": {"ID": "abc123", "Attributes": {"execID": "e1", "name": "worker"}}}),
        json!({"Type": "container", "Action": "exec_die", "time": 1_797_440_396, "Actor": {"ID": "abc123", "Attributes": {"execID": "e1", "exitCode": "0", "name": "worker"}}}),
    ]
    .iter()
    .filter(|event| {
        let action = event["Action"].as_str().unwrap().split(':').next();
        filters["event"]
            .as_array()
            .is_none_or(|wanted| wanted.iter().any(|name| name.as_str() == action))
    })
    .map(|event| format!("{event}\n"))
    .collect()
}

async fn engine(State(asked): State<Asked>, uri: Uri) -> Response {
    asked.lock().unwrap().push(uri.to_string());
    let path = uri.path();
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    match segments.as_slice() {
        ["info"] => {
            axum::Json(json!({"Name": "engine-1", "ServerVersion": "27.3.1"})).into_response()
        }
        ["containers", "json"] => axum::Json(containers()).into_response(),
        ["containers", name, "json"] => match inspect(name) {
            Some(body) => axum::Json(body).into_response(),
            None => (StatusCode::NOT_FOUND, "no such container").into_response(),
        },
        ["images", id, "json"] if id.ends_with(&"a".repeat(64)) => axum::Json(json!({
            "Id": id, "RepoTags": ["registry.example.org/lab/site:1.0.0"],
            "RepoDigests": [format!("mirror.example.org/site@sha256:{}", "e".repeat(64)),
                            format!("registry.example.org/lab/site@sha256:{}", "d".repeat(64))]
        }))
        .into_response(),
        ["containers", _, "logs"] => framed_log().into_response(),
        ["events"] => events(uri.query().unwrap_or_default()).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(crate) async fn serve() -> (Docker, Asked) {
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
    assert_eq!(
        names,
        [
            "_/backup",
            "_/worker",
            "shop/shop-db-1",
            "shop/shop-web-1",
            "shop/shop-web-run-1"
        ]
    );
    assert!(workloads.iter().all(|w| w.kind == WorkloadKind::Unit));
    assert!(workloads.iter().all(|w| !w.can(WorkloadVerb::Restart)));
    let backup = &workloads[0];
    assert_eq!(
        (backup.ready, backup.desired),
        (0, 0),
        "a clean exit is wanted by no one"
    );
    let web = &workloads[3];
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
    let reasons: Vec<&str> = diagnosis.events.iter().map(|e| e.reason.as_str()).collect();
    assert_eq!(
        reasons,
        ["die", "oom", "health_status", "start"],
        "without the commands of its health check"
    );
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
