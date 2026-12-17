//! Kubernetes for updates: the images of `Deployments`, `StatefulSets` and
//! `DaemonSets` with the digests their pods run (an inventory), and, with a
//! credential of its own limited to the namespaces the operator lists, the
//! change of one container's image (an updater).

use crate::http::{self, base, expect, secret};
use crate::kubernetes::continue_token;
use paapeos_core::config::ServiceEntry;
use paapeos_core::model::WorkloadRef;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::updates::{
    ImageRef, Installed, InstalledItem, Inventory, ItemHealth, ItemKind, ItemRef, Traits, Updater,
};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

const IN_CLUSTER_URL: &str = "https://kubernetes.default.svc";
const IN_CLUSTER_TOKEN: &str = "/var/run/secrets/kubernetes.io/serviceaccount/token";
const IN_CLUSTER_CA: &str = "/var/run/secrets/kubernetes.io/serviceaccount/ca.crt";
const RESOURCES: [&str; 3] = ["deployments", "statefulsets", "daemonsets"];
/// Images recognised as databases: never updated without a person.
const DATABASES: [&str; 16] = [
    "postgres",
    "postgresql",
    "postgis",
    "mysql",
    "mariadb",
    "mongo",
    "mongodb",
    "redis",
    "valkey",
    "keydb",
    "etcd",
    "cockroach",
    "clickhouse",
    "influxdb",
    "timescaledb",
    "cassandra",
];
/// Waiting reasons that mean the new version cannot start.
const FAILING: [&str; 6] = [
    "ImagePullBackOff",
    "ErrImagePull",
    "InvalidImageName",
    "CrashLoopBackOff",
    "CreateContainerConfigError",
    "CreateContainerError",
];

/// The cluster's API, with one credential.
pub struct KubeApi {
    client: Client,
    url: String,
    token_file: PathBuf,
}

impl KubeApi {
    /// The API of the `[[services]]` entry of a Kubernetes cluster, with
    /// `token_file` instead of the entry's own when given.
    ///
    /// # Errors
    ///
    /// When the HTTP client cannot be built.
    pub fn new(
        entry: &ServiceEntry,
        token_file: Option<PathBuf>,
        settings: &http::HttpSettings,
    ) -> ProviderResult<KubeApi> {
        let ca_file = entry
            .string("ca_file")
            .map_err(|e| ProviderError::Invalid(e.to_string()))?
            .map(PathBuf::from);
        let ca_file = match (&ca_file, &entry.url) {
            (Some(path), _) => Some(path.clone()),
            (None, None) => Some(PathBuf::from(IN_CLUSTER_CA)),
            (None, Some(_)) => None,
        };
        Ok(KubeApi {
            client: http::client(settings, ca_file.as_ref())?,
            url: base(entry.url.as_deref().unwrap_or(IN_CLUSTER_URL)),
            token_file: token_file
                .or_else(|| entry.token_file.clone())
                .unwrap_or_else(|| PathBuf::from(IN_CLUSTER_TOKEN)),
        })
    }

    async fn token(&self) -> ProviderResult<String> {
        secret(&self.token_file, "kubernetes token").await
    }

    async fn get(&self, path: &str) -> ProviderResult<Value> {
        let token = self.token().await?;
        http::json(
            self.client
                .get(format!("{}{path}", self.url))
                .bearer_auth(token),
            "kubernetes",
        )
        .await
    }

