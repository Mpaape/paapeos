//! Kubernetes for updates: the images of `Deployments`, `StatefulSets` and
//! `DaemonSets` with the digests their pods run (an inventory), and, with a
//! credential of its own limited to the namespaces the operator lists, the
//! change of one container's image (an updater).

use crate::http::{self, base, expect, secret};
use crate::kubernetes::continue_token;
use paapeos_core::config::ServiceEntry;
use paapeos_core::model::WorkloadRef;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::updates::products::{chart_name, ProductHint, ProductLabel};
use paapeos_core::updates::{
    Caution, ImageRef, Installed, InstalledItem, Inventory, ItemHealth, ItemKind, ItemRef, Traits,
    Updater,
};
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

const IN_CLUSTER_URL: &str = "https://kubernetes.default.svc";
const IN_CLUSTER_TOKEN: &str = "/var/run/secrets/kubernetes.io/serviceaccount/token";
const IN_CLUSTER_CA: &str = "/var/run/secrets/kubernetes.io/serviceaccount/ca.crt";
const IN_CLUSTER_NAMESPACE: &str = "/var/run/secrets/kubernetes.io/serviceaccount/namespace";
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
#[derive(Clone)]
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

    pub(super) async fn get(&self, path: &str) -> ProviderResult<Value> {
        let token = self.token().await?;
        http::json(
            self.client
                .get(format!("{}{path}", self.url))
                .bearer_auth(token),
            "kubernetes",
        )
        .await
    }

    pub(super) async fn list(&self, path: &str) -> ProviderResult<Vec<Value>> {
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

    pub(super) async fn create(&self, path: &str, body: &Value) -> ProviderResult<Value> {
        let token = self.token().await?;
        http::json(
            self.client
                .post(format!("{}{path}", self.url))
                .bearer_auth(token)
                .header("content-type", "application/json")
                .body(body.to_string()),
            "kubernetes",
        )
        .await
    }

    pub(super) async fn delete(&self, path: &str) -> ProviderResult<()> {
        let token = self.token().await?;
        http::send(
            self.client
                .delete(format!("{}{path}", self.url))
                .bearer_auth(token),
            "kubernetes",
        )
        .await
        .map(|_| ())
    }

    /// The workload called `name` in `namespace`, and its resource.
    pub(super) async fn workload(
        &self,
        namespace: &str,
        name: &str,
    ) -> ProviderResult<Option<(&'static str, Value)>> {
        for resource in RESOURCES {
            let path = format!("/apis/apps/v1/namespaces/{namespace}/{resource}/{name}");
            match self.get(&path).await {
                Ok(value) => return Ok(Some((resource, value))),
                Err(ProviderError::NotFound(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(None)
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

/// Whether two image references name the same image and tag (a digest on
/// one side only does not tell them apart; engines write the default
/// registry out in full).
#[must_use]
pub fn same_image(a: &str, b: &str) -> bool {
    match (a.parse::<ImageRef>(), b.parse::<ImageRef>()) {
        (Ok(a), Ok(b)) => {
            a.registry == b.registry
                && a.repository == b.repository
                && a.tag_or_latest() == b.tag_or_latest()
                && (a.digest.is_none() || b.digest.is_none() || a.digest == b.digest)
        }
        _ => a == b,
    }
}

/// The containers' statuses of `pods` that run `image`.
fn statuses_of<'a>(pods: &'a [Value], image: &'a str) -> impl Iterator<Item = &'a Value> + 'a {
    pods.iter()
        .flat_map(|pod| {
            pod.pointer("/status/containerStatuses")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .filter(move |status| {
            status
                .get("image")
                .and_then(Value::as_str)
                .is_some_and(|i| same_image(i, image))
        })
}

/// The health of a workload object of `resource`, and of its pods, as
/// `kubectl rollout status` judges a rollout: the new definition observed,
/// every wanted instance updated, no instance of the old version left, and
/// every wanted instance available. Ready instances of the old version
/// count for nothing.
#[must_use]
pub fn health_of(resource: &str, workload: &Value, pods: &[Value], image: &str) -> ItemHealth {
    let observed =
        number(workload, "/status/observedGeneration") >= number(workload, "/metadata/generation");
    let replicas = || {
        workload
            .pointer("/spec/replicas")
            .and_then(Value::as_u64)
            .unwrap_or(1)
    };
    let (ready, desired, rolled_out) = match resource {
        "daemonsets" => {
            let desired = number(workload, "/status/desiredNumberScheduled");
            let updated = number(workload, "/status/updatedNumberScheduled");
            let available = number(workload, "/status/numberAvailable");
            (
                available,
                desired,
                observed && updated >= desired && available >= desired,
            )
        }
        "statefulsets" => {
            let desired = replicas();
            let updated = number(workload, "/status/updatedReplicas");
            let ready = number(workload, "/status/readyReplicas");
            let current = workload
                .pointer("/status/currentRevision")
                .and_then(Value::as_str);
            let update = workload
                .pointer("/status/updateRevision")
                .and_then(Value::as_str);
            let revised = current.is_none() || update.is_none() || current == update;
            (
                ready,
                desired,
                observed && updated >= desired && ready >= desired && revised,
            )
        }
        _ => {
            let desired = replicas();
            let updated = number(workload, "/status/updatedReplicas");
            let total = number(workload, "/status/replicas");
            let available = number(workload, "/status/availableReplicas");
            (
                available,
                desired,
                observed && updated >= desired && total <= updated && available >= desired,
            )
        }
    };
    let gave_up = workload
        .pointer("/status/conditions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|c| {
            c.get("type").and_then(Value::as_str) == Some("Progressing")
                && c.get("reason").and_then(Value::as_str) == Some("ProgressDeadlineExceeded")
        });
    let stuck = statuses_of(pods, image).any(|status| {
        status
            .pointer("/state/waiting/reason")
            .and_then(Value::as_str)
            .is_some_and(|reason| FAILING.contains(&reason))
    });
    let restarts = statuses_of(pods, image)
        .filter_map(|status| status.get("restartCount").and_then(Value::as_u64))
        .sum();
    ItemHealth {
        ready,
        desired,
        rolled_out,
        failing: gave_up || stuck,
        restarts,
    }
}

/// Volumes that hold no data of the workload's own: what Kubernetes
/// writes from the cluster's objects, and scratch space.
pub(super) const NOT_DATA: [&str; 5] = [
    "configMap",
    "secret",
    "projected",
    "downwardAPI",
    "emptyDir",
];

/// Whether `workload` keeps data: a claim template, or any volume but the
/// kinds `configMap`, `secret`, `projected`, `downwardAPI` and `emptyDir`
/// (a claim, a host path, NFS, iSCSI, CSI...).
#[must_use]
pub fn keeps_data(workload: &Value) -> bool {
    workload
        .pointer("/spec/volumeClaimTemplates")
        .and_then(Value::as_array)
        .is_some_and(|v| !v.is_empty())
        || workload
            .pointer("/spec/template/spec/volumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .any(|volume| {
                volume
                    .keys()
                    .any(|kind| kind != "name" && !NOT_DATA.contains(&kind.as_str()))
            })
}

/// Who paapeOS is in the cluster, to keep it from updating itself alone:
/// its own pod (namespace, name), and the repository it is published as.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Myself {
    /// The pod paapeOS runs in, when it runs in one.
    pub pod: Option<(String, String)>,
    /// `registry/repository` of `[updates] self_image`.
    pub repository: Option<String>,
}

impl Myself {
    /// paapeOS as this process sees itself: in a pod, the service account's
    /// namespace and the host name; and `self_image`'s repository.
    #[must_use]
    pub fn detect(self_image: Option<&str>) -> Myself {
        let namespace = std::fs::read_to_string(IN_CLUSTER_NAMESPACE)
            .ok()
            .map(|n| n.trim().to_string());
        let pod = std::env::var("HOSTNAME").ok();
        Myself {
            pod: namespace
                .zip(pod)
                .filter(|(n, p)| !n.is_empty() && !p.is_empty()),
            repository: self_image
                .and_then(|i| i.parse::<ImageRef>().ok())
                .map(|i| format!("{}/{}", i.registry, i.repository)),
        }
    }
}

/// The first text under `key` in `objects` that is not empty.
fn first_text<'a>(objects: [Option<&'a Value>; 2], key: &str) -> Option<&'a str> {
    objects
        .into_iter()
        .flatten()
        .filter_map(|object| object.get(key))
        .filter_map(Value::as_str)
        .map(str::trim)
        .find(|value| !value.is_empty())
}

/// What the workload's labels and annotations say of the product it belongs
/// to: a Helm release or chart, else a label shared by its workloads.
fn product_hint(workload: &Value) -> Option<ProductHint> {
    let labels = workload.pointer("/metadata/labels");
    let template = workload.pointer("/spec/template/metadata/labels");
    let annotations = workload.pointer("/metadata/annotations");
    let template_annotations = workload.pointer("/spec/template/metadata/annotations");
    let label = |key: &str| first_text([labels, template], key);
    let annotation = |key: &str| first_text([annotations, template_annotations], key);
    let chart = label("helm.sh/chart").map(|text| chart_name(text).to_string());
    let helm = chart.is_some()
        || label("app.kubernetes.io/managed-by")
            .is_some_and(|value| value.eq_ignore_ascii_case("helm"));
    let release = annotation("meta.helm.sh/release-name")
        .or_else(|| helm.then(|| label("app.kubernetes.io/instance")).flatten())
        .map(str::to_string);
    let common = if release.is_none() && chart.is_none() {
        [
            "app.kubernetes.io/part-of",
            "app.kubernetes.io/instance",
            "app.kubernetes.io/name",
            "k8s-app",
            "app",
        ]
        .iter()
        .find_map(|key| {
            label(key).map(|value| ProductLabel {
                key: (*key).to_string(),
                value: value.to_string(),
            })
        })
    } else {
        None
    };
    (release.is_some() || chart.is_some() || common.is_some()).then_some(ProductHint {
        release,
        chart,
        label: common,
    })
}

/// The items of the workloads of `resource`, with the digests their pods run.
#[must_use]
pub fn items_of(
    source: &str,
    resource: &str,
    workloads: &[Value],
    pods: &[Value],
    myself: &Myself,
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
        let keeps_data = resource == "statefulsets" || keeps_data(workload);
        let is_me = myself.pod.as_ref().is_some_and(|(namespace, pod)| {
            own_pods.iter().any(|p| {
                p.pointer("/metadata/namespace").and_then(Value::as_str) == Some(namespace)
                    && p.pointer("/metadata/name").and_then(Value::as_str) == Some(pod)
            })
        });
        let ordered = resource == "statefulsets"
            && workload
                .pointer("/spec/podManagementPolicy")
                .and_then(Value::as_str)
                != Some("Parallel");
        let product = product_hint(workload);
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
                    stateful: keeps_data,
                    database: is_database(&image),
                    exposed: None,
                    in_a_file: false,
                    caution: if is_me
                        || myself.repository.as_deref()
                            == Some(&format!("{}/{}", image.registry, image.repository))
                    {
                        Some(Caution::RunsPaapeos)
                    } else if ordered {
                        Some(Caution::OrderedStart)
                    } else {
                        None
                    },
                },
                health: Some(health_of(resource, workload, &pods, text)),
                installed: Installed::Image { image, running },
                product: product.clone(),
            });
        }
    }
    items
}

