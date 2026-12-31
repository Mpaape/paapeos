//! Nodes, workloads (`Deployment`, `StatefulSet`, `DaemonSet`), scheduled and
//! failed jobs, storage claims, load balancers, ingresses, exposed apps and
//! Longhorn volumes from the Kubernetes API, the memory of each workload on
//! each node where the cluster has a metrics server, rolling restarts of workloads,
//! and their diagnosis: pods, why each is not running, recent events and
//! bounded logs ([`diagnostics`]).
//!
//! In neutral words (ADR 24) a namespace is a workload's scope; a
//! `Deployment` is a [`WorkloadKind::Service`], a `StatefulSet` a
//! [`WorkloadKind::Replicated`] and a `DaemonSet` a
//! [`WorkloadKind::PerMachine`]; a pod is an instance.
//!
//! Reading makes only `list` calls, paged with `continue`. The resources read
//! and the verbs needed are listed in `deploy/kubernetes/paapeos.yaml`. The one write is
//! [`WorkloadControl::restart`]: a `patch` of the pod template's
//! `kubectl.kubernetes.io/restartedAt` annotation, what `kubectl rollout
//! restart` does. It needs the `patch` verb, which the read-only role does
//! not grant (see `docs/how-to/allow-restart.md`).

use crate::http::{self, base, expect, json, secret, text, HttpSettings};
use async_trait::async_trait;
use paapeos_core::model::{
    time, App, AppSource, ClusterNode, FailedJob, Health, IngressRoute, Jobs, LoadBalancer,
    ScheduledJob, Volume, VolumeClaim, Workload, WorkloadKind, WorkloadMemory, WorkloadRef,
    WorkloadVerb,
};
use paapeos_core::ports::{
    ClusterProvider, ProviderError, ProviderResult, VolumeProvider, WorkloadControl,
};
use reqwest::Client;
use serde_json::Value;
use std::path::PathBuf;

pub mod diagnostics;
mod memory;
mod topology;
mod whereabouts;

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
    /// Read where a service without a selector sends, which the shipped role
    /// does not grant.
    pub endpoints: bool,
}

/// The Kubernetes adapter: nodes, workloads, apps from Ingress hosts, scheduled
/// jobs, claims, load balancers and Longhorn volumes, plus the workload
/// restart.
///
/// It talks to the API server directly with a service account token. Inside
/// a cluster it needs no settings; outside one, `url`, `token_file` and
/// `ca_file` say where and how.
pub struct Kubernetes {
    client: Client,
    url: String,
    token_file: PathBuf,
    discover_ingresses: bool,
    endpoints: bool,
}

