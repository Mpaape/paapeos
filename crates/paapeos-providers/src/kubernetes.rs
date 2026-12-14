//! Nodes, workloads, exposed apps and Longhorn volumes from the Kubernetes API,
//! and rolling restarts of workloads.
//!
//! Reading makes only `get` and `list` calls. The one write is
//! [`WorkloadControl::restart`]: a `patch` of the pod template's
//! `kubectl.kubernetes.io/restartedAt` annotation, what `kubectl rollout
//! restart` does. It needs the `patch` verb, which the read-only role does
//! not grant (see `docs/deploy.md`).

use crate::http::{self, base, expect, json, secret, text, HttpSettings};
use async_trait::async_trait;
use paapeos_core::model::{
    time, App, AppSource, ClusterNode, Health, Volume, Workload, WorkloadKind, WorkloadRef,
};
use paapeos_core::ports::{
    ClusterProvider, ProviderError, ProviderResult, VolumeProvider, WorkloadControl,
};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

const IN_CLUSTER_URL: &str = "https://kubernetes.default.svc";
const IN_CLUSTER_TOKEN: &str = "/var/run/secrets/kubernetes.io/serviceaccount/token";
const IN_CLUSTER_CA: &str = "/var/run/secrets/kubernetes.io/serviceaccount/ca.crt";
const ROLE_PREFIX: &str = "node-role.kubernetes.io/";

/// Where the cluster's API is and how to authenticate to it.
#[derive(Debug, Clone, Default)]
pub struct KubernetesSettings {
    /// API server URL. Defaults to the in-cluster address.
    pub url: Option<String>,
    /// Defaults to the service account token mounted in the pod.
    pub token_file: Option<PathBuf>,
    /// Defaults to the cluster CA mounted in the pod.
    pub ca_file: Option<PathBuf>,
    /// List Ingress hosts as apps.
    pub discover_ingresses: bool,
    /// Read Longhorn volumes for the storage module.
    pub longhorn: bool,
}

pub struct Kubernetes {
    client: Client,
    url: String,
    token_file: PathBuf,
    discover_ingresses: bool,
}

impl Kubernetes {
    pub fn from_config(
        cluster: &KubernetesSettings,
        http_config: &HttpSettings,
    ) -> ProviderResult<Kubernetes> {
        // Outside a cluster (explicit URL) the CA comes from `ca_file` or the system roots.
        let ca_file = match (&cluster.ca_file, &cluster.url) {
            (Some(path), _) => Some(path.clone()),
            (None, None) => Some(PathBuf::from(IN_CLUSTER_CA)),
            (None, Some(_)) => None,
        };
        Ok(Kubernetes {
            client: http::client(http_config, ca_file.as_ref())?,
            url: base(cluster.url.as_deref().unwrap_or(IN_CLUSTER_URL)),
            token_file: cluster
                .token_file
                .clone()
                .unwrap_or_else(|| PathBuf::from(IN_CLUSTER_TOKEN)),
            discover_ingresses: cluster.discover_ingresses,
        })
    }

    /// Service account tokens rotate, so the file is read on every request.
    async fn token(&self) -> ProviderResult<String> {
        secret(&self.token_file, "kubernetes token").await
    }

    /// Every object of a list, [`PAGE_SIZE`] at a time, following the
    /// `continue` token the API server hands out, at most [`MAX_PAGES`] pages.
    async fn list(&self, path: &str) -> ProviderResult<Vec<Value>> {
        let token = self.token().await?;
        let mut items: Vec<Value> = Vec::new();
        let mut next: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut request = self
                .client
                .get(format!("{}{path}", self.url))
                .query(&[("limit", PAGE_SIZE)])
                .bearer_auth(&token);
            if let Some(token) = &next {
                request = request.query(&[("continue", token)]);
            }
            let body = json(request, "kubernetes").await?;
            items.extend(
                expect(body.get("items"), "kubernetes", "items")?
                    .iter()
                    .cloned(),
            );
            next = continue_token(&body);
            if next.is_none() {
                break;
            }
        }
        Ok(items)
    }
}

/// Objects asked per page of a list.
const PAGE_SIZE: u32 = 500;
/// Most pages read of one list: 25 000 objects.
const MAX_PAGES: usize = 50;

/// The token for the next page of a list, when there is one.
#[must_use]
pub fn continue_token(body: &Value) -> Option<String> {
    text(body, "/metadata/continue").filter(|token| !token.is_empty())
}

#[async_trait]
impl ClusterProvider for Kubernetes {
    async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>> {
        Ok(parse_nodes(&self.list("/api/v1/nodes").await?))
    }

    async fn workloads(&self) -> ProviderResult<Vec<Workload>> {
        let (deployments, statefulsets) = futures::try_join!(
            self.list("/apis/apps/v1/deployments"),
            self.list("/apis/apps/v1/statefulsets"),
        )?;
        let mut workloads = parse_workloads(&deployments, "Deployment");
        workloads.extend(parse_workloads(&statefulsets, "StatefulSet"));
        workloads.sort_by(|a, b| a.namespace.cmp(&b.namespace).then(a.name.cmp(&b.name)));
        Ok(workloads)
    }

