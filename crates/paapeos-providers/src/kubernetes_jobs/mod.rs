//! The machine pool's cluster runner: the server runs attempts as
//! Kubernetes `Job`s, and the cluster's nodes are machines of the pool
//! without an agent (ADR 9, "The orchestrator is a means"). It implements
//! the kernel's [`TaskRunner`] port; nothing outside this module knows it
//! is Kubernetes.
//!
//! paapeOS decides, Kubernetes executes:
//!
//! - every attempt is one `Job`, `paapeos-<task>-<generation>`, pinned to
//!   the node the scheduler chose by a **required** node affinity on the
//!   node's name, never a preference;
//! - Kubernetes never retries (`backoffLimit: 0`, `restartPolicy: Never`):
//!   retries belong to the scheduler, which knows the task's policy;
//! - requests equal limits, from the task's requirements, so the node
//!   admits the attempt for what was reserved and holds it to that;
//! - a Job is created **suspended** and only released once its `Secret`
//!   is in place; one that could not be prepared never runs, and is
//!   deleted;
//! - its `activeDeadlineSeconds` is the attempt's lease: pushed one lease
//!   ahead while the server lists it, never past the task's own time limit.
//!   A Job the server stops listing (server down, cluster unreachable) is
//!   stopped by the cluster itself, as an agent kills an attempt whose
//!   lease ran out, and before the server's own lease of it runs out;
//! - [`TaskRunner::attempts`] reports every Job and pod with the runner's
//!   labels, pending ones included, so the server reconciles them with its
//!   store and stops what is not current. An outcome is reported only once
//!   it is certain (see the `status` module).
//!
//! Sensitive values go in a `Secret` of the attempt, owned by its Job;
//! secrets by reference are read by the node from the operator's `Secret`
//! (`[pool.kubernetes] secret`), and the runner redacts their values from
//! the output it hands to the server, as the agent does.
//!
//! The resources and verbs it needs are in
//! `deploy/kubernetes/pool-jobs.yaml`.

mod manifest;
mod nodes;
mod status;
#[cfg(test)]
mod tests;
mod text;

use crate::http::{self, base, HttpSettings};
use crate::kubernetes::continue_token;
use async_trait::async_trait;
use paapeos_core::model::{time, WorkloadRef};
use paapeos_core::pool::{AttemptKey, AttemptRef, LogChunk, Machine, RunnerKind, Task};
use paapeos_core::ports::{ProviderError, ProviderResult, RunnerNode, RunnerState, TaskRunner};
use reqwest::{Client, Method};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Mutex;

pub use nodes::NODE_LABEL;

const IN_CLUSTER_URL: &str = "https://kubernetes.default.svc";
const IN_CLUSTER_TOKEN: &str = "/var/run/secrets/kubernetes.io/serviceaccount/token";
const IN_CLUSTER_CA: &str = "/var/run/secrets/kubernetes.io/serviceaccount/ca.crt";
/// The name errors start with.
const PROVIDER: &str = "kubernetes jobs";
/// Objects asked per page of a list.
const PAGE_SIZE: u32 = 500;
/// Most pages read of one list. A list longer than that is an error, never
/// a shorter list: an attempt missing from it would read as gone.
const MAX_PAGES: usize = 50;
/// Most bytes of a pod's log read at once.
const LOG_READ_BYTES: usize = 512 * 1024;
const MERGE_PATCH: &str = "application/merge-patch+json";
const JSON: &str = "application/json";

/// A toleration of the runner's pods, as Kubernetes writes one.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Toleration {
    /// The taint's key; every key when empty, with `operator = "Exists"`.
    #[serde(default)]
    pub key: Option<String>,
    /// `Equal` (the default) or `Exists`.
    #[serde(default)]
    pub operator: Option<String>,
    /// The taint's value, for `Equal`.
    #[serde(default)]
    pub value: Option<String>,
    /// `NoSchedule`, `PreferNoSchedule` or `NoExecute`; every effect when
    /// empty.
    #[serde(default)]
    pub effect: Option<String>,
    /// For `NoExecute`: how long the pod stays after the taint appears.
    #[serde(default)]
    pub toleration_seconds: Option<i64>,
}

