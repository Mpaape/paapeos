//! Why a Kubernetes workload is not running: its pods, the reason each is
//! not running well, the recent events of the workload and its pods, and
//! the last lines its containers wrote.
//!
//! Only `get` and `list` calls, plus `pods/log`, which the read-only role in
//! `deploy/kubernetes/paapeos.yaml` grants. The workload's scope is its
//! namespace; it is found among deployments, stateful sets and daemon sets,
//! in that order, and its pods by its label selector.

use super::{collection_path, Kubernetes, VERBS};
use crate::http::{json, text, text_upto};
use async_trait::async_trait;
use paapeos_core::model::{WorkloadKind, WorkloadRef};
use paapeos_core::ports::{ProviderError, ProviderResult, WorkloadDiagnostics};
use paapeos_core::workload::{
    Diagnosis, Instance, InstanceLogs, LogLimits, Phase, Reason, Termination, WorkloadEvent,
    MAX_EVENTS,
};
use serde_json::Value;

/// Most pods read for one workload.
const MAX_PODS: usize = 50;
/// Pods whose events are asked for, besides the workload's own.
const EVENT_PODS: usize = 10;

/// Where each kind lives, in the order a workload is looked for.
const RESOURCES: [(&str, WorkloadKind); 3] = [
    ("deployments", WorkloadKind::Service),
    ("statefulsets", WorkloadKind::Replicated),
    ("daemonsets", WorkloadKind::PerMachine),
];

impl Kubernetes {
    /// One object, or one page of a list, with `query`.
    pub(crate) async fn get(&self, path: &str, query: &[(&str, String)]) -> ProviderResult<Value> {
        let token = self.token().await?;
        let request = self
            .client
            .get(format!("{}{path}", self.url))
            .query(query)
            .bearer_auth(&token);
        json(request, "kubernetes").await
    }

