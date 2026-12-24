//! Volume snapshots of a Kubernetes workload before its image changes: one
//! `snapshot.storage.k8s.io/v1` `VolumeSnapshot` of every claim it keeps
//! data in, waited for until ready. Restoring one is a person's act.

use super::kubernetes::{KubeApi, NOT_DATA};
use paapeos_core::model::WorkloadRef;
use paapeos_core::ports::{ProviderError, ProviderResult};
use paapeos_core::updates::{ItemKind, ItemRef, Snapshots};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

/// How many sets of ready snapshots are kept per item, the newest included.
pub const KEPT: usize = 3;
/// The label (and annotation, in full) naming the item of a snapshot.
const ITEM: &str = "paapeos.io/item";
/// The label naming the run that took it.
const RUN: &str = "paapeos.io/run";
/// The annotation telling one set of snapshots from another, and their age:
/// when it was taken, in seconds since 1970.
const TAKEN: &str = "paapeos.io/taken";

/// What snapshots a cluster's claims: only in the namespaces listed.
pub struct VolumeSnapshots {
    source: String,
    namespaces: Vec<String>,
    class: Option<String>,
    api: KubeApi,
    limit: Duration,
    poll: Duration,
}

/// The claims `workload`, of `resource`, keeps its data in: those its pods
/// mount and, for a `StatefulSet`, the one of each template and instance.
///
/// # Errors
///
/// A sentence, when a volume that holds data is not a claim (it would be
/// left out of the snapshot), or when there is no claim at all.
///
/// ```
/// use paapeos_providers::updates::snapshots::claims_of;
/// use serde_json::json;
///
/// let set = json!({
///     "metadata": {"name": "db"},
///     "spec": {"replicas": 2, "volumeClaimTemplates": [{"metadata": {"name": "data"}}]}
/// });
/// assert_eq!(claims_of("statefulsets", &set).unwrap(), ["data-db-0", "data-db-1"]);
/// ```
pub fn claims_of(resource: &str, workload: &Value) -> Result<Vec<String>, String> {
    let list = |pointer: &str| {
        workload
            .pointer(pointer)
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
    };
    let templates: Vec<&str> = if resource == "statefulsets" {
        list("/spec/volumeClaimTemplates")
            .iter()
            .filter_map(|t| t.pointer("/metadata/name").and_then(Value::as_str))
            .collect()
    } else {
        Vec::new()
    };
    let mut claims: Vec<String> = Vec::new();
    for volume in list("/spec/template/spec/volumes") {
        let name = volume.get("name").and_then(Value::as_str).unwrap_or("");
        // A template takes the place of the volume of its name.
        if templates.contains(&name) {
            continue;
        }
        if let Some(claim) = volume
            .pointer("/persistentVolumeClaim/claimName")
            .and_then(Value::as_str)
        {
            claims.push(claim.to_string());
            continue;
        }
        let other = volume
            .as_object()
            .into_iter()
            .flatten()
            .map(|(kind, _)| kind.as_str())
            .find(|kind| *kind != "name" && !NOT_DATA.contains(kind));
        if let Some(kind) = other {
            return Err(format!(
                "volume {name} is a {kind}, not a claim: it cannot be snapshotted"
            ));
        }
    }
    let number = |pointer: &str| workload.pointer(pointer).and_then(Value::as_u64);
    let first = number("/spec/ordinals/start").unwrap_or(0);
    let replicas = number("/spec/replicas").unwrap_or(1).min(1000);
    let set = workload
        .pointer("/metadata/name")
        .and_then(Value::as_str)
        .unwrap_or("");
    for template in templates {
        claims.extend((first..first + replicas).map(|n| format!("{template}-{set}-{n}")));
    }
    claims.sort();
    claims.dedup();
    if claims.is_empty() {
        return Err("it has no volume claim to snapshot".to_string());
    }
    Ok(claims)
}