/// The `[pool.kubernetes]` table: whether the server runs attempts on a
/// Kubernetes cluster, and how. Off by default.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct JobRunnerSettings {
    /// Whether the cluster's nodes join the pool and run attempts.
    pub enabled: bool,
    /// The namespace of the attempts' Jobs, pods and Secrets.
    pub namespace: String,
    /// A label selector of the nodes offered to the pool; every node when
    /// not given.
    pub node_selector: Option<String>,
    /// Tolerations of the attempts' pods. A node with a taint that keeps
    /// pods away (`NoSchedule`, `NoExecute`) and is not tolerated here
    /// offers nothing.
    pub tolerations: Vec<Toleration>,
    /// The operator's `Secret`, in `namespace`, that holds the values of
    /// the secrets tasks name, one key per secret. Without it, a task that
    /// names a secret is refused.
    pub secret: Option<String>,
    /// How long an attempt's Job may wait to run (an image to pull, a node
    /// that does not admit it) before it is stopped and the attempt ends.
    pub pending_seconds: u64,
    /// The extended resources that are GPUs.
    pub gpu_resources: Vec<String>,
    /// Whether to read the load of the nodes from the cluster's metrics
    /// API, when it serves one.
    pub metrics: bool,
    /// The API server's URL; the in-cluster address by default.
    pub url: Option<String>,
    /// The token to send; the pod's service account token by default.
    pub token_file: Option<PathBuf>,
    /// The certificate authority of the API server; the pod's by default
    /// in the cluster, the system's with a `url`.
    pub ca_file: Option<PathBuf>,
}

impl Default for JobRunnerSettings {
    fn default() -> Self {
        JobRunnerSettings {
            enabled: false,
            namespace: "paapeos-tasks".to_string(),
            node_selector: None,
            tolerations: Vec::new(),
            secret: None,
            pending_seconds: 600,
            gpu_resources: vec!["nvidia.com/gpu".to_string(), "amd.com/gpu".to_string()],
            metrics: true,
            url: None,
            token_file: None,
            ca_file: None,
        }
    }
}

fn is_dns_label(text: &str) -> bool {
    WorkloadRef::is_cluster_name(text) && text.len() <= 63 && !text.contains('.')
}

impl JobRunnerSettings {
    /// Checks every rule: a valid namespace and secret name, tolerations
    /// Kubernetes accepts, a sane pending time, GPU resources with a
    /// domain.
    ///
    /// # Errors
    ///
    /// A sentence naming the key that breaks a rule.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_providers::kubernetes_jobs::JobRunnerSettings;
    ///
    /// assert!(JobRunnerSettings::default().validate().is_ok());
    /// let bad = JobRunnerSettings { namespace: "Tasks!".into(), ..JobRunnerSettings::default() };
    /// assert!(bad.validate().is_err());
    /// ```
    pub fn validate(&self) -> Result<(), String> {
        if !is_dns_label(&self.namespace) {
            return Err(format!(
                "[pool.kubernetes] namespace \"{}\" is not a valid namespace",
                self.namespace
            ));
        }
        if let Some(secret) = &self.secret {
            if !WorkloadRef::is_cluster_name(secret) {
                return Err(format!(
                    "[pool.kubernetes] secret \"{secret}\" is not a valid Secret name"
                ));
            }
        }
        if let Some(selector) = &self.node_selector {
            if selector.trim().is_empty()
                || selector.len() > 1024
                || selector.chars().any(char::is_control)
            {
                return Err("[pool.kubernetes] node_selector is not a label selector".into());
            }
        }
        if !(10..=86_400).contains(&self.pending_seconds) {
            return Err("[pool.kubernetes] pending_seconds must be from 10 to 86400".into());
        }
        if self.tolerations.len() > 32 {
            return Err("[pool.kubernetes] has more than 32 tolerations".into());
        }
        for (index, toleration) in self.tolerations.iter().enumerate() {
            toleration
                .validate()
                .map_err(|rule| format!("[pool.kubernetes] tolerations[{index}]: {rule}"))?;
        }
        for resource in &self.gpu_resources {
            let valid = resource.split_once('/').is_some_and(|(domain, name)| {
                WorkloadRef::is_cluster_name(domain) && WorkloadRef::is_cluster_name(name)
            });
            if !valid {
                return Err(format!(
                    "[pool.kubernetes] gpu_resources: \"{resource}\" is not a resource such as \"nvidia.com/gpu\""
                ));
            }
        }
        Ok(())
    }
}

