//! The runner against a fake API server that keeps Jobs, pods and Secrets
//! in memory and records every request, so each test checks what was sent
//! and in which order.

use super::*;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method as HttpMethod, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use paapeos_core::pool::{
    Arch, ContainerSpec, EnvVar, MachineId, Origin, Os, Registration, Requirements, TaskId,
    TaskRequest, TaskSpec,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// The fake cluster's clock: 2027-01-01T00:01:00Z.
const NOW: u64 = 1_798_761_660;
const TOKEN: &str = "test-token";

#[derive(Default)]
struct Fake {
    jobs: BTreeMap<String, Value>,
    pods: Vec<Value>,
    secrets: BTreeMap<String, Value>,
    nodes: Vec<Value>,
    cluster_pods: Vec<Value>,
    node_metrics: Option<Vec<Value>>,
    pod_metrics: Option<Vec<Value>>,
    logs: BTreeMap<String, String>,
    /// Requests as "METHOD kind name" and their bodies.
    requests: Vec<(String, Value)>,
    /// "METHOD kind" to fail with a status; with `true`, after doing it.
    fail: BTreeMap<String, (u16, bool)>,
    /// Serve the node list in two pages.
    paged_nodes: bool,
    uid: u64,
}

type Shared = Arc<std::sync::Mutex<Fake>>;

fn kind_of(segments: &[&str]) -> Option<(&'static str, Option<String>)> {
    let name = |index: usize| segments.get(index).map(|name| (*name).to_string());
    Some(match segments {
        ["apis", "batch", "v1", "namespaces", _, "jobs"] => ("jobs", None),
        ["apis", "batch", "v1", "namespaces", _, "jobs", _] => ("job", name(6)),
        ["api", "v1", "namespaces", _, "pods"] => ("pods", None),
        ["api", "v1", "namespaces", _, "pods", _] => ("pod", name(5)),
        ["api", "v1", "namespaces", _, "pods", _, "log"] => ("log", name(5)),
        ["api", "v1", "namespaces", _, "secrets"] => ("secrets", None),
        ["api", "v1", "namespaces", _, "secrets", _] => ("secret", name(5)),
        ["api", "v1", "nodes"] => ("nodes", None),
        ["api", "v1", "pods"] => ("cluster-pods", None),
        ["apis", "metrics.k8s.io", "v1beta1", "nodes"] => ("node-metrics", None),
        ["apis", "metrics.k8s.io", "v1beta1", "namespaces", _, "pods"] => ("pod-metrics", None),
        _ => return None,
    })
}

fn query(uri: &Uri, key: &str) -> Option<String> {
    uri.query()?.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        (name == key).then(|| {
            value
                .replace("%3D", "=")
                .replace("%2C", ",")
                .replace("%2F", "/")
                .replace("%21", "!")
                .replace("%3A", ":")
                .replace('+', " ")
        })
    })
}

fn matches_selector(object: &Value, selector: Option<&str>) -> bool {
    let Some(selector) = selector else {
        return true;
    };
    selector.split(',').all(|term| {
        let Some((key, value)) = term.split_once('=') else {
            return true;
        };
        object
            .pointer("/metadata/labels")
            .and_then(|labels| labels.get(key))
            .and_then(Value::as_str)
            == Some(value)
    })
}

fn merge(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(target), Value::Object(patch)) => {
            for (key, value) in patch {
                if value.is_null() {
                    target.remove(key);
                } else {
                    merge(target.entry(key.clone()).or_insert(Value::Null), value);
                }
            }
        }
        (target, patch) => *target = patch.clone(),
    }
}

fn status(code: u16, message: &str) -> Response {
    let body = json!({ "kind": "Status", "status": "Failure", "message": message, "code": code });
    (
        StatusCode::from_u16(code).unwrap(),
        [("content-type", "application/json")],
        body.to_string(),
    )
        .into_response()
}

fn list(items: Vec<Value>, next: Option<&str>) -> Response {
    let mut body = json!({ "items": items, "metadata": {} });
    if let Some(next) = next {
        body["metadata"]["continue"] = json!(next);
    }
    axum::Json(body).into_response()
}