/// The value of the label naming `item`: its workload and container, cut
/// and told apart by a digest when that is no label value.
fn item_label(item: &ItemRef) -> String {
    let plain = format!("{}.{}", item.name, item.part.as_deref().unwrap_or(""));
    let edge = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    let fits = plain.len() <= 63
        && plain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && edge(plain.chars().next())
        && edge(plain.chars().last());
    if fits {
        return plain;
    }
    let digest: String = Sha256::digest(item.to_string().as_bytes())
        .iter()
        .take(16)
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("item-{digest}")
}

fn text<'a>(value: &'a Value, map: &str, key: &str) -> Option<&'a str> {
    value.get("metadata")?.get(map)?.get(key)?.as_str()
}

fn name_of(value: &Value) -> Option<&str> {
    value.pointer("/metadata/name").and_then(Value::as_str)
}

fn ready(snapshot: &Value) -> bool {
    snapshot
        .pointer("/status/readyToUse")
        .and_then(Value::as_bool)
        == Some(true)
}

/// Of the snapshots of one item, the names to delete once `current` is
/// ready: all but those of the [`KEPT`] newest sets, `current`'s included,
/// where a set that is not wholly ready counts for nothing and goes.
fn outdated<'a>(item: &str, snapshots: &'a [Value], current: &[String]) -> Vec<&'a str> {
    let mut sets: BTreeMap<(u64, &str), (bool, Vec<&str>)> = BTreeMap::new();
    for snapshot in snapshots {
        // Ours, and of this very item: the label may be shared, this not.
        // One already being deleted is none of those kept.
        if text(snapshot, "annotations", ITEM) != Some(item)
            || snapshot.pointer("/metadata/deletionTimestamp").is_some()
        {
            continue;
        }
        let (Some(name), Some(run), Some(taken)) = (
            name_of(snapshot),
            text(snapshot, "labels", RUN),
            text(snapshot, "annotations", TAKEN).and_then(|t| t.parse().ok()),
        ) else {
            continue;
        };
        let set = sets.entry((taken, run)).or_insert((true, Vec::new()));
        set.0 &= ready(snapshot);
        set.1.push(name);
    }
    let mut kept = 1;
    let mut gone = Vec::new();
    for (ready, names) in sets.into_values().rev() {
        if names.iter().any(|n| current.iter().any(|c| c == n)) {
            continue;
        }
        if ready && kept < KEPT {
            kept += 1;
        } else {
            gone.extend(names);
        }
    }
    gone
}

impl VolumeSnapshots {
    /// The snapshots of the cluster `source`, for `namespaces` only, of
    /// `class` (the cluster's default when none), each set ready within
    /// `limit`.
    #[must_use]
    pub fn new(
        source: &str,
        namespaces: Vec<String>,
        class: Option<String>,
        api: KubeApi,
        limit: Duration,
    ) -> VolumeSnapshots {
        VolumeSnapshots {
            source: source.to_string(),
            namespaces,
            class,
            api,
            limit,
            poll: Duration::from_secs(2),
        }
    }

    /// Looks whether they are ready every `poll` (2 s by default).
    #[must_use]
    pub fn polling(mut self, poll: Duration) -> VolumeSnapshots {
        self.poll = poll;
        self
    }

    fn path(namespace: &str) -> String {
        format!("/apis/snapshot.storage.k8s.io/v1/namespaces/{namespace}/volumesnapshots")
    }