impl Toleration {
    fn validate(&self) -> Result<(), String> {
        let operator = self.operator.as_deref().unwrap_or("Equal");
        if !matches!(operator, "Equal" | "Exists") {
            return Err(format!("operator \"{operator}\" is not Equal or Exists"));
        }
        if operator == "Exists" && self.value.is_some() {
            return Err("a value with operator Exists".into());
        }
        if self.key.as_deref().unwrap_or("").is_empty() && operator != "Exists" {
            return Err("an empty key needs operator Exists".into());
        }
        if let Some(effect) = &self.effect {
            if !matches!(
                effect.as_str(),
                "NoSchedule" | "PreferNoSchedule" | "NoExecute"
            ) {
                return Err(format!("effect \"{effect}\" is not one Kubernetes knows"));
            }
        }
        if self.toleration_seconds.is_some() && self.effect.as_deref() != Some("NoExecute") {
            return Err("toleration_seconds needs effect NoExecute".into());
        }
        for text in [&self.key, &self.value].into_iter().flatten() {
            if text.len() > 316 || text.chars().any(|c| c.is_control() || c == ' ') {
                return Err(format!("\"{text}\" is not a taint key or value"));
            }
        }
        Ok(())
    }
}

/// What the API server answered.
struct Answer {
    body: Vec<u8>,
    /// The `Date` header: the cluster's clock.
    date: Option<u64>,
}

/// Why a call did not do what it asked, and whether that is certain.
#[derive(Debug)]
struct Failure {
    status: Option<u16>,
    /// The API server answered and did not do it (or it was never sent).
    /// Otherwise it may have been done.
    definite: bool,
    error: ProviderError,
}

impl Failure {
    fn is(&self, status: u16) -> bool {
        self.status == Some(status)
    }
}

/// The error for a status that is not a success, with the API's message.
fn status_error(status: u16, message: Option<String>) -> ProviderError {
    let base = http::status_error(PROVIDER, status);
    let text = match message {
        Some(message) => format!("{}: {message}", base.message()),
        None => base.message().to_string(),
    };
    match (status, base) {
        (400 | 409 | 422, _) => ProviderError::Invalid(text),
        (_, ProviderError::Unauthorized(_)) => ProviderError::Unauthorized(text),
        (_, ProviderError::NotFound(_)) => ProviderError::NotFound(text),
        (_, ProviderError::Unsupported(_)) => ProviderError::Unsupported(text),
        (_, ProviderError::Timeout(_)) => ProviderError::Timeout(text),
        (_, ProviderError::Invalid(_)) => ProviderError::Invalid(text),
        _ => ProviderError::Unreachable(text),
    }
}

/// The `message` of a Kubernetes `Status`, made printable and short.
fn status_message(body: &[u8]) -> Option<String> {
    let status: Value = serde_json::from_slice(body).ok()?;
    let message = status.get("message")?.as_str()?;
    let clean: String = message
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(300)
        .collect();
    (!clean.trim().is_empty()).then_some(clean)
}

fn parse(body: &[u8]) -> ProviderResult<Value> {
    serde_json::from_slice(body)
        .map_err(|_| ProviderError::Invalid(format!("{PROVIDER}: the answer is not valid JSON")))
}

/// The node an attempt on `machine` is pinned to: the node name the runner
/// described it with, or the machine's name.
fn node_of(machine: &Machine) -> String {
    machine
        .labels
        .get(NODE_LABEL)
        .cloned()
        .unwrap_or_else(|| machine.name.clone())
}

/// The cluster runner: attempts as Jobs, nodes as machines. See the
/// [module](self).
pub struct KubernetesJobs {
    client: Client,
    url: String,
    token_file: PathBuf,
    settings: JobRunnerSettings,
    lease_seconds: u64,
    /// The attempts the server asked to stop: their deadline is no longer
    /// pushed, so they end even if deleting them fails.
    stopping: Mutex<BTreeSet<AttemptKey>>,
}