async fn handle(
    State(fake): State<Shared>,
    method: HttpMethod,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let mut response = answer(&fake, &method, &uri, &headers, &body);
    response
        .headers_mut()
        .insert("date", "Fri, 01 Jan 2027 00:01:00 GMT".parse().unwrap());
    response
}

fn answer(
    fake: &Shared,
    method: &HttpMethod,
    uri: &Uri,
    headers: &HeaderMap,
    body: &[u8],
) -> Response {
    let authorized = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        == Some(&format!("Bearer {TOKEN}"));
    if !authorized {
        return status(401, "Unauthorized");
    }
    let segments: Vec<&str> = uri.path().trim_start_matches('/').split('/').collect();
    let Some((kind, name)) = kind_of(&segments) else {
        return status(404, "no such path");
    };
    let mut fake = fake.lock().unwrap();
    let sent: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let label = format!(
        "{method} {kind}{}",
        name.as_deref().map(|n| format!(" {n}")).unwrap_or_default()
    );
    fake.requests.push((label, sent.clone()));
    let failure = fake.fail.get(&format!("{method} {kind}")).copied();
    if let Some((code, false)) = failure {
        return status(code, "injected failure");
    }
    let selector = query(uri, "labelSelector");
    let response = match (method.as_str(), kind) {
        ("GET", "jobs") => list(
            fake.jobs
                .values()
                .filter(|job| matches_selector(job, selector.as_deref()))
                .cloned()
                .collect(),
            None,
        ),
        ("POST", "jobs") => {
            let name = sent["metadata"]["name"].as_str().unwrap().to_string();
            if fake.jobs.contains_key(&name) {
                return status(409, "jobs.batch already exists");
            }
            fake.uid += 1;
            let mut job = sent.clone();
            job["metadata"]["uid"] = json!(format!("uid-{}", fake.uid));
            fake.jobs.insert(name, job.clone());
            (StatusCode::CREATED, axum::Json(job)).into_response()
        }
        ("GET", "job") => match fake.jobs.get(name.as_deref().unwrap()) {
            Some(job) => axum::Json(job.clone()).into_response(),
            None => status(404, "not found"),
        },
        ("PATCH", "job") => match fake.jobs.get_mut(name.as_deref().unwrap()) {
            Some(job) => {
                merge(job, &sent);
                axum::Json(job.clone()).into_response()
            }
            None => status(404, "not found"),
        },
        ("DELETE", "job") => {
            let Some(job) = fake.jobs.remove(name.as_deref().unwrap()) else {
                return status(404, "not found");
            };
            let reference = manifest::reference(&job);
            fake.pods
                .retain(|pod| reference.is_none() || manifest::reference(pod) != reference);
            axum::Json(job).into_response()
        }
        ("GET", "pods") => list(
            fake.pods
                .iter()
                .filter(|pod| matches_selector(pod, selector.as_deref()))
                .cloned()
                .collect(),
            None,
        ),
        ("DELETE", "pod") => {
            let before = fake.pods.len();
            let wanted = name.clone().unwrap();
            fake.pods
                .retain(|pod| pod["metadata"]["name"].as_str() != Some(wanted.as_str()));
            if fake.pods.len() == before {
                return status(404, "not found");
            }
            axum::Json(json!({})).into_response()
        }
        ("GET", "log") => match fake.logs.get(name.as_deref().unwrap()) {
            Some(text) => text.clone().into_response(),
            None => status(400, "container \"task\" is waiting to start"),
        },
        ("POST", "secrets") => {
            let name = sent["metadata"]["name"].as_str().unwrap().to_string();
            if fake.secrets.contains_key(&name) {
                return status(409, "secrets already exists");
            }
            fake.secrets.insert(name, sent.clone());
            (StatusCode::CREATED, axum::Json(sent)).into_response()
        }
        ("GET", "secret") => match fake.secrets.get(name.as_deref().unwrap()) {
            Some(secret) => axum::Json(secret.clone()).into_response(),
            None => status(404, "not found"),
        },
        ("GET", "nodes") if fake.paged_nodes => {
            if query(uri, "continue").as_deref() == Some("page-2") {
                list(fake.nodes[1..].to_vec(), None)
            } else {
                list(fake.nodes[..1].to_vec(), Some("page-2"))
            }
        }
        ("GET", "nodes") => list(fake.nodes.clone(), None),
        ("GET", "cluster-pods") => {
            assert_eq!(
                query(uri, "fieldSelector").as_deref(),
                Some("status.phase!=Succeeded,status.phase!=Failed")
            );
            list(fake.cluster_pods.clone(), None)
        }
        ("GET", "node-metrics") => match &fake.node_metrics {
            Some(items) => list(items.clone(), None),
            None => status(404, "the server could not find the requested resource"),
        },
        ("GET", "pod-metrics") => match &fake.pod_metrics {
            Some(items) => list(items.clone(), None),
            None => status(404, "the server could not find the requested resource"),
        },
        _ => status(405, "method not allowed"),
    };
    match failure {
        Some((code, true)) => status(code, "injected failure after the change"),
        _ => response,
    }
}