    async fn exposed_apps(&self) -> ProviderResult<Vec<App>> {
        if !self.discover_ingresses {
            return Ok(Vec::new());
        }
        Ok(parse_ingresses(
            &self.list("/apis/networking.k8s.io/v1/ingresses").await?,
        ))
    }
}

#[async_trait]
impl WorkloadControl for Kubernetes {
    async fn restart(&self, kind: WorkloadKind, workload: &WorkloadRef) -> ProviderResult<()> {
        let path = restart_path(kind, workload)?;
        let token = self.token().await?;
        let request = self
            .client
            .patch(format!("{}{path}", self.url))
            .bearer_auth(token)
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/strategic-merge-patch+json",
            )
            .body(restart_patch(&time::rfc3339(time::now_unix())).to_string());
        json(request, "kubernetes").await.map(|_| ())
    }
}

/// The API path of a workload, refusing names that are not cluster names so
/// nothing but a name ends up in the path.
pub fn restart_path(kind: WorkloadKind, workload: &WorkloadRef) -> ProviderResult<String> {
    if !workload.is_valid() {
        return Err(ProviderError::Invalid(format!(
            "kubernetes: \"{workload}\" is not a valid namespace/name"
        )));
    }
    let resource = match kind {
        WorkloadKind::Deployment => "deployments",
        WorkloadKind::StatefulSet => "statefulsets",
        WorkloadKind::DaemonSet => "daemonsets",
        _ => {
            return Err(ProviderError::Unsupported(format!(
                "kubernetes: {kind} cannot be restarted"
            )))
        }
    };
    Ok(format!(
        "/apis/apps/v1/namespaces/{}/{resource}/{}",
        workload.namespace, workload.name
    ))
}

/// The patch `kubectl rollout restart` sends: a new value for the pod
/// template's `restartedAt` annotation makes the controller replace every
/// pod, one at a time.
pub fn restart_patch(at: &str) -> Value {
    serde_json::json!({
        "spec": { "template": { "metadata": { "annotations": {
            "kubectl.kubernetes.io/restartedAt": at
        } } } }
    })
}

#[async_trait]
impl VolumeProvider for Kubernetes {
    async fn volumes(&self) -> ProviderResult<Vec<Volume>> {
        Ok(parse_longhorn_volumes(
            &self.list("/apis/longhorn.io/v1beta2/volumes").await?,
        ))
    }
}