    async fn list(&self, path: &str) -> ProviderResult<Vec<Value>> {
        let token = self.token().await?;
        let mut items = Vec::new();
        let mut next: Option<String> = None;
        for _ in 0..50 {
            let mut request = self
                .client
                .get(format!("{}{path}", self.url))
                .query(&[("limit", 500)])
                .bearer_auth(&token);
            if let Some(next) = &next {
                request = request.query(&[("continue", next)]);
            }
            let body = http::json(request, "kubernetes").await?;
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

    async fn patch(&self, path: &str, body: &Value) -> ProviderResult<()> {
        let token = self.token().await?;
        http::json(
            self.client
                .patch(format!("{}{path}", self.url))
                .bearer_auth(token)
                .header("content-type", "application/strategic-merge-patch+json")
                .body(body.to_string()),
            "kubernetes",
        )
        .await
        .map(|_| ())
    }
}

/// The digest in a container status's `imageID`
/// (`docker-pullable://repo@sha256:...`, `repo@sha256:...`, `sha256:...`).
///
/// ```
/// use paapeos_providers::updates::kubernetes::digest_of_image_id;
///
/// let id = "docker-pullable://registry.example.org/lab/site@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
/// assert!(digest_of_image_id(id).unwrap().starts_with("sha256:0123"));
/// assert_eq!(digest_of_image_id("whatever"), None);
/// ```
#[must_use]
pub fn digest_of_image_id(id: &str) -> Option<String> {
    let digest = id.rsplit('@').next()?;
    let digest = digest.rsplit("://").next()?;
    paapeos_core::updates::is_digest(digest).then(|| digest.to_string())
}

/// Whether `image` is a database's, by its repository's last name.
#[must_use]
pub fn is_database(image: &ImageRef) -> bool {
    let last = image.repository.rsplit('/').next().unwrap_or("");
    DATABASES
        .iter()
        .any(|db| last == *db || last.starts_with(&format!("{db}-")))
}

fn labels_selector(workload: &Value) -> Option<String> {
    let labels = workload
        .pointer("/spec/selector/matchLabels")?
        .as_object()?;
    if labels.is_empty() {
        return None;
    }
    Some(
        labels
            .iter()
            .filter_map(|(k, v)| v.as_str().map(|v| format!("{k}={v}")))
            .collect::<Vec<_>>()
            .join(","),
    )
}

fn pod_matches(pod: &Value, selector: &BTreeMap<String, String>) -> bool {
    let labels = pod.pointer("/metadata/labels").and_then(Value::as_object);
    !selector.is_empty()
        && selector.iter().all(|(k, v)| {
            labels
                .and_then(|l| l.get(k))
                .and_then(Value::as_str)
                .is_some_and(|x| x == v)
        })
}

fn selector_map(workload: &Value) -> BTreeMap<String, String> {
    workload
        .pointer("/spec/selector/matchLabels")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

fn number(value: &Value, pointer: &str) -> u64 {
    value.pointer(pointer).and_then(Value::as_u64).unwrap_or(0)
}

/// The health of a workload object of `resource`, and of its pods.
#[must_use]
pub fn health_of(resource: &str, workload: &Value, pods: &[Value], image: &str) -> ItemHealth {
    let (ready, desired, updated) = if resource == "daemonsets" {
        (
            number(workload, "/status/numberReady"),
            number(workload, "/status/desiredNumberScheduled"),
            number(workload, "/status/updatedNumberScheduled"),
        )
    } else {
        (
            number(workload, "/status/readyReplicas"),
            workload
                .pointer("/spec/replicas")
                .and_then(Value::as_u64)
                .unwrap_or(1),
            number(workload, "/status/updatedReplicas"),
        )
    };
    let observed =
        number(workload, "/status/observedGeneration") >= number(workload, "/metadata/generation");
    let gave_up = workload
        .pointer("/status/conditions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|c| {
            c.get("type").and_then(Value::as_str) == Some("Progressing")
                && c.get("reason").and_then(Value::as_str) == Some("ProgressDeadlineExceeded")
        });
    let stuck = pods.iter().any(|pod| {
        pod.pointer("/status/containerStatuses")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|status| {
                status
                    .get("image")
                    .and_then(Value::as_str)
                    .is_some_and(|i| {
                        i == image || image.starts_with(&format!("{i}@")) || i.ends_with(image)
                    })
                    && status
                        .pointer("/state/waiting/reason")
                        .and_then(Value::as_str)
                        .is_some_and(|reason| FAILING.contains(&reason))
            })
    });
    ItemHealth {
        ready,
        desired,
        rolled_out: observed && updated >= desired && ready >= desired,
        failing: gave_up || stuck,
    }
}

/// The items of the workloads of `resource`, with the digests their pods run.
#[must_use]
pub fn items_of(
    source: &str,
    resource: &str,
    workloads: &[Value],
    pods: &[Value],
) -> Vec<InstalledItem> {
    let mut items = Vec::new();
    for workload in workloads {
        let (Some(scope), Some(name)) = (
            workload
                .pointer("/metadata/namespace")
                .and_then(Value::as_str),
            workload.pointer("/metadata/name").and_then(Value::as_str),
        ) else {
            continue;
        };
        let selector = selector_map(workload);
        let own_pods: Vec<&Value> = pods
            .iter()
            .filter(|p| {
                p.pointer("/metadata/namespace").and_then(Value::as_str) == Some(scope)
                    && pod_matches(p, &selector)
            })
            .collect();
        let claims = workload
            .pointer("/spec/volumeClaimTemplates")
            .and_then(Value::as_array)
            .is_some_and(|v| !v.is_empty())
            || workload
                .pointer("/spec/template/spec/volumes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|v| v.get("persistentVolumeClaim").is_some());
        let containers = workload
            .pointer("/spec/template/spec/containers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for container in containers {
            let (Some(part), Some(text)) = (
                container.get("name").and_then(Value::as_str),
                container.get("image").and_then(Value::as_str),
            ) else {
                continue;
            };
            let Ok(image) = text.parse::<ImageRef>() else {
                continue;
            };
            let running = own_pods.iter().find_map(|pod| {
                pod.pointer("/status/containerStatuses")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .find(|s| s.get("name").and_then(Value::as_str) == Some(part))
                    .and_then(|s| s.get("imageID").and_then(Value::as_str))
                    .and_then(digest_of_image_id)
            });
            let item = ItemRef::new(ItemKind::Image, source, scope, name, Some(part.to_string()));
            if !item.is_valid() {
                continue;
            }
            let pods: Vec<Value> = own_pods.iter().map(|p| (*p).clone()).collect();
            items.push(InstalledItem {
                item,
                traits: Traits {
                    stateful: resource == "statefulsets" || claims,
                    database: is_database(&image),
                    exposed: None,
                },
                health: Some(health_of(resource, workload, &pods, text)),
                installed: Installed::Image { image, running },
            });
        }
    }
    items
}

/// The images a cluster runs: an inventory.
pub struct KubernetesImages {
    source: String,
    api: KubeApi,
}

impl KubernetesImages {
    /// The inventory of the cluster `source`.
    #[must_use]
    pub fn new(source: &str, api: KubeApi) -> KubernetesImages {
        KubernetesImages {
            source: source.to_string(),
            api,
        }
    }
}

#[paapeos_core::async_trait]
impl Inventory for KubernetesImages {
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>> {
        let pods = self.api.list("/api/v1/pods").await?;
        let mut items = Vec::new();
        for resource in RESOURCES {
            let workloads = self.api.list(&format!("/apis/apps/v1/{resource}")).await?;
            items.extend(items_of(&self.source, resource, &workloads, &pods));
        }
        Ok(items)
    }
}

/// What changes a cluster's images: only in the namespaces listed.
pub struct KubernetesUpdater {
    source: String,
    namespaces: Vec<String>,
    api: KubeApi,
}

impl KubernetesUpdater {
    /// The updater of the cluster `source`, for `namespaces` only.
    #[must_use]
    pub fn new(source: &str, namespaces: Vec<String>, api: KubeApi) -> KubernetesUpdater {
        KubernetesUpdater {
            source: source.to_string(),
            namespaces,
            api,
        }
    }

    fn allowed(&self, item: &ItemRef) -> ProviderResult<()> {
        if !self.handles(item) {
            return Err(ProviderError::Invalid(format!(
                "{item}: not in a namespace [[updates.clusters]] lists"
            )));
        }
        if !WorkloadRef::is_cluster_name(&item.scope) || !WorkloadRef::is_cluster_name(&item.name) {
            return Err(ProviderError::Invalid(format!(
                "{item}: not a cluster name"
            )));
        }
        Ok(())
    }

    /// The workload, and its resource.
    async fn workload(&self, item: &ItemRef) -> ProviderResult<(&'static str, Value)> {
        self.allowed(item)?;
        for resource in RESOURCES {
            match self
                .api
                .get(&format!(
                    "/apis/apps/v1/namespaces/{}/{resource}/{}",
                    item.scope, item.name
                ))
                .await
            {
                Ok(value) => return Ok((resource, value)),
                Err(ProviderError::NotFound(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Err(ProviderError::NotFound(format!("{item}: no such workload")))
    }
}

fn container_image(workload: &Value, part: &str) -> Option<String> {
    workload
        .pointer("/spec/template/spec/containers")?
        .as_array()?
        .iter()
        .find(|c| c.get("name").and_then(Value::as_str) == Some(part))?
        .get("image")?
        .as_str()
        .map(str::to_string)
}

/// The patch that changes one container's image, and nothing else.
///
/// ```
/// use paapeos_providers::updates::kubernetes::image_patch;
///
/// let patch = image_patch("app", "registry.example.org/lab/site:1.0.1@sha256:00");
/// assert_eq!(patch["spec"]["template"]["spec"]["containers"][0]["name"], "app");
/// ```
#[must_use]
pub fn image_patch(container: &str, image: &str) -> Value {
    json!({"spec": {"template": {"spec": {"containers": [{"name": container, "image": image}]}}}})
}

#[paapeos_core::async_trait]
impl Updater for KubernetesUpdater {
    fn handles(&self, item: &ItemRef) -> bool {
        item.kind == ItemKind::Image
            && item.source == self.source
            && item.part.is_some()
            && self.namespaces.contains(&item.scope)
    }

    async fn current(&self, item: &ItemRef) -> ProviderResult<String> {
        let (_, workload) = self.workload(item).await?;
        container_image(&workload, item.part.as_deref().unwrap_or(""))
            .ok_or_else(|| ProviderError::NotFound(format!("{item}: no such container")))
    }

    async fn apply(&self, item: &ItemRef, target: &str) -> ProviderResult<()> {
        let image: ImageRef = target
            .parse()
            .map_err(|e| ProviderError::Invalid(format!("{e}")))?;
        if image.digest.is_none() {
            return Err(ProviderError::Invalid(format!(
                "{target}: an update is always pinned to a digest"
            )));
        }
        let (resource, _) = self.workload(item).await?;
        let part = item.part.as_deref().unwrap_or("");
        self.api
            .patch(
                &format!(
                    "/apis/apps/v1/namespaces/{}/{resource}/{}",
                    item.scope, item.name
                ),
                &image_patch(part, target),
            )
            .await
    }

    async fn health(&self, item: &ItemRef) -> ProviderResult<ItemHealth> {
        let (resource, workload) = self.workload(item).await?;
        let image =
            container_image(&workload, item.part.as_deref().unwrap_or("")).unwrap_or_default();
        let pods = match labels_selector(&workload) {
            Some(selector) => {
                self.api
                    .list(&format!(
                        "/api/v1/namespaces/{}/pods?labelSelector={}",
                        item.scope,
                        url::form_urlencoded::byte_serialize(selector.as_bytes())
                            .collect::<String>()
                    ))
                    .await?
            }
            None => Vec::new(),
        };
        Ok(health_of(resource, &workload, &pods, &image))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deployment(image: &str, ready: u64, generation: u64, observed: u64) -> Value {
        json!({
            "metadata": {"namespace": "web", "name": "site", "generation": generation},
            "spec": {
                "replicas": 2,
                "selector": {"matchLabels": {"app": "site"}},
                "template": {"spec": {"containers": [{"name": "app", "image": image}]}}
            },
            "status": {"readyReplicas": ready, "updatedReplicas": ready, "observedGeneration": observed}
        })
    }

    fn pod(image: &str, digest: &str, waiting: Option<&str>) -> Value {
        let mut status = json!({"name": "app", "image": image, "imageID": format!("docker-pullable://x@{digest}")});
        if let Some(reason) = waiting {
            status["state"] = json!({"waiting": {"reason": reason}});
        }
        json!({
            "metadata": {"namespace": "web", "labels": {"app": "site"}},
            "status": {"containerStatuses": [status]}
        })
    }

    const D: &str = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn images_come_with_the_digest_their_pods_run() {
        let image = "registry.example.org/lab/site:1.0.0";
        let items = items_of(
            "cluster",
            "deployments",
            &[deployment(image, 2, 3, 3)],
            &[pod(image, D, None)],
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].item.to_string(), "image:cluster/web/site/app");
        let Installed::Image { running, .. } = &items[0].installed else {
            panic!()
        };
        assert_eq!(running.as_deref(), Some(D));
        assert!(items[0].health.unwrap().healthy());
        assert!(!items[0].traits.stateful);
    }

    #[test]
    fn health_sees_a_rollout_in_progress_and_a_failing_pod() {
        let image = "registry.example.org/lab/site:1.0.1@sha256:00";
        let health = health_of("deployments", &deployment(image, 2, 4, 3), &[], image);
        assert!(!health.rolled_out, "the new generation is not observed yet");
        let failing = health_of(
            "deployments",
            &deployment(image, 1, 4, 4),
            &[pod(image, D, Some("ImagePullBackOff"))],
            image,
        );
        assert!(failing.failing);
    }

    #[test]
    fn databases_are_recognised() {
        assert!(is_database(&"postgres:16".parse().unwrap()));
        assert!(is_database(
            &"docker.io/bitnami/mariadb:11".parse().unwrap()
        ));
        assert!(!is_database(&"nginx:1".parse().unwrap()));
    }
}