/// The images a cluster runs: an inventory.
pub struct KubernetesImages {
    source: String,
    api: KubeApi,
    myself: Myself,
}

impl KubernetesImages {
    /// The inventory of the cluster `source`.
    #[must_use]
    pub fn new(source: &str, api: KubeApi) -> KubernetesImages {
        KubernetesImages {
            source: source.to_string(),
            api,
            myself: Myself::default(),
        }
    }

    /// Marks the items that run paapeOS itself.
    #[must_use]
    pub fn knowing(mut self, myself: Myself) -> KubernetesImages {
        self.myself = myself;
        self
    }
}

#[paapeos_core::async_trait]
impl Inventory for KubernetesImages {
    async fn installed(&self) -> ProviderResult<Vec<InstalledItem>> {
        let pods = self.api.list("/api/v1/pods").await?;
        let mut items = Vec::new();
        for resource in RESOURCES {
            let workloads = self.api.list(&format!("/apis/apps/v1/{resource}")).await?;
            items.extend(items_of(
                &self.source,
                resource,
                &workloads,
                &pods,
                &self.myself,
            ));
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
        self.api
            .workload(&item.scope, &item.name)
            .await?
            .ok_or_else(|| ProviderError::NotFound(format!("{item}: no such workload")))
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
        // An update is pinned to a digest by the use case; putting back what
        // ran before writes it exactly as it was, pinned or not.
        let _: ImageRef = target
            .parse()
            .map_err(|e| ProviderError::Invalid(format!("{e}")))?;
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
            "status": {
                "replicas": 2, "readyReplicas": ready, "availableReplicas": ready,
                "updatedReplicas": ready, "observedGeneration": observed
            }
        })
    }

    fn pod(image: &str, digest: &str, waiting: Option<&str>) -> Value {
        let mut status = json!({"name": "app", "image": image, "imageID": format!("docker-pullable://x@{digest}"), "restartCount": 0});
        if let Some(reason) = waiting {
            status["state"] = json!({"waiting": {"reason": reason}});
        }
        json!({
            "metadata": {"namespace": "web", "name": "site-1", "labels": {"app": "site"}},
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
            &Myself::default(),
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].item.to_string(), "image:cluster/web/site/app");
        let Installed::Image { running, .. } = &items[0].installed else {
            panic!()
        };
        assert_eq!(running.as_deref(), Some(D));
        assert!(items[0].health.unwrap().healthy());
        assert!(!items[0].traits.stateful);
        assert_eq!(items[0].traits.caution, None);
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
    fn one_replica_is_not_rolled_out_while_its_old_pod_is_the_ready_one() {
        // Right after the patch of a one-replica Deployment: the new pod
        // pulls its image (counted as updated), the old one is still ready
        // and available.
        let image = "registry.example.org/lab/site:1.0.1@sha256:00";
        let mut site = deployment(image, 1, 2, 2);
        site["spec"]["replicas"] = json!(1);
        site["status"] = json!({
            "replicas": 2, "updatedReplicas": 1, "readyReplicas": 1,
            "availableReplicas": 1, "observedGeneration": 2
        });
        let health = health_of("deployments", &site, &[], image);
        assert!(!health.rolled_out, "an old pod is still there");
        // Once the old pod is gone but the new one is not available yet.
        site["status"] = json!({
            "replicas": 1, "updatedReplicas": 1, "readyReplicas": 0,
            "availableReplicas": 0, "observedGeneration": 2
        });
        assert!(!health_of("deployments", &site, &[], image).rolled_out);
        site["status"]["availableReplicas"] = json!(1);
        site["status"]["readyReplicas"] = json!(1);
        assert!(health_of("deployments", &site, &[], image).rolled_out);
    }

    #[test]
    fn restarts_of_the_current_version_are_counted() {
        let image = "registry.example.org/lab/site:1.0.1";
        let mut crashing = pod(image, D, None);
        crashing["status"]["containerStatuses"][0]["restartCount"] = json!(3);
        let mut old = pod("registry.example.org/lab/site:1.0.0", D, None);
        old["status"]["containerStatuses"][0]["restartCount"] = json!(50);
        let health = health_of(
            "deployments",
            &deployment(image, 2, 1, 1),
            &[crashing, old],
            image,
        );
        assert_eq!(health.restarts, 3);
        assert!(same_image("docker.io/library/nginx:1.25", "nginx:1.25"));
        assert!(!same_image("nginx:1.25", "nginx:1.26"));
    }

    #[test]
    fn every_volume_is_data_but_the_clusters_own_objects_and_scratch() {
        let with = |volume: Value| json!({"spec": {"template": {"spec": {"volumes": [volume]}}}});
        for kind in [
            "persistentVolumeClaim",
            "hostPath",
            "nfs",
            "iscsi",
            "csi",
            "cephfs",
        ] {
            assert!(keeps_data(&with(json!({"name": "v", kind: {}}))), "{kind}");
        }
        for kind in NOT_DATA {
            assert!(!keeps_data(&with(json!({"name": "v", kind: {}}))), "{kind}");
        }
    }

    #[test]
    fn ordered_stateful_sets_and_paapeos_itself_are_cautioned() {
        let image = "registry.example.org/lab/site:1.0.0";
        let mut set = deployment(image, 2, 1, 1);
        let ordered = items_of(
            "cluster",
            "statefulsets",
            &[set.clone()],
            &[],
            &Myself::default(),
        );
        assert_eq!(ordered[0].traits.caution, Some(Caution::OrderedStart));
        assert!(ordered[0].traits.stateful);
        set["spec"]["podManagementPolicy"] = json!("Parallel");
        let parallel = items_of("cluster", "statefulsets", &[set], &[], &Myself::default());
        assert_eq!(parallel[0].traits.caution, None);
        let by_pod = Myself {
            pod: Some(("web".into(), "site-1".into())),
            repository: None,
        };
        let me = items_of(
            "cluster",
            "deployments",
            &[deployment(image, 2, 1, 1)],
            &[pod(image, D, None)],
            &by_pod,
        );
        assert_eq!(me[0].traits.caution, Some(Caution::RunsPaapeos));
        let by_image = Myself {
            pod: None,
            repository: Some("registry.example.org/lab/site".into()),
        };
        let me = items_of(
            "cluster",
            "deployments",
            &[deployment(image, 2, 1, 1)],
            &[],
            &by_image,
        );
        assert_eq!(me[0].traits.caution, Some(Caution::RunsPaapeos));
    }

    #[test]
    fn a_workload_says_its_product_by_helm_or_a_common_label() {
        let image = "registry.example.org/lab/site:1.0.0";
        let hinted = |labels: Value, annotations: Value| {
            let mut deployment = deployment(image, 2, 1, 1);
            if !labels.is_null() {
                deployment["metadata"]["labels"] = labels;
            }
            if !annotations.is_null() {
                deployment["metadata"]["annotations"] = annotations;
            }
            let mut items = items_of(
                "cluster",
                "deployments",
                &[deployment],
                &[],
                &Myself::default(),
            );
            items.swap_remove(0).product
        };
        let helm = hinted(
            json!({
                "helm.sh/chart": "longhorn-1.6.2",
                "app.kubernetes.io/instance": "longhorn"
            }),
            json!({
                "meta.helm.sh/release-name": "longhorn",
                "meta.helm.sh/release-namespace": "storage"
            }),
        )
        .unwrap();
        assert_eq!(helm.release.as_deref(), Some("longhorn"));
        assert_eq!(helm.chart.as_deref(), Some("longhorn"));
        let chart = hinted(
            json!({"helm.sh/chart": "cert-manager-v1.12.0"}),
            Value::Null,
        )
        .unwrap();
        assert_eq!(chart.release, None);
        assert_eq!(chart.chart.as_deref(), Some("cert-manager"));
        let common = hinted(
            json!({"app.kubernetes.io/part-of": "grafana", "app": "grafana"}),
            Value::Null,
        )
        .unwrap();
        assert_eq!(common.release, None);
        assert_eq!(common.chart, None);
        let label = common.label.unwrap();
        assert_eq!(label.key, "app.kubernetes.io/part-of");
        assert_eq!(label.value, "grafana");
        assert_eq!(hinted(Value::Null, Value::Null), None);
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