    /// Asks for one snapshot of `claim`; answers its name.
    async fn ask(
        &self,
        item: &ItemRef,
        run: &str,
        taken: u64,
        claim: &str,
    ) -> ProviderResult<String> {
        let namespace = &item.scope;
        let mut body = json!({
            "apiVersion": "snapshot.storage.k8s.io/v1",
            "kind": "VolumeSnapshot",
            "metadata": {
                "generateName": format!("{claim}-{run}-"),
                "labels": {ITEM: item_label(item), RUN: run},
                "annotations": {ITEM: item.to_string(), TAKEN: taken.to_string()},
            },
            "spec": {"source": {"persistentVolumeClaimName": claim}},
        });
        if let Some(class) = &self.class {
            body["spec"]["volumeSnapshotClassName"] = json!(class);
        }
        let made = self
            .api
            .create(&Self::path(namespace), &body)
            .await
            .map_err(|error| match error {
                ProviderError::NotFound(_) => ProviderError::Unsupported(
                    "this cluster has no VolumeSnapshot API (snapshot.storage.k8s.io/v1): it \
                     needs the snapshot CRDs, the snapshot controller and storage whose driver \
                     takes snapshots"
                        .to_string(),
                ),
                ProviderError::Unauthorized(_) => ProviderError::Unauthorized(format!(
                    "the updater's account may not create volumesnapshots in namespace \
                     {namespace}: see deploy/kubernetes/updates.yaml"
                )),
                other => other,
            })?;
        name_of(&made).map(str::to_string).ok_or_else(|| {
            ProviderError::Invalid("kubernetes: a snapshot with no name".to_string())
        })
    }

    /// Waits until the snapshot `name` of `claim` is ready, or `deadline`.
    async fn wait(
        &self,
        namespace: &str,
        claim: &str,
        name: &str,
        deadline: Instant,
    ) -> ProviderResult<()> {
        let path = format!("{}/{name}", Self::path(namespace));
        loop {
            // The controller tries again after an error: only the limit
            // ends the wait, and the last error says why.
            let why = match self.api.get(&path).await {
                Ok(snapshot) if ready(&snapshot) => return Ok(()),
                Ok(snapshot) => snapshot
                    .pointer("/status/error/message")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                Err(error) => Some(error.to_string()),
            };
            if Instant::now() >= deadline {
                return Err(ProviderError::Timeout(format!(
                    "the snapshot of claim {claim} was not ready in {} s: {}",
                    self.limit.as_secs(),
                    why.unwrap_or_else(|| "the cluster gave no reason (is the snapshot \
                        controller running, and does the claim's storage take snapshots?)"
                        .to_string())
                )));
            }
            tokio::time::sleep(self.poll).await;
        }
    }

    async fn delete(&self, namespace: &str, name: &str) {
        let path = format!("{}/{name}", Self::path(namespace));
        match self.api.delete(&path).await {
            Ok(()) | Err(ProviderError::NotFound(_)) => {}
            // The update does not depend on it: an old one stays.
            Err(error) => tracing::warn!(%error, name, "[updates]: a snapshot was not deleted"),
        }
    }

    /// Deletes the sets of `item` older than the ones kept.
    async fn prune(&self, item: &ItemRef, current: &[String]) {
        let selector: String =
            url::form_urlencoded::byte_serialize(format!("{ITEM}={}", item_label(item)).as_bytes())
                .collect();
        let path = format!("{}?labelSelector={selector}", Self::path(&item.scope));
        match self.api.list(&path).await {
            Ok(all) => {
                for name in outdated(&item.to_string(), &all, current) {
                    self.delete(&item.scope, name).await;
                }
            }
            Err(error) => tracing::warn!(%error, "[updates]: old snapshots were not looked for"),
        }
    }
}

#[paapeos_core::async_trait]
impl Snapshots for VolumeSnapshots {
    fn can(&self, item: &ItemRef) -> bool {
        item.kind == ItemKind::Image
            && item.source == self.source
            && self.namespaces.contains(&item.scope)
    }