static DIRS: AtomicU64 = AtomicU64::new(0);

/// A runner talking to a new fake cluster, and the fake.
async fn runner(
    files: &tempfile::TempDir,
    settings: JobRunnerSettings,
) -> (KubernetesJobs, Shared) {
    let fake: Shared = Arc::default();
    let app = axum::Router::new()
        .fallback(handle)
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let dir = files.path().join(format!(
        "paapeos-jobs-test-{}-{}",
        std::process::id(),
        DIRS.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let token = dir.join("token");
    std::fs::write(&token, format!("{TOKEN}\n")).unwrap();
    let settings = JobRunnerSettings {
        enabled: true,
        url: Some(format!("http://{address}")),
        token_file: Some(token),
        ..settings
    };
    let runner = KubernetesJobs::new(&settings, &HttpSettings::default(), 45).unwrap();
    (runner, fake)
}

fn sent(fake: &Shared) -> Vec<String> {
    fake.lock()
        .unwrap()
        .requests
        .iter()
        .map(|(label, _)| label.clone())
        .collect()
}

fn body_of(fake: &Shared, label: &str) -> Value {
    fake.lock()
        .unwrap()
        .requests
        .iter()
        .find(|(sent, _)| sent == label)
        .map(|(_, body)| body.clone())
        .unwrap_or(Value::Null)
}

fn machine() -> Machine {
    let mut registration = Registration::new(
        "machine-a",
        "0123456789abcdef0123",
        Arch::Amd64,
        Os::Linux,
        8,
        16 << 30,
        vec![RunnerKind::Cluster],
    );
    registration
        .labels
        .insert(NODE_LABEL.to_string(), "node-a".to_string());
    Machine::new(MachineId(7), registration, Origin::Cluster, 1_000)
}

fn task(env: Vec<EnvVar>) -> Task {
    let spec = TaskSpec::Container(ContainerSpec {
        env,
        ..ContainerSpec::new("registry.example.org/render:1")
    });
    let requirements = Requirements {
        cpu_millis: 500,
        memory_bytes: 256 << 20,
        timeout_seconds: 600,
        ..Requirements::default()
    };
    let request = TaskRequest::new("render", "batch", "default", spec);
    Task::new(TaskId(12), request, requirements, "operator", 1_000)
}

fn attempt() -> AttemptRef {
    AttemptRef {
        task: TaskId(12),
        generation: 2,
        machine: MachineId(7),
        incarnation: 0,
    }
}

fn running_job(started: u64, deadline: u64) -> Value {
    let mut job = manifest::prepare(
        &task(Vec::new()),
        &attempt(),
        "node-a",
        &[],
        &JobRunnerSettings::default(),
        45,
    )
    .unwrap()
    .job;
    job["spec"]["suspend"] = json!(false);
    job["spec"]["activeDeadlineSeconds"] = json!(deadline);
    job["metadata"]["uid"] = json!("uid-0");
    job["status"] = json!({ "startTime": time::rfc3339(started) });
    job
}

fn pod_of(job: &Value, name: &str, phase: &str) -> Value {
    json!({
        "metadata": {
            "name": name,
            "namespace": "paapeos-tasks",
            "creationTimestamp": "2027-01-01T00:00:00Z",
            "labels": job["metadata"]["labels"],
            "annotations": job["metadata"]["annotations"],
        },
        "spec": { "nodeName": "node-a" },
        "status": { "phase": phase },
    })
}

#[tokio::test]
async fn an_attempt_is_created_suspended_given_its_secret_then_released() {
    let files = tempfile::TempDir::with_prefix("paapeos-jobs-test-").unwrap();
    let (runner, fake) = runner(&files, JobRunnerSettings::default()).await;
    let task = task(vec![
        EnvVar::plain("MODE", "draft"),
        EnvVar::sensitive("TOKEN", "hunter22"),
    ]);
    runner
        .start(&task, &attempt(), &machine(), &[])
        .await
        .unwrap();
    assert_eq!(
        sent(&fake),
        vec!["POST jobs", "POST secrets", "PATCH job paapeos-12-2"],
        "the Job is released only once its Secret is in place"
    );
    let job = body_of(&fake, "POST jobs");
    assert_eq!(job["spec"]["suspend"], true);
    assert_eq!(job["spec"]["backoffLimit"], 0);
    assert_eq!(
        job["spec"]["template"]["spec"]["affinity"]["nodeAffinity"]
            ["requiredDuringSchedulingIgnoredDuringExecution"]["nodeSelectorTerms"][0]
            ["matchFields"][0]["values"],
        json!(["node-a"]),
        "pinned to the node the scheduler chose, by its node name"
    );
    assert!(!job.to_string().contains("hunter22"));
    let secret = body_of(&fake, "POST secrets");
    assert_eq!(secret["stringData"]["TOKEN"], "hunter22");
    assert_eq!(secret["metadata"]["ownerReferences"][0]["uid"], "uid-1");
    assert_eq!(
        body_of(&fake, "PATCH job paapeos-12-2"),
        json!({ "spec": { "suspend": false } })
    );
    let stored = fake.lock().unwrap().jobs["paapeos-12-2"].clone();
    assert_eq!(stored["spec"]["suspend"], false);
}

#[tokio::test]
async fn a_start_asked_again_finds_its_job_and_never_takes_another_attempts() {
    let files = tempfile::TempDir::with_prefix("paapeos-jobs-test-").unwrap();
    let (runner, fake) = runner(&files, JobRunnerSettings::default()).await;
    // An earlier try created it and its answer was lost: still suspended.
    let mut waiting = running_job(NOW, 45);
    waiting["spec"]["suspend"] = json!(true);
    fake.lock()
        .unwrap()
        .jobs
        .insert("paapeos-12-2".into(), waiting);
    runner
        .start(&task(Vec::new()), &attempt(), &machine(), &[])
        .await
        .unwrap();
    assert_eq!(
        sent(&fake),
        vec![
            "POST jobs",
            "GET job paapeos-12-2",
            "PATCH job paapeos-12-2"
        ]
    );
    // Already released: nothing more is done.
    fake.lock().unwrap().requests.clear();
    runner
        .start(&task(Vec::new()), &attempt(), &machine(), &[])
        .await
        .unwrap();
    assert_eq!(sent(&fake), vec!["POST jobs", "GET job paapeos-12-2"]);
    // A Job of that name for another start is not this attempt's.
    let other = AttemptRef {
        incarnation: 3,
        ..attempt()
    };
    let refused = runner
        .start(&task(Vec::new()), &other, &machine(), &[])
        .await;
    assert!(matches!(refused, Err(ProviderError::Invalid(_))));
}

#[tokio::test]
async fn a_create_the_cluster_refuses_runs_nothing() {
    let files = tempfile::TempDir::with_prefix("paapeos-jobs-test-").unwrap();
    let (runner, fake) = runner(&files, JobRunnerSettings::default()).await;
    fake.lock()
        .unwrap()
        .fail
        .insert("POST jobs".into(), (422, false));
    let refused = runner
        .start(&task(Vec::new()), &attempt(), &machine(), &[])
        .await;
    let Err(ProviderError::Invalid(message)) = refused else {
        panic!("{refused:?}");
    };
    assert!(message.contains("422") && message.contains("injected failure"));
    assert_eq!(sent(&fake), vec!["POST jobs"]);
    // An answer that may hide a created Job: it is deleted, and the start
    // is refused (a suspended Job never runs).
    fake.lock()
        .unwrap()
        .fail
        .insert("POST jobs".into(), (500, true));
    fake.lock().unwrap().requests.clear();
    assert!(runner
        .start(&task(Vec::new()), &attempt(), &machine(), &[])
        .await
        .is_err());
    assert_eq!(sent(&fake), vec!["POST jobs", "DELETE job paapeos-12-2"]);
    assert!(fake.lock().unwrap().jobs.is_empty());
}

#[tokio::test]
async fn a_release_that_did_not_happen_deletes_the_job_and_one_that_may_have_runs_on() {
    let files = tempfile::TempDir::with_prefix("paapeos-jobs-test-").unwrap();
    let (runner, fake) = runner(&files, JobRunnerSettings::default()).await;
    fake.lock()
        .unwrap()
        .fail
        .insert("PATCH job".into(), (403, false));
    assert!(matches!(
        runner
            .start(&task(Vec::new()), &attempt(), &machine(), &[])
            .await,
        Err(ProviderError::Unauthorized(_))
    ));
    assert!(fake.lock().unwrap().jobs.is_empty(), "deleted");

    // A server error and the Job still suspended: certainly not started.
    fake.lock()
        .unwrap()
        .fail
        .insert("PATCH job".into(), (503, false));
    assert!(runner
        .start(&task(Vec::new()), &attempt(), &machine(), &[])
        .await
        .is_err());
    assert!(fake.lock().unwrap().jobs.is_empty());

    // A server error after the change: it was released, so it counts as
    // started; the listing and the lease follow it.
    fake.lock()
        .unwrap()
        .fail
        .insert("PATCH job".into(), (503, true));
    runner
        .start(&task(Vec::new()), &attempt(), &machine(), &[])
        .await
        .unwrap();
    assert_eq!(
        fake.lock().unwrap().jobs["paapeos-12-2"]["spec"]["suspend"],
        false
    );
}

#[tokio::test]
async fn a_secret_by_reference_must_exist_before_anything_is_created() {
    let files = tempfile::TempDir::with_prefix("paapeos-jobs-test-").unwrap();
    let settings = JobRunnerSettings {
        secret: Some("task-secrets".into()),
        ..JobRunnerSettings::default()
    };
    let (runner, fake) = runner(&files, settings).await;
    let task = task(vec![EnvVar::secret("REGISTRY", "registry-password")]);
    let refused = runner.start(&task, &attempt(), &machine(), &[]).await;
    assert!(
        matches!(refused, Err(ProviderError::NotFound(_))),
        "{refused:?}"
    );
    assert_eq!(sent(&fake), vec!["GET secret task-secrets"]);
    fake.lock().unwrap().secrets.insert(
        "task-secrets".into(),
        json!({ "data": { "other": "eA==" } }),
    );
    assert!(matches!(
        runner.start(&task, &attempt(), &machine(), &[]).await,
        Err(ProviderError::NotFound(_))
    ));
    fake.lock().unwrap().secrets.insert(
        "task-secrets".into(),
        json!({ "data": { "registry-password": "aHVudGVyMjI=" } }),
    );
    runner
        .start(&task, &attempt(), &machine(), &[])
        .await
        .unwrap();
    let job = fake.lock().unwrap().jobs["paapeos-12-2"].clone();
    assert!(!job.to_string().contains("hunter22"));
    assert_eq!(
        job["metadata"]["annotations"]["paapeos/secrets"],
        "registry-password"
    );
}

#[tokio::test]
async fn listing_reports_every_attempt_and_pushes_running_deadlines_one_lease() {
    let files = tempfile::TempDir::with_prefix("paapeos-jobs-test-").unwrap();
    let (runner, fake) = runner(&files, JobRunnerSettings::default()).await;
    // Started 30 s ago with a 45 s deadline: 15 s left, less than half a
    // lease, so it is pushed to 30 + 45.
    let job = running_job(NOW - 30, 45);
    let pod = pod_of(&job, "paapeos-12-2-x1", "Running");
    // A pod whose Job is gone.
    let mut orphan_job = running_job(NOW, 45);
    orphan_job["metadata"]["labels"]["paapeos/generation"] = json!("1");
    let orphan = pod_of(&orphan_job, "paapeos-12-1-x0", "Running");
    {
        let mut fake = fake.lock().unwrap();
        fake.jobs.insert("paapeos-12-2".into(), job);
        fake.pods = vec![pod, orphan];
    }
    let listed = runner.attempts().await.unwrap();
    let older = AttemptRef {
        generation: 1,
        ..attempt()
    };
    assert_eq!(
        listed,
        vec![
            (older, RunnerState::Running),
            (attempt(), RunnerState::Running)
        ]
    );
    assert_eq!(
        body_of(&fake, "PATCH job paapeos-12-2"),
        json!({ "spec": { "activeDeadlineSeconds": 75 } })
    );
    // Once the server asked to stop it, its deadline is never pushed again.
    fake.lock()
        .unwrap()
        .fail
        .insert("DELETE job".into(), (500, false));
    assert!(runner.stop(&attempt()).await.is_err());
    fake.lock().unwrap().requests.clear();
    fake.lock().unwrap().jobs.get_mut("paapeos-12-2").unwrap()["spec"]["activeDeadlineSeconds"] =
        json!(45);
    runner.attempts().await.unwrap();
    assert!(!sent(&fake)
        .iter()
        .any(|request| request.starts_with("PATCH")));
}

#[tokio::test]
async fn stopping_deletes_the_job_with_its_pods_or_the_pods_it_left() {
    let files = tempfile::TempDir::with_prefix("paapeos-jobs-test-").unwrap();
    let (runner, fake) = runner(&files, JobRunnerSettings::default()).await;
    let job = running_job(NOW, 45);
    let pod = pod_of(&job, "paapeos-12-2-x1", "Running");
    {
        let mut fake = fake.lock().unwrap();
        fake.jobs.insert("paapeos-12-2".into(), job.clone());
        fake.pods = vec![pod.clone()];
    }
    runner.stop(&attempt()).await.unwrap();
    assert_eq!(sent(&fake), vec!["DELETE job paapeos-12-2"]);
    assert_eq!(
        body_of(&fake, "DELETE job paapeos-12-2")["propagationPolicy"],
        "Foreground",
        "the Job goes only once its pods are gone"
    );
    // The Job is gone and a pod is left.
    fake.lock().unwrap().pods = vec![pod];
    fake.lock().unwrap().requests.clear();
    runner.stop(&attempt()).await.unwrap();
    assert_eq!(
        sent(&fake),
        vec![
            "DELETE job paapeos-12-2",
            "GET pods",
            "DELETE pod paapeos-12-2-x1"
        ]
    );
    // Stopping what is not there is not an error.
    runner.stop(&attempt()).await.unwrap();
    assert!(runner.attempts().await.unwrap().is_empty());
}

#[tokio::test]
async fn output_is_read_after_the_cursor_and_secret_values_are_redacted() {
    let files = tempfile::TempDir::with_prefix("paapeos-jobs-test-").unwrap();
    let settings = JobRunnerSettings {
        secret: Some("task-secrets".into()),
        ..JobRunnerSettings::default()
    };
    let (runner, fake) = runner(&files, settings).await;
    let mut job = running_job(NOW, 45);
    job["metadata"]["annotations"]["paapeos/secrets"] = json!("registry-password");
    let pod = pod_of(&job, "paapeos-12-2-x1", "Running");
    {
        let mut fake = fake.lock().unwrap();
        fake.pods = vec![pod];
        fake.secrets.insert(
            "task-secrets".into(),
            json!({ "data": { "registry-password": "aHVudGVyMjI=" } }),
        );
        fake.logs.insert(
            "paapeos-12-2-x1".into(),
            "2027-01-01T00:00:01.000000001Z login with hunter22\n\
             2027-01-01T00:00:02Z done\n"
                .into(),
        );
    }
    let chunks = runner.logs(&attempt(), 0).await.unwrap();
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].text, "login with [redacted]\ndone\n");
    let cursor = chunks[0].seq;
    assert!(runner.logs(&attempt(), cursor).await.unwrap().is_empty());
    // Without the secret's values, no output is handed over.
    fake.lock().unwrap().secrets.clear();
    assert!(runner.logs(&attempt(), 0).await.is_err());
    // A container that has not started has no output yet.
    fake.lock().unwrap().logs.clear();
    assert!(runner.logs(&attempt(), 0).await.unwrap().is_empty());
}