impl KubernetesJobs {
    /// The runner for `settings`, over the shared `[http]` settings, with
    /// the pool's lease (`[pool.timing] lease_seconds`) as the deadline a
    /// Job is pushed by.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Invalid`] for settings that break a rule, or an
    /// HTTP client that cannot be built (a CA file that cannot be read).
    pub fn new(
        settings: &JobRunnerSettings,
        http_settings: &HttpSettings,
        lease_seconds: u64,
    ) -> ProviderResult<KubernetesJobs> {
        settings.validate().map_err(ProviderError::Invalid)?;
        let ca_file = match (&settings.ca_file, &settings.url) {
            (Some(path), _) => Some(path.clone()),
            (None, None) => Some(PathBuf::from(IN_CLUSTER_CA)),
            (None, Some(_)) => None,
        };
        Ok(KubernetesJobs {
            client: http::client(http_settings, ca_file.as_ref())?,
            url: base(settings.url.as_deref().unwrap_or(IN_CLUSTER_URL)),
            token_file: settings
                .token_file
                .clone()
                .unwrap_or_else(|| PathBuf::from(IN_CLUSTER_TOKEN)),
            settings: settings.clone(),
            lease_seconds: lease_seconds.max(1),
            stopping: Mutex::new(BTreeSet::new()),
        })
    }

    /// The settings it runs with.
    #[must_use]
    pub fn settings(&self) -> &JobRunnerSettings {
        &self.settings
    }

    fn stopping(&self) -> std::sync::MutexGuard<'_, BTreeSet<AttemptKey>> {
        self.stopping
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn namespaced(&self, resource: &str) -> String {
        let group = if resource == "jobs" {
            "/apis/batch/v1"
        } else {
            "/api/v1"
        };
        format!("{group}/namespaces/{}/{resource}", self.settings.namespace)
    }