impl Kubernetes {
    /// Builds the adapter from its settings and the shared `[http]` settings.
    ///
    /// Without a `url` it uses the in-cluster address, token and certificate
    /// authority of the pod's service account.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Invalid`] when the HTTP client cannot be built, for
    /// example because the CA file cannot be read.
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
            endpoints: cluster.endpoints,
        })
    }

    /// Service account tokens rotate, so the file is read on every request.
    async fn token(&self) -> ProviderResult<String> {
        secret(&self.token_file, "kubernetes token").await
    }

    /// Every object of a list, `PAGE_SIZE` at a time, following the
    /// `continue` token the API server hands out, at most `MAX_PAGES` pages.
    pub(crate) async fn list(&self, path: &str) -> ProviderResult<Vec<Value>> {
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

impl Kubernetes {
    /// Writes with `method` (`POST`, `PUT`, `PATCH` with `content_type`,
    /// `DELETE` without a body).
    pub(crate) async fn write(
        &self,
        method: reqwest::Method,
        path: &str,
        content_type: &str,
        body: Option<&Value>,
    ) -> ProviderResult<()> {
        let token = self.token().await?;
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.url))
            .bearer_auth(token);
        if let Some(body) = body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, content_type)
                .body(body.to_string());
        }
        json(request, "kubernetes").await.map(|_| ())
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
    async fn relations(&self) -> ProviderResult<Vec<paapeos_core::topology::Relation>> {
        Ok(topology::read(self).await?.relations)
    }

    async fn sight(&self) -> ProviderResult<paapeos_core::whereabouts::Sight> {
        topology::read(self).await
    }

    fn names_programs(&self) -> bool {
        true
    }

    async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>> {
        Ok(parse_nodes(&self.list("/api/v1/nodes").await?))
    }

    async fn workloads(&self) -> ProviderResult<Vec<Workload>> {
        let (deployments, statefulsets, daemonsets) = futures::try_join!(
            self.list("/apis/apps/v1/deployments"),
            self.list("/apis/apps/v1/statefulsets"),
            self.list("/apis/apps/v1/daemonsets"),
        )?;
        let mut workloads = parse_workloads(&deployments, WorkloadKind::Service);
        workloads.extend(parse_workloads(&statefulsets, WorkloadKind::Replicated));
        workloads.extend(parse_daemonsets(&daemonsets));
        workloads.sort_by(|a, b| a.scope.cmp(&b.scope).then(a.name.cmp(&b.name)));
        Ok(workloads)
    }

    async fn memory(&self) -> ProviderResult<Vec<WorkloadMemory>> {
        memory::read(self).await
    }

    async fn jobs(&self) -> ProviderResult<Jobs> {
        let (cronjobs, jobs) = futures::try_join!(
            self.list("/apis/batch/v1/cronjobs"),
            self.list("/apis/batch/v1/jobs"),
        )?;
        Ok(build_jobs(&cronjobs, &jobs))
    }

    async fn claims(&self) -> ProviderResult<Vec<VolumeClaim>> {
        Ok(parse_claims(
            &self.list("/api/v1/persistentvolumeclaims").await?,
        ))
    }

    async fn load_balancers(&self) -> ProviderResult<Vec<LoadBalancer>> {
        Ok(parse_load_balancers(&self.list("/api/v1/services").await?))
    }

    async fn ingresses(&self) -> ProviderResult<Vec<IngressRoute>> {
        Ok(parse_ingress_routes(
            &self.list("/apis/networking.k8s.io/v1/ingresses").await?,
        ))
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
///
/// # Errors
///
/// [`ProviderError::Invalid`] for a scope (namespace) or name that is not a
/// valid cluster name, and [`ProviderError::Unsupported`] for a kind this
/// adapter does not run (only services, replicated workloads and workloads
/// per machine: deployments, stateful sets and daemon sets).
///
/// # Examples
///
/// ```
/// use paapeos_core::model::{WorkloadKind, WorkloadRef};
/// use paapeos_providers::kubernetes::restart_path;
///
/// let workload = WorkloadRef::new("cluster", "media", "player");
/// assert_eq!(
///     restart_path(WorkloadKind::Service, &workload)?,
///     "/apis/apps/v1/namespaces/media/deployments/player",
/// );
/// # Ok::<(), paapeos_core::ports::ProviderError>(())
/// ```
pub fn restart_path(kind: WorkloadKind, workload: &WorkloadRef) -> ProviderResult<String> {
    let resource = resource_of(kind).ok_or_else(|| {
        ProviderError::Unsupported(format!("kubernetes: a {kind} workload cannot be restarted"))
    })?;
    Ok(format!(
        "{}/{}",
        collection_path(workload, resource)?,
        workload.name
    ))
}

/// The API resource that holds workloads of `kind`.
fn resource_of(kind: WorkloadKind) -> Option<&'static str> {
    match kind {
        WorkloadKind::Service => Some("deployments"),
        WorkloadKind::Replicated => Some("statefulsets"),
        WorkloadKind::PerMachine => Some("daemonsets"),
        _ => None,
    }
}