#[tokio::test]
async fn nodes_are_read_page_by_page_with_or_without_metrics() {
    let files = tempfile::TempDir::with_prefix("paapeos-jobs-test-").unwrap();
    let (runner, fake) = runner(&files, JobRunnerSettings::default()).await;
    let node = |name: &str| {
        let mut node = nodes::tests_support::node(name);
        node["status"]["nodeInfo"]["machineID"] = json!(format!("{name}-0123456789abcdef"));
        node
    };
    {
        let mut fake = fake.lock().unwrap();
        fake.nodes = vec![node("node-a"), node("node-b")];
        fake.paged_nodes = true;
        fake.cluster_pods = vec![json!({
            "metadata": { "namespace": "web", "name": "web-1", "labels": {} },
            "spec": { "nodeName": "node-a", "containers": [{ "resources": { "requests": { "cpu": "1" } } }] },
        })];
    }
    let described = runner.nodes().await.unwrap();
    let names: Vec<&str> = described
        .iter()
        .map(|node| node.registration.name.as_str())
        .collect();
    assert_eq!(names, vec!["node-a", "node-b"]);
    assert_eq!(described[0].sample.cpu_free_millis, 7500 - 1000);
    // With metrics, what the other pods use counts too.
    fake.lock().unwrap().node_metrics = Some(vec![json!({
        "metadata": { "name": "node-a" }, "usage": { "cpu": "3", "memory": "1Gi" }
    })]);
    fake.lock().unwrap().pod_metrics = Some(Vec::new());
    let described = runner.nodes().await.unwrap();
    assert_eq!(described[0].sample.cpu_free_millis, 7500 - 3000);
    // The cluster cannot be asked: an error, never an empty pool.
    fake.lock()
        .unwrap()
        .fail
        .insert("GET cluster-pods".into(), (403, false));
    assert!(matches!(
        runner.nodes().await,
        Err(ProviderError::Unauthorized(_))
    ));
}