    /// One request. `detail` adds the API's message to an error; it is off
    /// for Secrets, whose messages could echo what was sent.
    async fn call(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<(&'static str, Vec<u8>)>,
        detail: bool,
    ) -> Result<Answer, Failure> {
        let token = http::secret(&self.token_file, "kubernetes token")
            .await
            .map_err(|error| Failure {
                status: None,
                definite: true,
                error,
            })?;
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.url))
            .bearer_auth(token)
            .query(query);
        if let Some((kind, bytes)) = body {
            request = request
                .header(reqwest::header::CONTENT_TYPE, kind)
                .body(bytes);
        }
        let response = request.send().await.map_err(|error| {
            let message = if error.is_timeout() {
                "timed out"
            } else if error.is_connect() {
                "connection failed"
            } else {
                "request failed"
            };
            let message = format!("{PROVIDER}: {message}");
            Failure {
                status: None,
                // A connection that failed carried nothing.
                definite: error.is_connect(),
                error: if error.is_timeout() {
                    ProviderError::Timeout(message)
                } else {
                    ProviderError::Unreachable(message)
                },
            }
        })?;
        let status = response.status().as_u16();
        let date = response
            .headers()
            .get(reqwest::header::DATE)
            .and_then(|value| value.to_str().ok())
            .and_then(text::http_date);
        let bytes = response.bytes().await.map_err(|_| Failure {
            status: Some(status),
            definite: false,
            error: ProviderError::Unreachable(format!("{PROVIDER}: the answer was cut off")),
        })?;
        if (200..300).contains(&status) {
            return Ok(Answer {
                body: bytes.to_vec(),
                date,
            });
        }
        let message = if detail { status_message(&bytes) } else { None };
        Err(Failure {
            status: Some(status),
            definite: (400..500).contains(&status) && status != 408,
            error: status_error(status, message),
        })
    }

    /// Every object of a list, a page at a time, and the cluster's clock.
    async fn list(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> ProviderResult<(Vec<Value>, Option<u64>)> {
        let mut items = Vec::new();
        let mut date = None;
        let mut next: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut asked = query.to_vec();
            asked.push(("limit", PAGE_SIZE.to_string()));
            if let Some(token) = &next {
                asked.push(("continue", token.clone()));
            }
            let answer = self
                .call(Method::GET, path, &asked, None, true)
                .await
                .map_err(|failure| failure.error)?;
            date = date.or(answer.date);
            let body = parse(&answer.body)?;
            items.extend(
                http::expect(body.get("items"), PROVIDER, "items")?
                    .iter()
                    .cloned(),
            );
            next = continue_token(&body);
            if next.is_none() {
                return Ok((items, date));
            }
        }
        Err(ProviderError::Invalid(format!(
            "{PROVIDER}: {path} lists more than {} objects",
            PAGE_SIZE as usize * MAX_PAGES
        )))
    }

    async fn get(&self, path: &str) -> Result<Value, Failure> {
        let answer = self.call(Method::GET, path, &[], None, true).await?;
        parse(&answer.body).map_err(|error| Failure {
            status: None,
            definite: true,
            error,
        })
    }

    /// Deletes the attempt's Job, its pods first; a Job already gone is
    /// not an error. Returns whether it was there.
    async fn delete_job(&self, name: &str) -> ProviderResult<bool> {
        let options = json!({
            "apiVersion": "v1",
            "kind": "DeleteOptions",
            "propagationPolicy": "Foreground",
        });
        let path = format!("{}/{name}", self.namespaced("jobs"));
        match self
            .call(
                Method::DELETE,
                &path,
                &[],
                Some((JSON, options.to_string().into_bytes())),
                true,
            )
            .await
        {
            Ok(_) => Ok(true),
            Err(failure) if failure.is(404) => Ok(false),
            Err(failure) => Err(failure.error),
        }
    }

    /// The pods of one attempt.
    async fn pods_of(&self, key: AttemptKey) -> ProviderResult<Vec<Value>> {
        let (pods, _) = self
            .list(
                &self.namespaced("pods"),
                &[("labelSelector", manifest::selector(key))],
            )
            .await?;
        Ok(pods)
    }

    /// The values of the operator's Secret under `keys`.
    async fn secret_values(&self, keys: &[String]) -> ProviderResult<Vec<String>> {
        let Some(name) = &self.settings.secret else {
            return Err(ProviderError::Unsupported(format!(
                "{PROVIDER}: [pool.kubernetes] names no secret"
            )));
        };
        let path = format!("{}/{name}", self.namespaced("secrets"));
        let secret = match self.call(Method::GET, &path, &[], None, false).await {
            Ok(answer) => parse(&answer.body)?,
            Err(failure) if failure.is(404) => {
                return Err(ProviderError::NotFound(format!(
                    "{PROVIDER}: the Secret {name} does not exist in {}",
                    self.settings.namespace
                )))
            }
            Err(failure) => return Err(failure.error),
        };
        keys.iter()
            .map(|key| {
                secret
                    .pointer(&format!(
                        "/data/{}",
                        key.replace('~', "~0").replace('/', "~1")
                    ))
                    .and_then(Value::as_str)
                    .and_then(text::base64)
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                    .ok_or_else(|| {
                        ProviderError::NotFound(format!(
                            "{PROVIDER}: the Secret {name} has no key \"{key}\""
                        ))
                    })
            })
            .collect()
    }

    /// Creates the Job suspended, or finds the one an earlier try created.
    /// `Ok(Some(uid))` when it waits to be released, `Ok(None)` when it was
    /// already released.
    async fn create(
        &self,
        prepared: &manifest::Prepared,
        reference: &AttemptRef,
    ) -> Result<Option<String>, ProviderError> {
        let created = self
            .call(
                Method::POST,
                &self.namespaced("jobs"),
                &[],
                Some((JSON, prepared.job.to_string().into_bytes())),
                true,
            )
            .await;
        let job = match created {
            Ok(answer) => parse(&answer.body)?,
            Err(failure) if failure.is(409) => {
                let path = format!("{}/{}", self.namespaced("jobs"), prepared.name);
                let existing = self.get(&path).await.map_err(|failure| failure.error)?;
                if manifest::reference(&existing) != Some(*reference) {
                    return Err(ProviderError::Invalid(format!(
                        "{PROVIDER}: a Job named {} exists and is not this attempt's",
                        prepared.name
                    )));
                }
                if existing.pointer("/spec/suspend").and_then(Value::as_bool) != Some(true) {
                    return Ok(None);
                }
                existing
            }
            Err(failure) if failure.definite => return Err(failure.error),
            Err(failure) => {
                // It may exist, suspended: it never runs, and goes now.
                let _ = self.delete_job(&prepared.name).await;
                return Err(failure.error);
            }
        };
        let uid = job
            .pointer("/metadata/uid")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        Ok(Some(uid))
    }

    /// Releases the suspended Job. `Err` only when it certainly did not
    /// start (it is deleted then).
    async fn release(&self, name: &str) -> ProviderResult<()> {
        let path = format!("{}/{name}", self.namespaced("jobs"));
        let patch = json!({ "spec": { "suspend": false } })
            .to_string()
            .into_bytes();
        match self
            .call(Method::PATCH, &path, &[], Some((MERGE_PATCH, patch)), true)
            .await
        {
            Ok(_) => Ok(()),
            Err(failure) if failure.definite => {
                let _ = self.delete_job(name).await;
                Err(failure.error)
            }
            Err(failure) => match self.get(&path).await {
                Ok(job) if job.pointer("/spec/suspend").and_then(Value::as_bool) == Some(true) => {
                    let _ = self.delete_job(name).await;
                    Err(failure.error)
                }
                // Released, or not known: the server treats it as running
                // and the lease and the listing settle it.
                _ => Ok(()),
            },
        }
    }

    /// Pushes the deadlines of the Jobs that still run by one lease.
    /// Failures are left alone: a Job whose deadline was not pushed ends
    /// with its lease, which is what the lease is for.
    async fn renew_deadlines(&self, jobs: &[Value], now: u64) {
        let stopping = self.stopping().clone();
        for job in jobs {
            let Some(reference) = manifest::reference(job) else {
                continue;
            };
            if stopping.contains(&reference.key()) {
                continue;
            }
            let Some(deadline) = status::extended_deadline(job, now, self.lease_seconds) else {
                continue;
            };
            let path = format!(
                "{}/{}",
                self.namespaced("jobs"),
                manifest::job_name(reference.key())
            );
            let patch = json!({ "spec": { "activeDeadlineSeconds": deadline } })
                .to_string()
                .into_bytes();
            let _ = self
                .call(Method::PATCH, &path, &[], Some((MERGE_PATCH, patch)), true)
                .await;
        }
    }
}