    async fn snapshot(&self, item: &ItemRef, label: &str) -> ProviderResult<String> {
        if !self.can(item) {
            return Err(ProviderError::Invalid(format!(
                "{item}: not in a namespace [[updates.clusters]] lists for snapshots"
            )));
        }
        if !WorkloadRef::is_cluster_name(&item.scope) || !WorkloadRef::is_cluster_name(&item.name) {
            return Err(ProviderError::Invalid(format!(
                "{item}: not a cluster name"
            )));
        }
        let (resource, workload) = self
            .api
            .workload(&item.scope, &item.name)
            .await?
            .ok_or_else(|| ProviderError::NotFound(format!("{item}: no such workload")))?;
        let claims = claims_of(resource, &workload)
            .map_err(|why| ProviderError::Unsupported(format!("{item}: {why}")))?;
        // Every claim is there before any snapshot is asked for.
        for claim in &claims {
            if !WorkloadRef::is_cluster_name(claim) {
                return Err(ProviderError::Invalid(format!("{item}: claim {claim}")));
            }
            let path = format!(
                "/api/v1/namespaces/{}/persistentvolumeclaims/{claim}",
                item.scope
            );
            self.api.get(&path).await.map_err(|error| match error {
                ProviderError::NotFound(_) => {
                    ProviderError::NotFound(format!("{item}: there is no claim {claim}"))
                }
                ProviderError::Unauthorized(_) => ProviderError::Unauthorized(format!(
                    "the updater's account may not get persistentvolumeclaims in namespace {}: \
                     see deploy/kubernetes/updates.yaml",
                    item.scope
                )),
                other => other,
            })?;
        }
        let taken = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut made: Vec<String> = Vec::new();
        let taking = async {
            for claim in &claims {
                made.push(self.ask(item, label, taken, claim).await?);
            }
            let deadline = Instant::now() + self.limit;
            for (claim, name) in claims.iter().zip(&made) {
                self.wait(&item.scope, claim, name, deadline).await?;
            }
            Ok::<(), ProviderError>(())
        }
        .await;
        if let Err(error) = taking {
            // Half a set is no way back: it does not stay.
            for name in &made {
                self.delete(&item.scope, name).await;
            }
            return Err(error);
        }
        self.prune(item, &made).await;
        Ok(made.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::HttpSettings;
    use axum::body::Bytes;
    use axum::extract::State;
    use axum::http::{Method, StatusCode, Uri};
    use axum::response::{IntoResponse, Response};
    use axum::{Json, Router};
    use paapeos_core::config::Config;
    use std::sync::{Arc, Mutex};

    const ITEM_REF: &str = "image:cluster/web/site/app";

    /// A cluster with one Deployment, its claims and its snapshots.
    #[derive(Default)]
    struct Fake {
        volumes: Vec<Value>,
        snapshots: Mutex<Vec<Value>>,
        calls: Mutex<Vec<String>>,
        /// What the controller says instead of ready.
        stuck: Option<&'static str>,
        /// Whether the snapshot API is not installed.
        absent: bool,
    }

    async fn answer(
        State(fake): State<Arc<Fake>>,
        method: Method,
        uri: Uri,
        body: Bytes,
    ) -> Response {
        let path = uri.path().to_string();
        fake.calls.lock().unwrap().push(format!("{method} {path}"));
        let last = path.rsplit('/').next().unwrap_or("").to_string();
        let mut snapshots = fake.snapshots.lock().unwrap();
        let missing = || StatusCode::NOT_FOUND.into_response();
        if path.ends_with("/deployments/site") {
            return Json(json!({
                "metadata": {"namespace": "web", "name": "site"},
                "spec": {"template": {"spec": {"volumes": fake.volumes}}}
            }))
            .into_response();
        }
        if path.contains("/persistentvolumeclaims/") {
            return match last.as_str() {
                "gone" => missing(),
                _ => Json(json!({"metadata": {"name": last}})).into_response(),
            };
        }
        if !path.contains("/volumesnapshots") || fake.absent {
            return missing();
        }
        if method == Method::POST {
            let mut made: Value = serde_json::from_slice(&body).unwrap();
            let name = format!(
                "{}{}",
                made["metadata"]["generateName"].as_str().unwrap(),
                snapshots.len()
            );
            made["metadata"]["name"] = json!(name);
            made["status"] = match fake.stuck {
                Some(why) => json!({"readyToUse": false, "error": {"message": why}}),
                None => json!({"readyToUse": true}),
            };
            snapshots.push(made.clone());
            return (StatusCode::CREATED, Json(made)).into_response();
        }
        if method == Method::DELETE {
            snapshots.retain(|s| name_of(s) != Some(&last));
            return Json(json!({})).into_response();
        }
        if last == "volumesnapshots" {
            return Json(json!({"items": *snapshots, "metadata": {}})).into_response();
        }
        match snapshots.iter().find(|s| name_of(s) == Some(&last)) {
            Some(found) => Json(found.clone()).into_response(),
            None => missing(),
        }
    }

    async fn adapter(
        files: &tempfile::TempDir,
        fake: Arc<Fake>,
        class: Option<&str>,
    ) -> VolumeSnapshots {
        let app = Router::new().fallback(answer).with_state(fake);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await });
        let token = files.path().join(format!("paapeos-snapshots-{port}"));
        std::fs::write(&token, "a-token\n").unwrap();
        let config = Config::from_toml(&format!(
            "[[services]]\nid = \"cluster\"\nadapter = \"kubernetes\"\nurl = \"http://127.0.0.1:{port}\"\n"
        ))
        .unwrap();
        let api = KubeApi::new(&config.services[0], Some(token), &HttpSettings::default()).unwrap();
        VolumeSnapshots::new(
            "cluster",
            vec!["web".to_string()],
            class.map(str::to_string),
            api,
            Duration::from_millis(200),
        )
        .polling(Duration::from_millis(10))
    }