#[tokio::test]
async fn a_wrong_token_is_refused_and_settings_are_checked() {
    let files = tempfile::TempDir::with_prefix("paapeos-jobs-test-").unwrap();
    let (runner, fake) = runner(&files, JobRunnerSettings::default()).await;
    std::fs::write(runner.token_file.clone(), "wrong").unwrap();
    assert!(matches!(
        runner.attempts().await,
        Err(ProviderError::Unauthorized(_))
    ));
    assert!(sent(&fake).is_empty(), "nothing gets past the token check");
    let bad = JobRunnerSettings {
        tolerations: vec![Toleration {
            operator: Some("Exists".into()),
            value: Some("x".into()),
            ..Toleration::default()
        }],
        ..JobRunnerSettings::default()
    };
    assert!(bad.validate().is_err());
    let keyless = JobRunnerSettings {
        tolerations: vec![Toleration::default()],
        ..JobRunnerSettings::default()
    };
    assert!(keyless.validate().is_err(), "an empty key needs Exists");
    let everything = JobRunnerSettings {
        tolerations: vec![Toleration {
            operator: Some("Exists".into()),
            ..Toleration::default()
        }],
        ..JobRunnerSettings::default()
    };
    assert!(everything.validate().is_ok());
    let seconds = JobRunnerSettings {
        tolerations: vec![Toleration {
            key: Some("k".into()),
            toleration_seconds: Some(30),
            effect: Some("NoSchedule".into()),
            ..Toleration::default()
        }],
        ..JobRunnerSettings::default()
    };
    assert!(seconds.validate().is_err());
    for bad in [
        JobRunnerSettings {
            pending_seconds: 1,
            ..JobRunnerSettings::default()
        },
        JobRunnerSettings {
            gpu_resources: vec!["gpu".into()],
            ..JobRunnerSettings::default()
        },
        JobRunnerSettings {
            secret: Some("Bad Name".into()),
            ..JobRunnerSettings::default()
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
        assert!(KubernetesJobs::new(&bad, &HttpSettings::default(), 45).is_err());
    }
}