#[async_trait]
impl TaskRunner for KubernetesJobs {
    fn kind(&self) -> RunnerKind {
        RunnerKind::Cluster
    }

    async fn nodes(&self) -> ProviderResult<Vec<RunnerNode>> {
        let mut query = Vec::new();
        if let Some(selector) = &self.settings.node_selector {
            query.push(("labelSelector", selector.clone()));
        }
        let (nodes, _) = self.list("/api/v1/nodes", &query).await?;
        let (pods, _) = self
            .list(
                "/api/v1/pods",
                &[(
                    "fieldSelector",
                    "status.phase!=Succeeded,status.phase!=Failed".to_string(),
                )],
            )
            .await?;
        let mut cluster = nodes::Cluster {
            nodes: &nodes,
            pods: &pods,
            ..nodes::Cluster::default()
        };
        if self.settings.metrics {
            // Load is optional: without metrics, requests alone count.
            let node_metrics = self.list("/apis/metrics.k8s.io/v1beta1/nodes", &[]).await;
            let pod_metrics = self
                .list(
                    &format!(
                        "/apis/metrics.k8s.io/v1beta1/namespaces/{}/pods",
                        self.settings.namespace
                    ),
                    &[("labelSelector", manifest::managed())],
                )
                .await;
            if let (Ok((node_metrics, _)), Ok((pod_metrics, _))) = (node_metrics, pod_metrics) {
                cluster.node_usage = nodes::usage_by_name(&node_metrics);
                cluster.pod_usage = nodes::usage_by_name(&pod_metrics);
            }
        }
        Ok(nodes::describe(&cluster, &self.settings))
    }

    async fn start(
        &self,
        task: &Task,
        attempt: &AttemptRef,
        machine: &Machine,
        gpus: &[String],
    ) -> ProviderResult<()> {
        let node = node_of(machine);
        if !WorkloadRef::is_cluster_name(&node) {
            return Err(ProviderError::Invalid(format!(
                "{PROVIDER}: \"{node}\" is not a node name"
            )));
        }
        let prepared = manifest::prepare(
            task,
            attempt,
            &node,
            gpus,
            &self.settings,
            self.lease_seconds,
        )?;
        if !prepared.secret_keys.is_empty() {
            // Missing secrets refuse the attempt now, not as a pod that
            // waits forever.
            self.secret_values(&prepared.secret_keys).await?;
        }
        let Some(uid) = self.create(&prepared, attempt).await? else {
            return Ok(());
        };
        if let Some(secret) = prepared.secret(&self.settings.namespace, attempt, &uid) {
            let sent = self
                .call(
                    Method::POST,
                    &self.namespaced("secrets"),
                    &[],
                    Some((JSON, secret.to_string().into_bytes())),
                    false,
                )
                .await;
            match sent {
                Ok(_) => {}
                Err(failure) if failure.is(409) => {}
                Err(failure) => {
                    let _ = self.delete_job(&prepared.name).await;
                    return Err(failure.error);
                }
            }
        }
        self.release(&prepared.name).await
    }