    fn claim(volume: &str, claim: &str) -> Value {
        json!({"name": volume, "persistentVolumeClaim": {"claimName": claim}})
    }

    fn old(name: &str, item: &str, taken: u64, is_ready: bool) -> Value {
        json!({
            "metadata": {
                "name": name,
                "labels": {RUN: format!("run-{taken}")},
                "annotations": {ITEM: item, TAKEN: taken.to_string()},
            },
            "status": {"readyToUse": is_ready}
        })
    }

    /// One a person deleted, still waiting for its finalizers.
    fn going(name: &str, item: &str, taken: u64) -> Value {
        let mut snapshot = old(name, item, taken, true);
        snapshot["metadata"]["deletionTimestamp"] = json!("2026-12-23T00:00:00Z");
        snapshot
    }

    fn names(fake: &Fake) -> Vec<String> {
        let snapshots = fake.snapshots.lock().unwrap();
        snapshots
            .iter()
            .filter_map(name_of)
            .map(str::to_string)
            .collect()
    }

    #[tokio::test]
    async fn every_claim_gets_a_ready_snapshot_and_old_sets_go() {
        let files = tempfile::TempDir::with_prefix("paapeos-snapshots-").unwrap();
        let fake = Arc::new(Fake {
            volumes: vec![
                claim("data", "site-data"),
                claim("media", "site-media"),
                json!({"name": "config", "configMap": {"name": "site"}}),
            ],
            snapshots: Mutex::new(vec![
                old("first", ITEM_REF, 1, true),
                old("second", ITEM_REF, 2, true),
                old("third", ITEM_REF, 3, true),
                old("half", ITEM_REF, 4, false),
                old("another-items", "image:cluster/web/wiki/app", 1, true),
                going("going", ITEM_REF, 5),
                json!({"metadata": {"name": "by-hand"}}),
            ]),
            ..Fake::default()
        });
        let snapshots = adapter(&files, fake.clone(), Some("csi-class")).await;
        let item: ItemRef = ITEM_REF.parse().unwrap();
        assert!(snapshots.can(&item));
        let name = snapshots.snapshot(&item, "run-0000000007").await.unwrap();
        assert_eq!(
            name,
            "site-data-run-0000000007-7, site-media-run-0000000007-8"
        );
        assert_eq!(
            names(&fake),
            [
                "second",
                "third",
                "another-items",
                "going",
                "by-hand",
                "site-data-run-0000000007-7",
                "site-media-run-0000000007-8"
            ]
        );
        let made = fake.snapshots.lock().unwrap().last().unwrap().clone();
        assert_eq!(made["spec"]["volumeSnapshotClassName"], "csi-class");
        assert_eq!(
            made["spec"]["source"]["persistentVolumeClaimName"],
            "site-media"
        );
        assert_eq!(made["metadata"]["labels"][ITEM], "site.app");
        assert_eq!(made["metadata"]["labels"][RUN], "run-0000000007");
        assert_eq!(made["metadata"]["annotations"][ITEM], ITEM_REF);
    }

