//! Nodes, workloads, exposed apps and Longhorn volumes from the Kubernetes API.
//!
//! Read-only: only `get` and `list` calls are made.

use crate::http::{self, base, json, text, HttpSettings};
use async_trait::async_trait;
use paapeos_core::model::{App, AppSource, ClusterNode, Health, Volume, Workload};
use paapeos_core::ports::{ClusterProvider, ProviderError, ProviderResult, VolumeProvider};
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
    async fn list(&self, path: &str) -> ProviderResult<Vec<Value>> {
        let token = tokio::fs::read_to_string(&self.token_file)
            .await
            .map_err(|error| {
                ProviderError::Invalid(format!(
                    "kubernetes: cannot read token {}: {error}",
                    self.token_file.display()
                ))
            })?;
        let request = self
            .client
            .get(format!("{}{path}", self.url))
            .bearer_auth(token.trim());
        let body = json(request, "kubernetes").await?;
        Ok(body
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }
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
                size_bytes: text(item, "/spec/size").and_then(|size| size.parse::<f64>().ok()),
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
        assert_eq!(volumes[0].size_bytes, Some(8_589_934_592.0));
        assert_eq!(volumes[0].claim.as_deref(), Some("data"));
        assert_eq!(volumes[0].replicas, Some(2));
    }
}