    async fn attempts(&self) -> ProviderResult<Vec<(AttemptRef, RunnerState)>> {
        let selector = [("labelSelector", manifest::managed())];
        let (jobs, date) = self.list(&self.namespaced("jobs"), &selector).await?;
        let (pods, _) = self.list(&self.namespaced("pods"), &selector).await?;
        let now = date.unwrap_or_else(time::now_unix);
        let mut by_attempt: BTreeMap<AttemptKey, (AttemptRef, Option<&Value>, Vec<&Value>)> =
            BTreeMap::new();
        for job in &jobs {
            if let Some(reference) = manifest::reference(job) {
                by_attempt.insert(reference.key(), (reference, Some(job), Vec::new()));
            }
        }
        for pod in &pods {
            if let Some(reference) = manifest::reference(pod) {
                by_attempt
                    .entry(reference.key())
                    .or_insert((reference, None, Vec::new()))
                    .2
                    .push(pod);
            }
        }
        self.renew_deadlines(&jobs, now).await;
        self.stopping().retain(|key| by_attempt.contains_key(key));
        Ok(by_attempt
            .into_values()
            .map(|(reference, job, pods)| (reference, status::state(job, &pods)))
            .collect())
    }

    async fn stop(&self, attempt: &AttemptRef) -> ProviderResult<()> {
        self.stopping().insert(attempt.key());
        if self.delete_job(&manifest::job_name(attempt.key())).await? {
            return Ok(());
        }
        // No Job: delete any pod it left.
        for pod in self.pods_of(attempt.key()).await? {
            let Some(name) = pod.pointer("/metadata/name").and_then(Value::as_str) else {
                continue;
            };
            if !WorkloadRef::is_cluster_name(name) {
                continue;
            }
            let path = format!("{}/{name}", self.namespaced("pods"));
            match self.call(Method::DELETE, &path, &[], None, true).await {
                Ok(_) => {}
                Err(failure) if failure.is(404) => {}
                Err(failure) => return Err(failure.error),
            }
        }
        Ok(())
    }

    async fn logs(&self, attempt: &AttemptRef, after: u64) -> ProviderResult<Vec<LogChunk>> {
        let mut pods = self.pods_of(attempt.key()).await?;
        pods.sort_by_key(|pod| {
            pod.pointer("/metadata/creationTimestamp")
                .and_then(Value::as_str)
                .and_then(text::rfc3339_nanos)
        });
        let mut chunks: Vec<LogChunk> = Vec::new();
        let mut secret_keys: BTreeSet<String> = BTreeSet::new();
        for pod in &pods {
            let Some(name) = pod.pointer("/metadata/name").and_then(Value::as_str) else {
                continue;
            };
            if !WorkloadRef::is_cluster_name(name) {
                continue;
            }
            if let Some(keys) = pod
                .pointer(&format!(
                    "/metadata/annotations/{}",
                    manifest::SECRETS.replace('/', "~1")
                ))
                .and_then(Value::as_str)
            {
                secret_keys.extend(keys.split(',').map(str::to_string));
            }
            let since = chunks.last().map_or(after, |chunk| chunk.seq);
            let mut query = vec![
                ("container", manifest::CONTAINER.to_string()),
                ("timestamps", "true".to_string()),
                ("limitBytes", LOG_READ_BYTES.to_string()),
            ];
            if since > 0 {
                query.push(("sinceTime", time::rfc3339(since / 1_000_000_000)));
            }
            let path = format!("{}/{name}/log", self.namespaced("pods"));
            let body = match self.call(Method::GET, &path, &query, None, true).await {
                Ok(answer) => answer.body,
                // Not started yet, or gone: nothing to read now.
                Err(failure) if failure.is(400) || failure.is(404) => continue,
                Err(failure) => return Err(failure.error),
            };
            let cut = body.len() >= LOG_READ_BYTES;
            let body = String::from_utf8_lossy(&body);
            chunks.extend(text::chunks(&body, since, cut, time::now_unix()));
        }
        if chunks.is_empty() || secret_keys.is_empty() {
            return Ok(chunks);
        }
        // The node resolved these secrets; the server never saw their
        // values, so the runner redacts them as the agent does. Without
        // them, no output is handed over.
        let keys: Vec<String> = secret_keys.into_iter().collect();
        let values = self.secret_values(&keys).await?;
        let values: Vec<&str> = values.iter().map(String::as_str).collect();
        for chunk in &mut chunks {
            chunk.text = paapeos_core::pool::redact(&chunk.text, &values);
        }
        Ok(chunks)
    }
}