    /// The workload object and its kind, looked for in each resource.
    async fn find(&self, workload: &WorkloadRef) -> ProviderResult<(Value, WorkloadKind)> {
        for (resource, kind) in RESOURCES {
            let path = format!("{}/{}", collection_path(workload, resource)?, workload.name);
            match self.get(&path, &[]).await {
                Ok(object) => return Ok((object, kind)),
                Err(ProviderError::NotFound(_)) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(ProviderError::NotFound(format!(
            "kubernetes: no deployment, stateful set or daemon set \"{}\" in namespace \"{}\"",
            workload.name, workload.scope
        )))
    }

    /// The workload's kind and its pods, by its label selector.
    async fn pods(&self, workload: &WorkloadRef) -> ProviderResult<(WorkloadKind, Vec<Value>)> {
        let (object, kind) = self.find(workload).await?;
        let selector = label_selector(&object)?;
        let list = self
            .get(
                &format!("/api/v1/namespaces/{}/pods", workload.scope),
                &[("labelSelector", selector), ("limit", MAX_PODS.to_string())],
            )
            .await?;
        let mut pods = items(&list);
        pods.truncate(MAX_PODS);
        Ok((kind, pods))
    }

    /// The events about one object of the namespace.
    async fn events_of(&self, namespace: &str, object: &str) -> ProviderResult<Vec<Value>> {
        let list = self
            .get(
                &format!("/api/v1/namespaces/{namespace}/events"),
                &[
                    ("fieldSelector", format!("involvedObject.name={object}")),
                    ("limit", MAX_EVENTS.to_string()),
                ],
            )
            .await?;
        Ok(items(&list))
    }
}

#[async_trait]
impl WorkloadDiagnostics for Kubernetes {
    async fn diagnose(&self, workload: &WorkloadRef) -> ProviderResult<Diagnosis> {
        let (kind, pods) = self.pods(workload).await?;
        let mut objects = vec![workload.name.clone()];
        objects.extend(
            pods.iter()
                .filter_map(|pod| text(pod, "/metadata/name"))
                .filter(|name| WorkloadRef::is_cluster_name(name))
                .take(EVENT_PODS),
        );
        let lists = futures::future::join_all(
            objects
                .iter()
                .map(|object| self.events_of(&workload.scope, object)),
        )
        .await;
        let mut raw_events = Vec::new();
        for list in lists {
            raw_events.extend(list?);
        }
        let events = parse_events(&raw_events);
        let mut instances: Vec<Instance> = pods.iter().filter_map(parse_pod).collect();
        instances.sort_by(|a, b| a.name.cmp(&b.name));
        mark_volume_problems(&mut instances, &events);
        Ok(Diagnosis {
            workload: workload.clone(),
            kind,
            instances,
            events,
            verbs: VERBS.to_vec(),
        })
    }

    async fn logs(
        &self,
        workload: &WorkloadRef,
        limits: LogLimits,
    ) -> ProviderResult<Vec<InstanceLogs>> {
        let limits = limits.clamped();
        let (_, pods) = self.pods(workload).await?;
        let mut targets: Vec<(String, String)> = Vec::new();
        for pod in &pods {
            let Some(name) = text(pod, "/metadata/name") else {
                continue;
            };
            for container in containers(pod) {
                targets.push((name.clone(), container));
            }
        }
        targets.retain(|(pod, container)| {
            WorkloadRef::is_cluster_name(pod) && WorkloadRef::is_cluster_name(container)
        });
        targets.truncate(LogLimits::MAX_INSTANCES);
        let several = targets.len() > 1;
        let share = (limits.bytes / targets.len().max(1)).max(4096);
        let token = self.token().await?;
        let reads = targets.iter().map(|(pod, container)| {
            let request = self
                .client
                .get(format!(
                    "{}/api/v1/namespaces/{}/pods/{pod}/log",
                    self.url, workload.scope
                ))
                .query(&[
                    ("container", container.clone()),
                    ("tailLines", limits.lines.to_string()),
                    ("limitBytes", share.to_string()),
                    ("sinceSeconds", limits.since_seconds.to_string()),
                ])
                .bearer_auth(&token);
            text_upto(request, "kubernetes", share)
        });
        let bodies = futures::future::join_all(reads).await;
        let mut logs = Vec::new();
        for ((pod, container), body) in targets.into_iter().zip(bodies) {
            let (body, cut) = body?;
            logs.push(InstanceLogs {
                instance: if several {
                    format!("{pod}/{container}")
                } else {
                    pod
                },
                lines: body.lines().map(str::to_string).collect(),
                truncated: cut,
            });
        }
        Ok(logs)
    }
}

fn items(list: &Value) -> Vec<Value> {
    list.get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The names of a pod's containers, init containers first.
fn containers(pod: &Value) -> Vec<String> {
    ["/spec/initContainers", "/spec/containers"]
        .iter()
        .filter_map(|pointer| pod.pointer(pointer).and_then(Value::as_array))
        .flatten()
        .filter_map(|container| text(container, "/name"))
        .collect()
}

/// `spec.selector.matchLabels` as a label selector (`a=b,c=d`).
///
/// # Errors
///
/// [`ProviderError::Unsupported`] for a workload selected only by
/// expressions, which this adapter does not read, and
/// [`ProviderError::Invalid`] for a label it would not send.
pub fn label_selector(object: &Value) -> ProviderResult<String> {
    let labels = object
        .pointer("/spec/selector/matchLabels")
        .and_then(Value::as_object)
        .filter(|labels| !labels.is_empty())
        .ok_or_else(|| {
            ProviderError::Unsupported(
                "kubernetes: the workload has no matchLabels selector".to_string(),
            )
        })?;
    let label = |text: &str| {
        !text.is_empty()
            && text.len() <= 316
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
    };
    let mut pairs = Vec::new();
    for (key, value) in labels {
        let value = value.as_str().unwrap_or_default();
        if !label(key) || !(value.is_empty() || label(value)) {
            return Err(ProviderError::Invalid(
                "kubernetes: the workload's selector has a label paapeOS will not send".to_string(),
            ));
        }
        pairs.push(format!("{key}={value}"));
    }
    Ok(pairs.join(","))
}

/// The neutral reason of a container's `waiting` state; `None` for the
/// ordinary steps of starting.
#[must_use]
pub fn waiting_reason(reason: &str) -> Option<Reason> {
    match reason {
        "CrashLoopBackOff" => Some(Reason::CrashLoop),
        "ImagePullBackOff"
        | "ErrImagePull"
        | "InvalidImageName"
        | "ErrImageNeverPull"
        | "RegistryUnavailable"
        | "ImageInspectError" => Some(Reason::Image),
        "ContainerCreating" | "PodInitializing" | "" => None,
        _ => Some(Reason::Other),
    }
}

/// The neutral reason of a container's `terminated` state.
fn terminated_reason(reason: &str, exit_code: Option<i64>) -> Option<Reason> {
    match reason {
        "OOMKilled" => Some(Reason::OutOfMemory),
        "Completed" => None,
        _ if exit_code.is_some_and(|code| code != 0) => Some(Reason::CrashLoop),
        _ => None,
    }
}

fn termination(state: &Value) -> Option<Termination> {
    let terminated = state.get("terminated")?;
    let exit_code = terminated.get("exitCode").and_then(Value::as_i64);
    let why = text(terminated, "/reason").unwrap_or_default();
    let detail = match (why.as_str(), text(terminated, "/message")) {
        ("", None) => None,
        ("", Some(message)) => Some(message),
        (_, None) => Some(why.clone()),
        (_, Some(message)) => Some(format!("{why}: {message}")),
    };
    Some(Termination {
        exit_code,
        reason: terminated_reason(&why, exit_code),
        detail,
        finished_at: text(terminated, "/finishedAt"),
    })
}

/// One pod as an instance: its phase, readiness, restarts, and why it is
/// not running well, from its containers' states and its conditions.
#[must_use]
pub fn parse_pod(pod: &Value) -> Option<Instance> {
    let name = text(pod, "/metadata/name")?;
    let phase = match text(pod, "/status/phase").as_deref() {
        Some("Pending") => Phase::Pending,
        Some("Running") => Phase::Running,
        Some("Succeeded") => Phase::Stopped,
        Some("Failed") => Phase::Failed,
        _ => Phase::Unknown,
    };
    let conditions: Vec<&Value> = pod
        .pointer("/status/conditions")
        .and_then(Value::as_array)
        .map(|list| list.iter().collect())
        .unwrap_or_default();
    let condition = |kind: &str| {
        conditions
            .iter()
            .find(|c| c.get("type").and_then(Value::as_str) == Some(kind))
    };
    let ready =
        condition("Ready").is_some_and(|c| c.get("status").and_then(Value::as_str) == Some("True"));
    let statuses: Vec<&Value> = ["/status/initContainerStatuses", "/status/containerStatuses"]
        .iter()
        .filter_map(|pointer| pod.pointer(pointer).and_then(Value::as_array))
        .flatten()
        .collect();
    let restarts = statuses
        .iter()
        .filter_map(|status| status.get("restartCount").and_then(Value::as_u64))
        .sum();
    let mut reason = None;
    let mut detail = None;
    for status in &statuses {
        if let Some(waiting) = status.pointer("/state/waiting") {
            let why = text(waiting, "/reason").unwrap_or_default();
            if let Some(found) = waiting_reason(&why) {
                reason = Some(found);
                detail = text(waiting, "/message").or(Some(why));
                break;
            }
        }
        if let Some(now) = status.get("state").and_then(termination) {
            if now.reason.is_some() {
                reason = now.reason;
                detail = now.detail;
                break;
            }
        }
    }
    let last_termination = statuses
        .iter()
        .filter_map(|status| status.get("lastState").and_then(termination))
        .max_by(|a, b| a.finished_at.cmp(&b.finished_at));
    if reason.is_none() && phase == Phase::Pending {
        if let Some(unscheduled) = condition("PodScheduled")
            .filter(|c| c.get("status").and_then(Value::as_str) == Some("False"))
        {
            let message = text(unscheduled, "/message").unwrap_or_default();
            let lower = message.to_ascii_lowercase();
            reason = Some(
                if lower.contains("persistentvolumeclaim") || lower.contains("volume") {
                    Reason::Volume
                } else {
                    Reason::Other
                },
            );
            detail = Some(message).filter(|m| !m.is_empty());
        }
    }
    Some(Instance {
        name,
        machine: text(pod, "/spec/nodeName"),
        phase,
        ready,
        reason,
        detail,
        restarts,
        last_termination,
        started_at: text(pod, "/status/startTime"),
    })
}

/// Events, newest first.
#[must_use]
pub fn parse_events(items: &[Value]) -> Vec<WorkloadEvent> {
    let mut events: Vec<WorkloadEvent> = items
        .iter()
        .filter_map(|event| {
            Some(WorkloadEvent {
                at: text(event, "/lastTimestamp")
                    .or_else(|| text(event, "/eventTime"))
                    .or_else(|| text(event, "/firstTimestamp"))
                    .or_else(|| text(event, "/metadata/creationTimestamp")),
                warning: text(event, "/type").as_deref() == Some("Warning"),
                object: text(event, "/involvedObject/name")?,
                reason: text(event, "/reason").unwrap_or_default(),
                message: text(event, "/message").unwrap_or_default(),
                count: event
                    .get("count")
                    .and_then(Value::as_u64)
                    .or_else(|| event.pointer("/series/count").and_then(Value::as_u64))
                    .unwrap_or(1),
            })
        })
        .collect();
    events.sort_by(|a, b| b.at.cmp(&a.at));
    events.dedup();
    events
}

/// Pods still waiting for their storage say so in events, not in their
/// state: a `FailedMount` or `FailedAttachVolume` event marks the pod's
/// reason as a volume problem when it has no more precise one.
pub fn mark_volume_problems(instances: &mut [Instance], events: &[WorkloadEvent]) {
    for instance in instances.iter_mut() {
        let volume = events.iter().find(|event| {
            event.object == instance.name
                && matches!(event.reason.as_str(), "FailedMount" | "FailedAttachVolume")
        });
        if let Some(event) = volume {
            if matches!(instance.reason, None | Some(Reason::Other)) && !instance.ready {
                instance.reason = Some(Reason::Volume);
                instance.detail = Some(event.message.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_crash_loop_and_an_out_of_memory_kill_are_named() {
        let pod = json!({
            "metadata": {"name": "site-1"},
            "spec": {"nodeName": "n1", "containers": [{"name": "app"}]},
            "status": {
                "phase": "Running",
                "startTime": "2026-01-01T00:00:00Z",
                "conditions": [{"type": "Ready", "status": "False"}],
                "containerStatuses": [{
                    "name": "app",
                    "restartCount": 7,
                    "state": {"waiting": {"reason": "CrashLoopBackOff", "message": "back-off 5m0s restarting failed container"}},
                    "lastState": {"terminated": {"reason": "OOMKilled", "exitCode": 137, "finishedAt": "2026-01-01T00:05:00Z"}}
                }]
            }
        });
        let instance = parse_pod(&pod).unwrap();
        assert_eq!(instance.reason, Some(Reason::CrashLoop));
        assert_eq!(instance.restarts, 7);
        assert_eq!(instance.machine.as_deref(), Some("n1"));
        assert!(!instance.ready);
        let end = instance.last_termination.clone().unwrap();
        assert_eq!(end.reason, Some(Reason::OutOfMemory));
        assert_eq!(end.exit_code, Some(137));
        let diagnosis = Diagnosis {
            workload: WorkloadRef::new("c", "web", "site"),
            kind: WorkloadKind::Service,
            instances: vec![instance],
            events: Vec::new(),
            verbs: Vec::new(),
        };
        // The loop is told by how it ends: out of memory, the more precise.
        assert_eq!(diagnosis.reason(), Some(Reason::OutOfMemory));
    }

    #[test]
    fn an_image_that_cannot_be_pulled_is_named() {
        let pod = json!({
            "metadata": {"name": "site-2"},
            "status": {"phase": "Pending", "containerStatuses": [{
                "restartCount": 0,
                "state": {"waiting": {"reason": "ImagePullBackOff", "message": "Back-off pulling image \"registry.example.org/site:nope\""}}
            }]}
        });
        let instance = parse_pod(&pod).unwrap();
        assert_eq!(instance.phase, Phase::Pending);
        assert_eq!(instance.reason, Some(Reason::Image));
        assert!(instance.detail.unwrap().contains("site:nope"));
    }

    #[test]
    fn storage_problems_come_from_conditions_and_events() {
        let unschedulable = json!({
            "metadata": {"name": "db-0"},
            "status": {"phase": "Pending", "conditions": [{"type": "PodScheduled", "status": "False", "reason": "Unschedulable", "message": "0/3 nodes are available: pod has unbound immediate PersistentVolumeClaims."}]}
        });
        assert_eq!(
            parse_pod(&unschedulable).unwrap().reason,
            Some(Reason::Volume)
        );
        let mounting = json!({
            "metadata": {"name": "db-1"},
            "status": {"phase": "Pending", "containerStatuses": [{"restartCount": 0, "state": {"waiting": {"reason": "ContainerCreating"}}}]}
        });
        let mut instances = vec![parse_pod(&mounting).unwrap()];
        assert_eq!(instances[0].reason, None);
        let events = parse_events(&[
            json!({"involvedObject": {"name": "db-1"}, "type": "Warning", "reason": "FailedMount", "message": "MountVolume.SetUp failed for volume \"data\"", "lastTimestamp": "2026-01-01T00:00:02Z", "count": 4}),
            json!({"involvedObject": {"name": "db"}, "type": "Normal", "reason": "SuccessfulCreate", "message": "created pod db-1", "lastTimestamp": "2026-01-01T00:00:01Z"}),
        ]);
        assert_eq!(events[0].reason, "FailedMount", "newest first");
        assert!(events[0].warning && events[0].count == 4);
        mark_volume_problems(&mut instances, &events);
        assert_eq!(instances[0].reason, Some(Reason::Volume));
    }

    #[test]
    fn the_selector_is_sent_only_with_plain_labels() {
        let object = json!({"spec": {"selector": {"matchLabels": {"app.kubernetes.io/name": "site", "tier": "web"}}}});
        assert_eq!(
            label_selector(&object).unwrap(),
            "app.kubernetes.io/name=site,tier=web"
        );
        let sneaky = json!({"spec": {"selector": {"matchLabels": {"app": "site,role!=x"}}}});
        assert!(label_selector(&sneaky).is_err());
        let expressions = json!({"spec": {"selector": {"matchExpressions": []}}});
        assert!(matches!(
            label_selector(&expressions),
            Err(ProviderError::Unsupported(_))
        ));
    }

    /// A fake API server with one deployment, its pod, events and log, and
    /// the requests it got.
    mod against_a_fake_api {
        use super::*;
        use crate::kubernetes::KubernetesSettings;
        use axum::extract::State;
        use axum::http::{StatusCode, Uri};
        use axum::response::{IntoResponse, Response};
        use std::sync::{Arc, Mutex};

        type Asked = Arc<Mutex<Vec<String>>>;

        async fn api(State(asked): State<Asked>, uri: Uri) -> Response {
            asked.lock().unwrap().push(uri.to_string());
            let segments: Vec<&str> = uri.path().trim_matches('/').split('/').collect();
            match segments.as_slice() {
                ["apis", "apps", "v1", "namespaces", "web", "deployments", "site"] => {
                    axum::Json(json!({"spec": {"selector": {"matchLabels": {"app": "site"}}}}))
                        .into_response()
                }
                ["apis", "apps", "v1", "namespaces", _, _, _] => {
                    StatusCode::NOT_FOUND.into_response()
                }
                ["api", "v1", "namespaces", "web", "pods"] => axum::Json(json!({"items": [{
                    "metadata": {"name": "site-1"},
                    "spec": {"nodeName": "node-2", "containers": [{"name": "app"}]},
                    "status": {"phase": "Running", "containerStatuses": [{
                        "restartCount": 4,
                        "state": {"waiting": {"reason": "CrashLoopBackOff"}},
                        "lastState": {"terminated": {"reason": "OOMKilled", "exitCode": 137}}
                    }]}
                }]}))
                .into_response(),
                ["api", "v1", "namespaces", "web", "events"] => axum::Json(json!({"items": [{
                    "involvedObject": {"name": "site-1"}, "type": "Warning", "reason": "BackOff",
                    "message": "Back-off restarting failed container", "lastTimestamp": "2026-12-14T17:58:01Z", "count": 9
                }]}))
                .into_response(),
                ["api", "v1", "namespaces", "web", "pods", "site-1", "log"] => {
                    "listening\nout of memory\n".into_response()
                }
                _ => StatusCode::NOT_FOUND.into_response(),
            }
        }

        async fn serve(files: &tempfile::TempDir) -> (Kubernetes, Asked) {
            let asked: Asked = Arc::default();
            let app = axum::Router::new().fallback(api).with_state(asked.clone());
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            let token = files.path().join(format!(
                "paapeos-k8s-diagnosis-{}-{}",
                std::process::id(),
                address.port()
            ));
            std::fs::write(&token, "test-token").unwrap();
            let settings = KubernetesSettings {
                url: Some(format!("http://{address}")),
                token_file: Some(token),
                ..KubernetesSettings::default()
            };
            let kubernetes =
                Kubernetes::from_config(&settings, &crate::http::HttpSettings::default()).unwrap();
            (kubernetes, asked)
        }

        #[tokio::test]
        async fn a_deployment_is_found_and_its_pods_events_and_logs_read() {
            let files = tempfile::TempDir::with_prefix("paapeos-k8s-diagnosis-").unwrap();
            let (kubernetes, asked) = serve(&files).await;
            let site = WorkloadRef::new("cluster", "web", "site");
            let diagnosis = kubernetes.diagnose(&site).await.unwrap();
            assert_eq!(diagnosis.kind, WorkloadKind::Service);
            assert_eq!(diagnosis.instances[0].machine.as_deref(), Some("node-2"));
            assert_eq!(diagnosis.reason(), Some(Reason::OutOfMemory));
            assert_eq!(diagnosis.events[0].count, 9);
            let logs = kubernetes
                .logs(&site, LogLimits::tail(Some(30)))
                .await
                .unwrap();
            assert_eq!(logs[0].instance, "site-1");
            assert_eq!(logs[0].lines, ["listening", "out of memory"]);
            let asked = asked.lock().unwrap();
            assert!(
                asked
                    .iter()
                    .any(|uri| uri.contains("labelSelector=app%3Dsite")),
                "{asked:?}"
            );
            let log = asked.iter().find(|uri| uri.contains("/log")).unwrap();
            for bound in [
                "tailLines=30",
                "limitBytes=",
                "sinceSeconds=86400",
                "container=app",
            ] {
                assert!(log.contains(bound), "{log}");
            }
            assert!(
                asked.iter().all(|uri| !uri.contains("statefulsets")),
                "found at the first kind"
            );
        }

        #[tokio::test]
        async fn a_missing_workload_is_not_found_and_a_bad_name_sends_nothing() {
            let files = tempfile::TempDir::with_prefix("paapeos-k8s-diagnosis-").unwrap();
            let (kubernetes, asked) = serve(&files).await;
            let gone = kubernetes
                .diagnose(&WorkloadRef::new("cluster", "web", "gone"))
                .await;
            assert!(matches!(gone, Err(ProviderError::NotFound(_))));
            assert_eq!(asked.lock().unwrap().len(), 3, "one get per kind");
            let bad = kubernetes
                .diagnose(&WorkloadRef::new("cluster", "Web", "site"))
                .await;
            assert!(matches!(bad, Err(ProviderError::Invalid(_))));
            assert_eq!(asked.lock().unwrap().len(), 3);
        }
    }
}