/// `/apis/apps/v1/namespaces/<scope>/<resource>`, after checking that the
/// scope and the name are cluster names.
fn collection_path(workload: &WorkloadRef, resource: &str) -> ProviderResult<String> {
    let namespace_ok =
        WorkloadRef::is_cluster_name(&workload.scope) && !workload.scope.contains('.');
    if !namespace_ok || !WorkloadRef::is_cluster_name(&workload.name) {
        return Err(ProviderError::Invalid(format!(
            "kubernetes: \"{}/{}\" is not a valid namespace/name",
            workload.scope, workload.name
        )));
    }
    Ok(format!(
        "/apis/apps/v1/namespaces/{}/{resource}",
        workload.scope
    ))
}

/// What this adapter can do to each workload it lists.
const VERBS: [WorkloadVerb; 3] = [
    WorkloadVerb::Restart,
    WorkloadVerb::Diagnose,
    WorkloadVerb::Logs,
];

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

/// Reads the `items` of a `/api/v1/nodes` list into cluster nodes, sorted by
/// name. Items without a name are skipped.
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

/// Reads the `items` of a deployment or stateful set list into workloads of
/// the given `kind`. Items without a namespace or name are skipped; the
/// source is left for the use case to fill.
pub fn parse_workloads(items: &[Value], kind: WorkloadKind) -> Vec<Workload> {
    items
        .iter()
        .filter_map(|item| {
            Some(Workload {
                source: String::new(),
                scope: text(item, "/metadata/namespace")?,
                name: text(item, "/metadata/name")?,
                kind,
                verbs: VERBS.to_vec(),
                rollout: rollout(item, "/status/updatedReplicas"),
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

/// `DaemonSet` workloads: one replica wanted on each node it is scheduled to.
pub fn parse_daemonsets(items: &[Value]) -> Vec<Workload> {
    items
        .iter()
        .filter_map(|item| {
            Some(Workload {
                source: String::new(),
                scope: text(item, "/metadata/namespace")?,
                name: text(item, "/metadata/name")?,
                kind: WorkloadKind::PerMachine,
                verbs: VERBS.to_vec(),
                rollout: rollout(item, "/status/updatedNumberScheduled"),
                ready: number(item, "/status/numberReady").unwrap_or(0),
                desired: number(item, "/status/desiredNumberScheduled").unwrap_or(0),
            })
        })
        .collect()
}

/// How far the object's latest definition has rolled out: its updated
/// replicas (at `updated`), and whether its controller has seen its
/// latest generation. `None` when the cluster says neither.
#[must_use]
pub fn rollout(item: &Value, updated: &str) -> Option<paapeos_core::workload::Rollout> {
    let generation = number(item, "/metadata/generation");
    let observed = number(item, "/status/observedGeneration");
    let updated = number(item, updated);
    if generation.is_none() && updated.is_none() {
        return None;
    }
    Some(paapeos_core::workload::Rollout {
        updated: updated.unwrap_or(0),
        observed: match (generation, observed) {
            (Some(generation), Some(observed)) => observed >= generation,
            (Some(_), None) => false,
            (None, _) => true,
        },
    })
}

fn number(item: &Value, pointer: &str) -> Option<u64> {
    item.pointer(pointer).and_then(Value::as_u64)
}

fn strings(item: &Value, pointer: &str) -> Vec<String> {
    item.pointer(pointer)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The `Failed` condition of a Job, when it has one that is true: (when, reason).
fn failure(job: &Value) -> Option<(Option<String>, Option<String>)> {
    job.pointer("/status/conditions")
        .and_then(Value::as_array)?
        .iter()
        .find(|condition| {
            condition.get("type").and_then(Value::as_str) == Some("Failed")
                && condition.get("status").and_then(Value::as_str) == Some("True")
        })
        .map(|condition| {
            (
                text(condition, "/lastTransitionTime"),
                text(condition, "/reason"),
            )
        })
}

/// The scheduled jobs, each with its latest failed run, and the failed runs
/// that were not followed by a success of the same scheduled job.
pub fn build_jobs(cronjobs: &[Value], jobs: &[Value]) -> Jobs {
    let mut failed: Vec<FailedJob> = jobs
        .iter()
        .filter_map(|job| {
            let (failed_at, reason) = failure(job)?;
            let owner = job
                .pointer("/metadata/ownerReferences")
                .and_then(Value::as_array)
                .and_then(|owners| {
                    owners
                        .iter()
                        .find(|owner| owner.get("kind").and_then(Value::as_str) == Some("CronJob"))
                })
                .and_then(|owner| text(owner, "/name"));
            Some(FailedJob {
                namespace: text(job, "/metadata/namespace")?,
                name: text(job, "/metadata/name")?,
                owner,
                failed_at,
                reason,
            })
        })
        .collect();
    let mut scheduled: Vec<ScheduledJob> = cronjobs
        .iter()
        .filter_map(|item| {
            let namespace = text(item, "/metadata/namespace")?;
            let name = text(item, "/metadata/name")?;
            let last_failure = failed
                .iter()
                .filter(|job| job.namespace == namespace && job.owner.as_ref() == Some(&name))
                .filter_map(|job| job.failed_at.clone())
                .max();
            let labels = item
                .pointer("/metadata/labels")
                .and_then(Value::as_object)
                .map(|labels| {
                    labels
                        .iter()
                        .filter_map(|(key, value)| {
                            value.as_str().map(|value| (key.clone(), value.to_string()))
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(ScheduledJob {
                schedule: text(item, "/spec/schedule").unwrap_or_default(),
                suspended: item
                    .pointer("/spec/suspend")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                active: item
                    .pointer("/status/active")
                    .and_then(Value::as_array)
                    .map_or(0, |active| active.len() as u64),
                last_schedule: text(item, "/status/lastScheduleTime"),
                last_success: text(item, "/status/lastSuccessfulTime"),
                last_failure,
                namespace,
                name,
                labels,
            })
        })
        .collect();
    scheduled.sort_by(|a, b| a.namespace.cmp(&b.namespace).then(a.name.cmp(&b.name)));
    // A failure a later success of the same scheduled job made up for is history.
    failed.retain(|job| {
        let success = job.owner.as_ref().and_then(|owner| {
            scheduled
                .iter()
                .find(|s| &s.name == owner && s.namespace == job.namespace)
                .and_then(|s| s.last_success.as_ref())
        });
        match (success, &job.failed_at) {
            (Some(success), Some(failed_at)) => failed_at > success,
            _ => true,
        }
    });
    failed.sort_by(|a, b| b.failed_at.cmp(&a.failed_at).then(a.name.cmp(&b.name)));
    Jobs { scheduled, failed }
}

/// Every claim, whatever its storage class.
pub fn parse_claims(items: &[Value]) -> Vec<VolumeClaim> {
    let mut claims: Vec<VolumeClaim> = items
        .iter()
        .filter_map(|item| {
            Some(VolumeClaim {
                namespace: text(item, "/metadata/namespace")?,
                name: text(item, "/metadata/name")?,
                storage_class: text(item, "/spec/storageClassName").filter(|c| !c.is_empty()),
                capacity_bytes: text(item, "/status/capacity/storage")
                    .and_then(|quantity| parse_quantity(&quantity)),
                requested_bytes: text(item, "/spec/resources/requests/storage")
                    .and_then(|quantity| parse_quantity(&quantity)),
                phase: text(item, "/status/phase").unwrap_or_default(),
                volume: text(item, "/spec/volumeName").filter(|v| !v.is_empty()),
            })
        })
        .collect();
    claims.sort_by(|a, b| a.namespace.cmp(&b.namespace).then(a.name.cmp(&b.name)));
    claims
}

/// A Kubernetes quantity (`8Gi`, `500M`, `1.5Ti`, `1024`) in bytes. `None`
/// for anything else, such as a decimal exponent or a negative number.
#[must_use]
pub fn parse_quantity(quantity: &str) -> Option<u64> {
    const SUFFIXES: [(&str, f64); 13] = [
        ("Ki", 1024.0),
        ("Mi", 1_048_576.0),
        ("Gi", 1_073_741_824.0),
        ("Ti", 1_099_511_627_776.0),
        ("Pi", 1_125_899_906_842_624.0),
        ("Ei", 1_152_921_504_606_846_976.0),
        ("k", 1e3),
        ("M", 1e6),
        ("G", 1e9),
        ("T", 1e12),
        ("P", 1e15),
        ("E", 1e18),
        ("m", 1e-3),
    ];
    let quantity = quantity.trim();
    let (number, factor) = SUFFIXES
        .iter()
        .find_map(|(suffix, factor)| {
            quantity
                .strip_suffix(suffix)
                .map(|number| (number, *factor))
        })
        .unwrap_or((quantity, 1.0));
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let bytes = number.parse::<f64>().ok()? * factor;
    // A finite, non-negative value well inside u64.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    (bytes.is_finite() && bytes < 1.8e19).then(|| bytes.round() as u64)
}

/// Services of type `LoadBalancer`, with the addresses they were given.
pub fn parse_load_balancers(items: &[Value]) -> Vec<LoadBalancer> {
    let mut balancers: Vec<LoadBalancer> = items
        .iter()
        .filter(|item| text(item, "/spec/type").as_deref() == Some("LoadBalancer"))
        .filter_map(|item| {
            Some(LoadBalancer {
                namespace: text(item, "/metadata/namespace")?,
                name: text(item, "/metadata/name")?,
                addresses: ingress_addresses(item),
                ports: item
                    .pointer("/spec/ports")
                    .and_then(Value::as_array)
                    .map(|ports| {
                        ports
                            .iter()
                            .filter_map(|port| {
                                let number = port.get("port").and_then(Value::as_u64)?;
                                let protocol =
                                    text(port, "/protocol").unwrap_or_else(|| "TCP".to_string());
                                Some(format!("{number}/{protocol}"))
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            })
        })
        .collect();
    balancers.sort_by(|a, b| a.namespace.cmp(&b.namespace).then(a.name.cmp(&b.name)));
    balancers
}

/// The addresses under `status.loadBalancer.ingress`: an IP or a host name.
fn ingress_addresses(item: &Value) -> Vec<String> {
    let mut addresses: Vec<String> = item
        .pointer("/status/loadBalancer/ingress")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| text(entry, "/ip").or_else(|| text(entry, "/hostname")))
                .collect()
        })
        .unwrap_or_default();
    addresses.sort();
    addresses.dedup();
    addresses
}

/// Whether `ingress` answers for `host` over TLS. An entry without hosts is of
/// all of them, and `*.example.org` is of every name with one label more.
fn has_tls(ingress: &Value, host: &str) -> bool {
    let is_it = |own: &str| {
        let under = own
            .strip_prefix("*.")
            .zip(host.split_once('.').map(|(_, rest)| rest));
        own.eq_ignore_ascii_case(host) || under.is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
    };
    let entries = ingress.pointer("/spec/tls").and_then(Value::as_array);
    entries.into_iter().flatten().any(|entry| {
        let hosts = strings(entry, "/hosts");
        hosts.is_empty() || hosts.iter().any(|own| is_it(own))
    })
}

/// Every Ingress, with its hosts and whether all of them have TLS.
pub fn parse_ingress_routes(items: &[Value]) -> Vec<IngressRoute> {
    let mut routes: Vec<IngressRoute> = items
        .iter()
        .filter_map(|item| {
            let mut hosts: Vec<String> = item
                .pointer("/spec/rules")
                .and_then(Value::as_array)
                .map(|rules| {
                    rules
                        .iter()
                        .filter_map(|rule| text(rule, "/host"))
                        .collect()
                })
                .unwrap_or_default();
            hosts.sort();
            hosts.dedup();
            let tls_hosts: Vec<String> = item
                .pointer("/spec/tls")
                .and_then(Value::as_array)
                .map(|entries| {
                    entries
                        .iter()
                        .flat_map(|entry| strings(entry, "/hosts"))
                        .collect()
                })
                .unwrap_or_default();
            Some(IngressRoute {
                namespace: text(item, "/metadata/namespace")?,
                name: text(item, "/metadata/name")?,
                class: text(item, "/spec/ingressClassName"),
                tls: !hosts.is_empty() && hosts.iter().all(|host| tls_hosts.contains(host)),
                addresses: ingress_addresses(item),
                hosts,
            })
        })
        .collect();
    routes.sort_by(|a, b| a.namespace.cmp(&b.namespace).then(a.name.cmp(&b.name)));
    routes
}

/// One app per Ingress host. HTTPS when the host has a TLS entry.
pub fn parse_ingresses(items: &[Value]) -> Vec<App> {
    let mut apps: Vec<App> = Vec::new();
    for item in items {
        let rules = item
            .pointer("/spec/rules")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for host in rules
            .iter()
            .filter_map(|rule| rule.get("host").and_then(Value::as_str))
        {
            let scheme = if has_tls(item, host) { "https" } else { "http" };
            apps.push(App {
                place: None,
                name: host.to_string(),
                url: format!("{scheme}://{host}"),
                category: text(item, "/metadata/namespace").unwrap_or_default(),
                source: AppSource::Discovered,
                health: Health::Unknown,
                sign_in: None,
                found: Default::default(),
                checked_at: None,
            });
        }
    }
    apps.sort_by(|a, b| a.name.cmp(&b.name));
    apps.dedup_by(|a, b| a.name == b.name);
    apps
}

/// Reads the `items` of a Longhorn `volumes.longhorn.io` list into volumes,
/// sorted by name.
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
        let workloads = parse_workloads(&items, WorkloadKind::Service);
        assert_eq!((workloads[0].ready, workloads[0].desired), (1, 2));
        assert_eq!(workloads[0].rollout, None, "the cluster said nothing of it");
        // Right after a restart: the old replicas are all ready, but none is
        // updated yet and the controller has not seen the new generation.
        let restarting = vec![json!({
            "metadata": {"namespace": "web", "name": "site", "generation": 8},
            "spec": {"replicas": 2},
            "status": {"readyReplicas": 2, "updatedReplicas": 0, "observedGeneration": 7}
        })];
        let workload = &parse_workloads(&restarting, WorkloadKind::Service)[0];
        assert!(!workload.rolled_out());
        let done = vec![json!({
            "metadata": {"namespace": "web", "name": "site", "generation": 8},
            "spec": {"replicas": 2},
            "status": {"readyReplicas": 2, "updatedReplicas": 2, "observedGeneration": 8}
        })];
        assert!(parse_workloads(&done, WorkloadKind::Service)[0].rolled_out());
        assert_eq!(workloads[0].scope, "web");
        assert!(workloads[0].can(WorkloadVerb::Restart) && workloads[0].can(WorkloadVerb::Logs));
    }

    #[test]
    fn a_restart_patches_the_workload_of_its_kind() {
        let workload: WorkloadRef = "cluster/web/site".parse().unwrap();
        assert_eq!(
            restart_path(WorkloadKind::Service, &workload).unwrap(),
            "/apis/apps/v1/namespaces/web/deployments/site"
        );
        assert_eq!(
            restart_path(WorkloadKind::PerMachine, &workload).unwrap(),
            "/apis/apps/v1/namespaces/web/daemonsets/site"
        );
        let sneaky = WorkloadRef::new("cluster", "web", "site?dryRun=All");
        assert!(restart_path(WorkloadKind::Replicated, &sneaky).is_err());
        let upper = WorkloadRef::new("cluster", "Web", "site");
        assert!(restart_path(WorkloadKind::Replicated, &upper).is_err());
        assert!(matches!(
            restart_path(WorkloadKind::Unit, &workload),
            Err(ProviderError::Unsupported(_))
        ));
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

    fn fixture(name: &str) -> Vec<Value> {
        let path = format!(
            "{}/tests/fixtures/kubernetes/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let body: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        expect(body.get("items"), "kubernetes", "items")
            .unwrap()
            .clone()
    }

    #[test]
    fn daemonsets_count_their_scheduled_nodes() {
        let workloads = parse_daemonsets(&fixture("daemonsets"));
        assert_eq!(workloads.len(), 2);
        assert_eq!(workloads[0].kind, WorkloadKind::PerMachine);
        assert_eq!((workloads[0].ready, workloads[0].desired), (3, 3));
        assert_eq!(workloads[1].health(), Health::Degraded);
    }

    #[test]
    fn scheduled_jobs_carry_their_latest_failure() {
        let jobs = build_jobs(&fixture("cronjobs"), &fixture("jobs"));
        let names: Vec<&str> = jobs.scheduled.iter().map(|j| j.name.as_str()).collect();
        assert_eq!(names, vec!["db-backup", "snapshot", "report"]);
        let backup = &jobs.scheduled[0];
        assert_eq!(backup.schedule, "0 3 * * *");
        assert_eq!(backup.last_failure.as_deref(), Some("2026-01-10T03:02:00Z"));
        assert_eq!(backup.health(), Health::Down);
        let snapshot = &jobs.scheduled[1];
        assert_eq!(snapshot.active, 1);
        assert_eq!(snapshot.health(), Health::Up, "an old failure is history");
        assert!(jobs.scheduled[2].suspended);
        let failed: Vec<&str> = jobs.failed.iter().map(|j| j.name.as_str()).collect();
        assert_eq!(failed, vec!["db-backup-29001", "migrate"]);
        assert_eq!(jobs.failed[0].owner.as_deref(), Some("db-backup"));
        assert_eq!(
            jobs.failed[0].reason.as_deref(),
            Some("BackoffLimitExceeded")
        );
        assert_eq!(jobs.failed[1].owner, None);
    }

    #[test]
    fn claims_of_every_storage_class_are_listed() {
        let claims = parse_claims(&fixture("pvcs"));
        assert_eq!(claims.len(), 3);
        assert_eq!(claims[0].name, "data");
        assert_eq!(claims[0].storage_class.as_deref(), Some("nfs"));
        assert_eq!(claims[0].capacity_bytes, Some(50 * 1024 * 1024 * 1024));
        assert_eq!(claims[1].storage_class.as_deref(), Some("local-path"));
        assert_eq!(claims[2].phase, "Pending");
        assert_eq!(claims[2].capacity_bytes, None);
        assert_eq!(claims[2].requested_bytes, Some(500_000_000));
        assert_eq!(claims[2].health(), Health::Degraded);
    }

    #[test]
    fn quantities_are_read_in_bytes() {
        assert_eq!(parse_quantity("8Gi"), Some(8_589_934_592));
        assert_eq!(parse_quantity("1.5Ki"), Some(1536));
        assert_eq!(parse_quantity("2G"), Some(2_000_000_000));
        assert_eq!(parse_quantity("1024"), Some(1024));
        assert_eq!(parse_quantity("1e3"), None);
        assert_eq!(parse_quantity("-1Gi"), None);
        assert_eq!(parse_quantity("Gi"), None);
    }

    #[test]
    fn only_load_balancer_services_are_listed() {
        let balancers = parse_load_balancers(&fixture("services"));
        assert_eq!(balancers.len(), 2);
        assert_eq!(balancers[0].name, "dns");
        assert_eq!(balancers[0].addresses, vec!["10.0.0.53"]);
        assert_eq!(balancers[0].ports, vec!["53/UDP", "53/TCP"]);
        assert_eq!(balancers[1].addresses, Vec::<String>::new());
        assert_eq!(balancers[1].health(), Health::Degraded);
    }

    #[test]
    fn ingresses_say_whether_every_host_has_tls() {
        let routes = parse_ingress_routes(&fixture("ingresses"));
        assert_eq!(routes.len(), 2);
        assert_eq!(routes[0].hosts, vec!["git.homelab.example"]);
        assert!(routes[0].tls);
        assert_eq!(routes[0].class.as_deref(), Some("traefik"));
        assert_eq!(routes[0].addresses, vec!["10.0.0.200"]);
        assert!(!routes[1].tls, "one of its hosts has no certificate");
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