    #[tokio::test]
    async fn one_never_ready_says_why_and_leaves_no_half_set() {
        let files = tempfile::TempDir::with_prefix("paapeos-snapshots-").unwrap();
        let fake = Arc::new(Fake {
            volumes: vec![claim("data", "site-data")],
            stuck: Some("the driver takes no snapshots"),
            ..Fake::default()
        });
        let snapshots = adapter(&files, fake.clone(), None).await;
        let error = snapshots
            .snapshot(&ITEM_REF.parse().unwrap(), "run-1")
            .await
            .unwrap_err();
        assert!(error.to_string().contains("claim site-data"), "{error}");
        assert!(
            error.to_string().contains("the driver takes no snapshots"),
            "{error}"
        );
        assert!(names(&fake).is_empty());
    }

    #[tokio::test]
    async fn what_cannot_be_snapshotted_is_named_before_anything_is_made() {
        let files = tempfile::TempDir::with_prefix("paapeos-snapshots-").unwrap();
        let cases = [
            (
                vec![
                    claim("data", "site-data"),
                    json!({"name": "films", "nfs": {}}),
                ],
                false,
                "volume films is a nfs",
            ),
            (
                vec![json!({"name": "host", "hostPath": {"path": "/srv"}})],
                false,
                "volume host is a hostPath",
            ),
            (vec![claim("data", "gone")], false, "there is no claim gone"),
            (Vec::new(), false, "no volume claim"),
            (
                vec![claim("data", "site-data")],
                true,
                "no VolumeSnapshot API",
            ),
        ];
        for (volumes, absent, why) in cases {
            let fake = Arc::new(Fake {
                volumes,
                absent,
                ..Fake::default()
            });
            let snapshots = adapter(&files, fake.clone(), None).await;
            let error = snapshots
                .snapshot(&ITEM_REF.parse().unwrap(), "run-1")
                .await
                .unwrap_err();
            assert!(error.to_string().contains(why), "{error}");
            assert!(names(&fake).is_empty(), "{why}");
        }
    }

    #[tokio::test]
    async fn a_namespace_that_is_not_listed_is_refused_before_any_call() {
        let files = tempfile::TempDir::with_prefix("paapeos-snapshots-").unwrap();
        let fake = Arc::new(Fake::default());
        let snapshots = adapter(&files, fake.clone(), None).await;
        for other in ["image:cluster/db/site/app", "image:other/web/site/app"] {
            let item: ItemRef = other.parse().unwrap();
            assert!(!snapshots.can(&item));
            assert!(snapshots.snapshot(&item, "run-1").await.is_err());
        }
        assert!(fake.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn a_stateful_set_has_a_claim_for_each_template_and_instance() {
        let set = json!({
            "metadata": {"name": "db"},
            "spec": {
                "replicas": 2,
                "ordinals": {"start": 3},
                "volumeClaimTemplates": [{"metadata": {"name": "data"}}],
                "template": {"spec": {"volumes": [claim("shared", "backups")]}}
            }
        });
        assert_eq!(
            claims_of("statefulsets", &set).unwrap(),
            ["backups", "data-db-3", "data-db-4"]
        );
    }

    #[test]
    fn an_item_too_long_for_a_label_is_told_by_its_digest() {
        let long = "a".repeat(80);
        let item: ItemRef = format!("image:cluster/web/{long}/app").parse().unwrap();
        let label = item_label(&item);
        assert!(label.len() <= 63 && label.starts_with("item-"), "{label}");
    }
}