pub fn parse_nodes(items: &[Value]) -> Vec<ClusterNode> {
    let mut nodes: Vec<ClusterNode> = items
        .iter()
        .filter_map(|item| {
            let ready = item
                .pointer("/status/conditions")
                .and_then(Value::as_array)
                .map(|conditions| {
                    conditions.iter().any(|condition| {
                        condition.get("type").and_then(Value::as_str) == Some("Ready")
                            && condition.get("status").and_then(Value::as_str) == Some("True")
                    })
                })
                .unwrap_or(false);
            let mut roles: Vec<String> = item
                .pointer("/metadata/labels")
                .and_then(Value::as_object)
                .map(|labels| {
                    labels
                        .keys()
                        .filter_map(|key| key.strip_prefix(ROLE_PREFIX))
                        .filter(|role| !role.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            roles.sort();
            Some(ClusterNode {
                name: text(item, "/metadata/name")?,
                ready,
                roles,
                version: text(item, "/status/nodeInfo/kubeletVersion").unwrap_or_default(),
            })
        })
        .collect();
    nodes.sort_by(|a, b| a.name.cmp(&b.name));
    nodes
}

pub fn parse_workloads(items: &[Value], kind: &str) -> Vec<Workload> {
    items
        .iter()
        .filter_map(|item| {
            Some(Workload {
                namespace: text(item, "/metadata/namespace")?,
                name: text(item, "/metadata/name")?,
                kind: kind.to_string(),
                ready: item
                    .pointer("/status/readyReplicas")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                desired: item
                    .pointer("/spec/replicas")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            })
        })
        .collect()
}

/// One app per Ingress host. HTTPS when the host has a TLS entry.
pub fn parse_ingresses(items: &[Value]) -> Vec<App> {
    let mut apps: Vec<App> = Vec::new();
    for item in items {
        let tls_hosts: Vec<&str> = item
            .pointer("/spec/tls")
            .and_then(Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| entry.get("hosts").and_then(Value::as_array))
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect()
            })
            .unwrap_or_default();
        let rules = item
            .pointer("/spec/rules")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for host in rules
            .iter()
            .filter_map(|rule| rule.get("host").and_then(Value::as_str))
        {
            let scheme = if tls_hosts.contains(&host) {
                "https"
            } else {
                "http"
            };
            apps.push(App {
                name: host.to_string(),
                url: format!("{scheme}://{host}"),
                category: text(item, "/metadata/namespace").unwrap_or_default(),
                source: AppSource::Discovered,
                health: Health::Unknown,
            });
        }
    }
    apps.sort_by(|a, b| a.name.cmp(&b.name));
    apps.dedup_by(|a, b| a.name == b.name);
    apps
}

pub fn parse_longhorn_volumes(items: &[Value]) -> Vec<Volume> {
    let mut volumes: Vec<Volume> = items
        .iter()
        .filter_map(|item| {
            Some(Volume {
                name: text(item, "/metadata/name")?,
                namespace: text(item, "/status/kubernetesStatus/namespace")
                    .filter(|s| !s.is_empty()),
                claim: text(item, "/status/kubernetesStatus/pvcName").filter(|s| !s.is_empty()),
                size_bytes: text(item, "/spec/size").and_then(|size| size.parse::<u64>().ok()),
                state: text(item, "/status/state").unwrap_or_default(),
                robustness: text(item, "/status/robustness").unwrap_or_default(),
                replicas: item
                    .pointer("/spec/numberOfReplicas")
                    .and_then(Value::as_u64),
            })
        })
        .collect();
    volumes.sort_by(|a, b| a.namespace.cmp(&b.namespace).then(a.claim.cmp(&b.claim)));
    volumes
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_node_readiness_and_roles() {
        let items = vec![
            json!({
                "metadata": {"name": "n1", "labels": {"node-role.kubernetes.io/control-plane": "true", "node-role.kubernetes.io/etcd": "true", "kubernetes.io/os": "linux"}},
                "status": {"conditions": [{"type": "MemoryPressure", "status": "False"}, {"type": "Ready", "status": "True"}], "nodeInfo": {"kubeletVersion": "v1.35.0"}}
            }),
            json!({
                "metadata": {"name": "n0"},
                "status": {"conditions": [{"type": "Ready", "status": "Unknown"}]}
            }),
        ];
        let nodes = parse_nodes(&items);
        assert_eq!(nodes[0].name, "n0");
        assert!(!nodes[0].ready);
        assert!(nodes[1].ready);
        assert_eq!(nodes[1].roles, vec!["control-plane", "etcd"]);
        assert_eq!(nodes[1].version, "v1.35.0");
    }

    #[test]
    fn reads_workload_replicas() {
        let items = vec![
            json!({"metadata": {"namespace": "web", "name": "site"}, "spec": {"replicas": 2}, "status": {"readyReplicas": 1}}),
        ];
        let workloads = parse_workloads(&items, "Deployment");
        assert_eq!((workloads[0].ready, workloads[0].desired), (1, 2));
    }

    #[test]
    fn a_restart_patches_the_workload_of_its_kind() {
        let workload: WorkloadRef = "web/site".parse().unwrap();
        assert_eq!(
            restart_path(WorkloadKind::Deployment, &workload).unwrap(),
            "/apis/apps/v1/namespaces/web/deployments/site"
        );
        assert_eq!(
            restart_path(WorkloadKind::DaemonSet, &workload).unwrap(),
            "/apis/apps/v1/namespaces/web/daemonsets/site"
        );
        let sneaky = WorkloadRef {
            namespace: "web".to_string(),
            name: "site?dryRun=All".to_string(),
        };
        assert!(restart_path(WorkloadKind::StatefulSet, &sneaky).is_err());
        let patch = restart_patch("2026-01-01T00:00:00Z");
        assert_eq!(
            patch["spec"]["template"]["metadata"]["annotations"]
                ["kubectl.kubernetes.io/restartedAt"],
            "2026-01-01T00:00:00Z"
        );
    }

    #[test]
    fn ingress_hosts_become_apps_with_the_right_scheme() {
        let items = vec![json!({
            "metadata": {"namespace": "web", "name": "site"},
            "spec": {"tls": [{"hosts": ["secure.example.test"]}], "rules": [{"host": "secure.example.test"}, {"host": "plain.example.test"}, {"http": {}}]}
        })];
        let apps = parse_ingresses(&items);
        let urls: Vec<&str> = apps.iter().map(|a| a.url.as_str()).collect();
        assert_eq!(
            urls,
            vec!["http://plain.example.test", "https://secure.example.test"]
        );
        assert_eq!(
            apps[0].health,
            Health::Unknown,
            "health is decided by the prober"
        );
    }

    #[test]
    fn reads_longhorn_volumes() {
        let items = vec![json!({
            "metadata": {"name": "pvc-1"},
            "spec": {"size": "8589934592", "numberOfReplicas": 2},
            "status": {"state": "attached", "robustness": "healthy", "kubernetesStatus": {"namespace": "monitoring", "pvcName": "data"}}
        })];
        let volumes = parse_longhorn_volumes(&items);
        assert_eq!(volumes[0].size_bytes, Some(8_589_934_592));
        assert_eq!(volumes[0].claim.as_deref(), Some("data"));
        assert_eq!(volumes[0].replicas, Some(2));
    }

    #[test]
    fn a_list_goes_on_while_the_server_hands_out_a_continue_token() {
        assert_eq!(
            continue_token(&json!({"metadata": {"continue": "abc"}, "items": []})).as_deref(),
            Some("abc")
        );
        assert_eq!(
            continue_token(&json!({"metadata": {"continue": ""}, "items": []})),
            None
        );
        assert_eq!(continue_token(&json!({"items": []})), None);
    }
}
