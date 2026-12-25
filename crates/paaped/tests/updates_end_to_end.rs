//! Updates end to end (ADR 34): the real `paaped` binary against one fake
//! server that plays a container registry (with pull tokens), OSV.dev,
//! CISA's catalogue of exploited vulnerabilities and a Kubernetes API.
//!
//! It finds the newer image and the exploited vulnerability it fixes by
//! reading the images' layers; applies it pinned to a digest; puts back
//! what got worse and stops; refuses to start in an unhealthy lab; changes a
//! stateful item only once every claim of it has a ready snapshot; and
//! finishes a run a killed server left in the middle. A real agent has its machine's security packages
//! installed by root's helper, over a package manager the test plays.
//! An app of an index somebody else publishes, served by the test, is
//! installed, told of, refused when its bytes are not the ones listed, and
//! updated (ADR 59). The index `paapeos app index` writes for the bookmarks
//! example is read by the server, and the app is installed from it.

mod support;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use paapeos_client::ClientError;
use paapeos_core::api::commands::CommandAnswer;
use paapeos_core::presentation::ui::{Block, Cell, Command, Target};
use paapeos_core::updates::policy::When;
use paapeos_core::updates::run::{Run, RunState};
use paapeos_core::updates::view::{ItemStatus, Overview};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::{
    eventually, registration, toml_string, Lab, LabOptions, RealAgent, Scripted, TempDir,
};

const TOKEN: &str = "pull-token-of-the-fake-registry";
const MEMBER_TOKEN: &str = "member-token-of-the-updates-lab";
const SITE: &str = "image:cluster/web/site/app";
const DB: &str = "image:cluster/web/db/db";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{}", hex(&Sha256::digest(bytes)))
}

/// A gzip tar layer holding a Debian system with `openssl` at `version`, and
/// a Python library that every version carries.
fn layer(version: &str) -> Vec<u8> {
    let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    let files: [(&str, String); 3] = [
        (
            "etc/os-release",
            "ID=debian\nVERSION_ID=\"12\"\nPRETTY_NAME=\"Debian GNU/Linux 12\"\n".to_string(),
        ),
        (
            "var/lib/dpkg/status",
            format!(
                "Package: libssl3\nStatus: install ok installed\nSource: openssl\nVersion: {version}\n\n\
                 Package: base-files\nStatus: install ok installed\nVersion: 12.4\n"
            ),
        ),
        (
            "usr/local/lib/python3.11/site-packages/urllib3-2.0.0.dist-info/METADATA",
            "Metadata-Version: 2.1\nName: urllib3\nVersion: 2.0.0\n".to_string(),
        ),
    ];
    for (path, content) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(content.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, path, content.as_bytes())
            .unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

/// One image of the fake registry.
struct Image {
    manifest: Vec<u8>,
    digest: String,
    layer: Vec<u8>,
}

fn image(openssl: &str) -> Image {
    let layer = layer(openssl);
    let manifest = json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "config": {"mediaType": "application/vnd.oci.image.config.v1+json", "digest": digest(b"{}"), "size": 2},
        "layers": [{
            "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip",
            "digest": digest(&layer),
            "size": layer.len(),
        }],
    })
    .to_string()
    .into_bytes();
    Image {
        digest: digest(&manifest),
        manifest,
        layer,
    }
}

/// How a workload does once it runs an image.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Behaviour {
    Healthy,
    /// The new pods cannot pull their image.
    Failing,
    /// The rollout does not finish (until changed).
    Slow,
}

/// The fake world: registry, advisories and cluster.
struct World {
    port: Mutex<u16>,
    images: BTreeMap<String, Image>,
    /// Workload name → its container image, as declared.
    declared: Mutex<BTreeMap<String, String>>,
    /// Image reference → how it behaves.
    behaviour: Mutex<BTreeMap<String, Behaviour>>,
    /// Whether the unrelated workload `other` is ready.
    other_ready: Mutex<bool>,
    patches: Mutex<Vec<(String, Value)>>,
    /// The `VolumeSnapshot`s of the cluster, by name.
    snapshots: Mutex<BTreeMap<String, Value>>,
    /// Whether the snapshot controller makes them ready.
    snapshots_ready: Mutex<bool>,
    /// The claims snapshotted and the workloads patched, in order.
    changes: Mutex<Vec<String>>,
    tokens_issued: Mutex<u32>,
    osv_queries: Mutex<u32>,
}

impl World {
    fn new() -> Arc<World> {
        let mut images = BTreeMap::new();
        images.insert("1.0.0".to_string(), image("3.0.11-1"));
        images.insert("1.0.1".to_string(), image("3.0.13-1"));
        images.insert("2.0.0".to_string(), image("3.0.13-1"));
        Arc::new(World {
            port: Mutex::new(0),
            images,
            declared: Mutex::new(BTreeMap::new()),
            behaviour: Mutex::new(BTreeMap::new()),
            other_ready: Mutex::new(true),
            patches: Mutex::new(Vec::new()),
            snapshots: Mutex::new(BTreeMap::new()),
            snapshots_ready: Mutex::new(true),
            changes: Mutex::new(Vec::new()),
            tokens_issued: Mutex::new(0),
            osv_queries: Mutex::new(0),
        })
    }

    fn host(&self) -> String {
        format!("127.0.0.1:{}", self.port.lock().unwrap())
    }

    fn reference(&self, tag: &str, pinned: bool) -> String {
        let mut text = format!("{}/lab/site:{tag}", self.host());
        if pinned {
            text.push('@');
            text.push_str(&self.images[tag].digest);
        }
        text
    }

    fn behaviour(&self, image: &str) -> Behaviour {
        self.behaviour
            .lock()
            .unwrap()
            .get(image)
            .copied()
            .unwrap_or(Behaviour::Healthy)
    }

    fn digest_of(&self, image: &str) -> Option<String> {
        if let Some((_, digest)) = image.split_once('@') {
            return Some(digest.to_string());
        }
        let tag = image.rsplit(':').next()?;
        self.images.get(tag).map(|i| i.digest.clone())
    }
}

fn authorized(headers: &HeaderMap) -> bool {
    headers.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {TOKEN}"))
}

fn challenge(world: &World) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(
            "www-authenticate",
            format!(
                "Bearer realm=\"http://{}/token\",service=\"fake\",scope=\"repository:lab/site:pull\"",
                world.host()
            ),
        )],
    )
        .into_response()
}

async fn token(State(world): State<Arc<World>>) -> Json<Value> {
    *world.tokens_issued.lock().unwrap() += 1;
    Json(json!({"token": TOKEN, "expires_in": 300}))
}

async fn tags(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return challenge(&world);
    }
    Json(json!({"name": "lab/site", "tags": world.images.keys().collect::<Vec<_>>()}))
        .into_response()
}

async fn manifest(
    State(world): State<Arc<World>>,
    headers: HeaderMap,
    Path(reference): Path<String>,
) -> Response {
    if !authorized(&headers) {
        return challenge(&world);
    }
    let found = world
        .images
        .iter()
        .find(|(tag, image)| **tag == reference || image.digest == reference);
    match found {
        Some((_, image)) => (
            StatusCode::OK,
            [
                (
                    "content-type",
                    "application/vnd.oci.image.manifest.v1+json".to_string(),
                ),
                ("docker-content-digest", image.digest.clone()),
            ],
            image.manifest.clone(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn blob(
    State(world): State<Arc<World>>,
    headers: HeaderMap,
    Path(wanted): Path<String>,
) -> Response {
    if !authorized(&headers) {
        return challenge(&world);
    }
    match world.images.values().find(|i| digest(&i.layer) == wanted) {
        Some(image) => image.layer.clone().into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn querybatch(State(world): State<Arc<World>>, Json(body): Json<Value>) -> Json<Value> {
    *world.osv_queries.lock().unwrap() += 1;
    let results: Vec<Value> = body["queries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| {
            let vulnerable = q["package"]["name"] == "openssl"
                && q["package"]["ecosystem"] == "Debian:12"
                && q["version"] == "3.0.11-1";
            let library = q["package"] == json!({"ecosystem": "PyPI", "name": "urllib3"})
                && q["version"] == "2.0.0";
            if vulnerable {
                json!({"vulns": [{"id": "DSA-9999-1"}]})
            } else if library {
                json!({"vulns": [{"id": "GHSA-9999-pypi"}]})
            } else {
                json!({})
            }
        })
        .collect();
    Json(json!({"results": results}))
}

async fn vuln(Path(id): Path<String>) -> Response {
    if id == "GHSA-9999-pypi" {
        return Json(json!({
            "id": "GHSA-9999-pypi",
            "aliases": ["CVE-2026-88888"],
            "summary": "urllib3: a flaw for the test",
            "affected": [{
                "package": {"name": "urllib3", "ecosystem": "PyPI"},
                "ranges": [{"type": "ECOSYSTEM", "events": [{"introduced": "0"}, {"fixed": "2.0.7"}]}]
            }]
        }))
        .into_response();
    }
    if id != "DSA-9999-1" {
        return StatusCode::NOT_FOUND.into_response();
    }
    Json(json!({
        "id": "DSA-9999-1",
        "aliases": ["CVE-2026-99999"],
        "summary": "openssl: a flaw for the test",
        "severity": [{"type": "CVSS_V3", "score": "CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"}],
        "affected": [{
            "package": {"name": "openssl", "ecosystem": "Debian:12"},
            "ranges": [{"type": "ECOSYSTEM", "events": [{"introduced": "0"}, {"fixed": "3.0.13-1"}]}]
        }]
    }))
    .into_response()
}

async fn kev() -> Json<Value> {
    Json(json!({"vulnerabilities": [{"cveID": "CVE-2026-99999"}]}))
}

fn workload(world: &World, kind: &str, name: &str) -> Option<Value> {
    let image = world.declared.lock().unwrap().get(name)?.clone();
    let behaviour = world.behaviour(&image);
    // (old pods left, updated, available) as the controller reports them.
    let (total, updated, available) = match (name, behaviour) {
        ("other", _) if !*world.other_ready.lock().unwrap() => (2, 2, 0),
        (_, Behaviour::Healthy) => (2, 2, 2),
        (_, Behaviour::Failing) => (3, 1, 2),
        // The new pod is updated but not available; the old ones still are.
        (_, Behaviour::Slow) => (3, 1, 2),
    };
    let container = if name == "db" { "db" } else { "app" };
    let mut value = json!({
        "metadata": {"namespace": "web", "name": name, "generation": 1},
        "spec": {
            "replicas": 2,
            "selector": {"matchLabels": {"app": name}},
            "template": {"spec": {"containers": [{"name": container, "image": image}]}}
        },
        "status": {"readyReplicas": available, "updatedReplicas": updated, "observedGeneration": 1, "replicas": total, "availableReplicas": available}
    });
    if kind == "statefulsets" {
        value["spec"]["volumeClaimTemplates"] = json!([{"metadata": {"name": "data"}}]);
        // Instances that start together: not cautioned, refused only for
        // the snapshot it lacks.
        value["spec"]["podManagementPolicy"] = json!("Parallel");
    }
    Some(value)
}

fn kind_of(name: &str) -> &'static str {
    if name == "db" {
        "statefulsets"
    } else {
        "deployments"
    }
}

async fn list(State(world): State<Arc<World>>, Path(resource): Path<String>) -> Json<Value> {
    let names: Vec<String> = world.declared.lock().unwrap().keys().cloned().collect();
    let items: Vec<Value> = names
        .iter()
        .filter(|n| kind_of(n) == resource)
        .filter_map(|n| workload(&world, &resource, n))
        .collect();
    Json(json!({"items": items, "metadata": {}}))
}

fn pods_of(world: &World) -> Vec<Value> {
    let declared = world.declared.lock().unwrap().clone();
    declared
        .iter()
        .map(|(name, image)| {
            let container = if name == "db" { "db" } else { "app" };
            let mut status = json!({
                "name": container,
                "image": image,
                "imageID": format!("docker-pullable://lab/site@{}", world.digest_of(image).unwrap_or_default()),
                "ready": true,
                "restartCount": 0,
            });
            if world.behaviour(image) == Behaviour::Failing {
                status["state"] = json!({"waiting": {"reason": "ImagePullBackOff"}});
            }
            json!({
                "metadata": {"namespace": "web", "name": format!("{name}-0"), "labels": {"app": name}},
                "status": {"containerStatuses": [status]}
            })
        })
        .collect()
}

async fn pods(State(world): State<Arc<World>>) -> Json<Value> {
    Json(json!({"items": pods_of(&world), "metadata": {}}))
}

async fn namespaced_pods(
    State(world): State<Arc<World>>,
    Path(_namespace): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Json<Value> {
    let app = query
        .get("labelSelector")
        .and_then(|s| s.strip_prefix("app="))
        .unwrap_or("")
        .to_string();
    let items: Vec<Value> = pods_of(&world)
        .into_iter()
        .filter(|p| p["metadata"]["labels"]["app"] == app.as_str())
        .collect();
    Json(json!({"items": items, "metadata": {}}))
}

async fn one(
    State(world): State<Arc<World>>,
    Path((namespace, resource, name)): Path<(String, String, String)>,
) -> Response {
    if namespace != "web" || kind_of(&name) != resource {
        return (StatusCode::NOT_FOUND, Json(json!({"kind": "Status"}))).into_response();
    }
    match workload(&world, &resource, &name) {
        Some(value) => Json(value).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({"kind": "Status"}))).into_response(),
    }
}

async fn patch(
    State(world): State<Arc<World>>,
    headers: HeaderMap,
    Path((namespace, resource, name)): Path<(String, String, String)>,
    body: Bytes,
) -> Response {
    assert_eq!(
        headers.get("authorization").and_then(|v| v.to_str().ok()),
        Some("Bearer the-updater-token"),
        "a change is made with the updater's own credential"
    );
    assert_eq!(
        headers.get("content-type").and_then(|v| v.to_str().ok()),
        Some("application/strategic-merge-patch+json")
    );
    let body: Value = serde_json::from_slice(&body).unwrap();
    let image = body["spec"]["template"]["spec"]["containers"][0]["image"]
        .as_str()
        .unwrap()
        .to_string();
    world
        .patches
        .lock()
        .unwrap()
        .push((format!("{namespace}/{resource}/{name}"), body));
    world.changes.lock().unwrap().push(format!("patch {name}"));
    world.declared.lock().unwrap().insert(name.clone(), image);
    match workload(&world, &resource, &name) {
        Some(value) => Json(value).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn claim(Path((namespace, name)): Path<(String, String)>) -> Response {
    if namespace == "web" && ["data-db-0", "data-db-1"].contains(&name.as_str()) {
        Json(json!({"metadata": {"namespace": namespace, "name": name}})).into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn take_snapshot(
    State(world): State<Arc<World>>,
    headers: HeaderMap,
    Json(mut body): Json<Value>,
) -> Response {
    assert_eq!(
        headers.get("authorization").and_then(|v| v.to_str().ok()),
        Some("Bearer the-updater-token")
    );
    let claim = body["spec"]["source"]["persistentVolumeClaimName"]
        .as_str()
        .unwrap()
        .to_string();
    let mut snapshots = world.snapshots.lock().unwrap();
    let name = format!(
        "{}{}",
        body["metadata"]["generateName"].as_str().unwrap(),
        snapshots.len()
    );
    body["metadata"]["name"] = json!(name);
    snapshots.insert(name, body.clone());
    world
        .changes
        .lock()
        .unwrap()
        .push(format!("snapshot {claim}"));
    (StatusCode::CREATED, Json(body)).into_response()
}

async fn snapshot_list(State(world): State<Arc<World>>) -> Json<Value> {
    let items: Vec<Value> = world.snapshots.lock().unwrap().values().cloned().collect();
    Json(json!({"items": items, "metadata": {}}))
}

async fn snapshot_one(
    State(world): State<Arc<World>>,
    Path((_, name)): Path<(String, String)>,
) -> Response {
    let Some(mut found) = world.snapshots.lock().unwrap().get(&name).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    found["status"] = json!({"readyToUse": *world.snapshots_ready.lock().unwrap()});
    Json(found).into_response()
}

async fn delete_snapshot(
    State(world): State<Arc<World>>,
    Path((_, name)): Path<(String, String)>,
) -> Json<Value> {
    world.snapshots.lock().unwrap().remove(&name);
    Json(json!({}))
}

async fn fake(world: Arc<World>) -> u16 {
    let app = Router::new()
        .route("/token", get(token))
        .route("/v2/lab/site/tags/list", get(tags))
        .route("/v2/lab/site/manifests/{reference}", get(manifest))
        .route("/v2/lab/site/blobs/{digest}", get(blob))
        .route("/v1/querybatch", post(querybatch))
        .route("/v1/vulns/{id}", get(vuln))
        .route("/kev.json", get(kev))
        .route("/apis/apps/v1/{resource}", get(list))
        .route("/api/v1/pods", get(pods))
        .route("/api/v1/namespaces/{namespace}/pods", get(namespaced_pods))
        .route(
            "/apis/apps/v1/namespaces/{namespace}/{resource}/{name}",
            get(one).patch(patch),
        )
        .route(
            "/api/v1/namespaces/{namespace}/persistentvolumeclaims/{name}",
            get(claim),
        )
        .route(
            "/apis/snapshot.storage.k8s.io/v1/namespaces/{namespace}/volumesnapshots",
            get(snapshot_list).post(take_snapshot),
        )
        .route(
            "/apis/snapshot.storage.k8s.io/v1/namespaces/{namespace}/volumesnapshots/{name}",
            get(snapshot_one).delete(delete_snapshot),
        )
        .with_state(world.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    *world.port.lock().unwrap() = port;
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    port
}

/// A lab with updates on, and the fake world declared.
async fn lab(tag: &str, world: &Arc<World>, secrets: &TempDir, apply: bool) -> Lab {
    let port = fake(world.clone()).await;
    {
        let mut declared = world.declared.lock().unwrap();
        declared.insert("site".into(), world.reference("1.0.0", false));
        declared.insert("db".into(), world.reference("1.0.0", false));
        declared.insert("other".into(), format!("{}/lab/site:1.0.1", world.host()));
    }
    let reader = secrets.path().join("reader-token");
    let updater = secrets.path().join("updater-token");
    std::fs::write(&reader, "the-reader-token\n").unwrap();
    std::fs::write(&updater, "the-updater-token\n").unwrap();
    // These tests start updates manually. Keep both automatic windows
    // twelve hours away so the scheduler cannot take the run lock first.
    let start = (paapeos_core::model::time::now_unix() / 3600 + 12) % 24;
    let end = (start + 1) % 24;
    let extra = format!(
        r#"
[[auth.tokens]]
name = "kid"
role = "member"
sha256 = "{member}"

[[services]]
id = "cluster"
adapter = "kubernetes"
url = "http://127.0.0.1:{port}"
token_file = {reader}
options = {{ discover_ingresses = false }}

[updates]
enabled = true
apply = {apply}
health_minutes = 1
settle_seconds = 2

[updates.nights]
start = "{start:02}:00"
end = "{end:02}:00"

[updates.window]
start = "{start:02}:00"
hours = 1

[updates.sources]
registries = true
image_contents = true
osv = true
kev = true
osv_url = "http://127.0.0.1:{port}"
kev_url = "http://127.0.0.1:{port}/kev.json"

[[updates.registries]]
host = "127.0.0.1:{port}"
allow_http = true

[[updates.clusters]]
service = "cluster"
namespaces = ["web"]
token_file = {updater}
"#,
        reader = toml_string(&reader.display().to_string()),
        updater = toml_string(&updater.display().to_string()),
        member = paapeos_web::auth::hash_token(MEMBER_TOKEN),
    );
    let lab = Lab::start_with(
        tag,
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await;
    // What these servers share is the real clock: a night or a window that
    // holds now lets the server's own scheduler take the run lock before
    // the test applies anything, and the test then reads a 409 (issue 66).
    let overview = lab.viewer.updates().await.unwrap();
    let now = paapeos_core::model::time::now_unix();
    for (slot, held) in [("window", overview.window), ("night", overview.night)] {
        let (from, to) = held.unwrap_or_else(|| panic!("no {slot} in {overview:#?}"));
        assert!(
            !(from..to).contains(&now),
            "the {slot} holds now ({from}..{to}): the scheduler would take the run lock"
        );
    }
    lab
}

fn arguments(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

async fn act(lab: &Lab, id: &str, args: Value) -> Result<Value, ClientError> {
    lab.operator
        .updates_action(id, arguments(args))
        .await
        .map(|answer| answer.operation.result.unwrap_or(Value::Null))
}

async fn scan(lab: &Lab) -> Overview {
    act(lab, "updates_scan", json!({})).await.unwrap();
    lab.viewer.updates().await.unwrap()
}

fn item<'a>(overview: &'a Overview, item: &str) -> &'a ItemStatus {
    overview
        .scan
        .as_ref()
        .unwrap()
        .items
        .iter()
        .find(|s| s.installed.item.to_string() == item)
        .unwrap_or_else(|| panic!("no {item} in {overview:#?}"))
}

async fn last_run(lab: &Lab, of: &str) -> Run {
    eventually(
        &format!("a finished run of {of}"),
        Duration::from_secs(90),
        || async {
            lab.viewer
                .updates_runs(Some(of), 1)
                .await
                .ok()
                .and_then(|runs| runs.into_iter().next())
                .filter(|run| run.state.ended())
        },
    )
    .await
}

/// With updates on and no declared section, a viewer has Updates in the
/// navigation and a member does not; the screen's "Look now" scans and shows
/// the updates again.
async fn the_navigation_leads_to_updates_and_looking_now_comes_back(lab: &Lab) {
    let read = |path: &'static str, token: &'static str| {
        let url = format!("{}/{path}", lab.url());
        async move {
            let response = reqwest::Client::new()
                .get(url)
                .bearer_auth(token)
                .send()
                .await
                .unwrap();
            (response.status().as_u16(), response.text().await.unwrap())
        }
    };
    let (_, viewer) = read("api/v1/sections", support::VIEWER_TOKEN).await;
    assert!(viewer.contains("\"updates\""), "{viewer}");
    let (_, member) = read("api/v1/sections", MEMBER_TOKEN).await;
    assert!(!member.contains("\"updates\""), "{member}");
    // What the navigation leads to is there: the page, and its screen.
    for path in [
        "sections/updates",
        "api/v1/sections/updates/screen",
        "api/v1/sections/updates/apps",
    ] {
        let (status, body) = read(path, support::VIEWER_TOKEN).await;
        assert_eq!(status, 200, "{path}: {body}");
        let (status, body) = read(path, MEMBER_TOKEN).await;
        assert!(matches!(status, 403 | 404), "{path}: {status} {body}");
    }
    let screen = lab.operator.open(&Target::Updates).await.unwrap().screen;
    let look = screen
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Table { rows, .. } => rows.iter().flatten().find_map(|cell| match cell {
                Cell::Command { command, .. }
                    if matches!(command, Command::Call { action, .. } if action == "updates_scan") =>
                {
                    Some(command.clone())
                }
                _ => None,
            }),
            _ => None,
        })
        .expect("a button to look now");
    let ran = lab
        .operator
        .run_command(&look, &BTreeMap::new())
        .await
        .unwrap();
    assert!(
        matches!(
            ran.answer,
            CommandAnswer::Done {
                target: Target::Updates,
                ..
            }
        ),
        "{ran:?}"
    );
    assert!(lab.viewer.updates().await.unwrap().scan.is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_only_finds_the_update_and_the_exploited_vulnerability_it_fixes() {
    let world = World::new();
    let secrets = TempDir::new("updates-read-secrets");
    let lab = lab("updates-read", &world, &secrets, false).await;
    the_navigation_leads_to_updates_and_looking_now_comes_back(&lab).await;
    let overview = scan(&lab).await;
    assert!(overview.enabled && !overview.apply);
    let site = item(&overview, SITE);
    let candidate = site.candidate.as_ref().expect("a newer version");
    assert_eq!(
        candidate.version, "1.0.1",
        "patch is followed, 2.0.0 is not"
    );
    assert_eq!(candidate.target, world.reference("1.0.1", true));
    assert_eq!(candidate.beyond.as_deref(), Some("2.0.0"));
    assert!(site.coverage.checked(), "{:?}", site.coverage);
    let advisory = &site.advisories[0];
    assert_eq!(advisory.name(), "CVE-2026-99999");
    assert_eq!(advisory.exploited, Some(true));
    assert_eq!(advisory.severity, paapeos_core::updates::Severity::Critical);
    assert_eq!(
        site.fixes,
        ["CVE-2026-99999"],
        "the new image does not carry it"
    );
    // The Python library inside the image is checked as well; the new image
    // still carries it, so it is not among what updating fixes.
    let library = site
        .advisories
        .iter()
        .find(|a| a.package == "urllib3")
        .unwrap_or_else(|| panic!("no library advisory: {:?}", site.advisories));
    assert_eq!(library.name(), "CVE-2026-88888");
    assert_eq!(library.fixed, ["2.0.7"]);
    assert_eq!(
        site.decision.when,
        When::Tonight,
        "exploited: the next quiet night"
    );
    assert!(
        *world.tokens_issued.lock().unwrap() > 0,
        "anonymous pull tokens"
    );
    // The stateful database waits for a person.
    let db = item(&overview, DB);
    assert!(db.installed.traits.stateful);
    assert_eq!(db.decision.when, When::Manual);
    // Read-only: nothing is applied, and the refusal is audited.
    let refused = act(&lab, "updates_apply", json!({"item": SITE})).await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(world.patches.lock().unwrap().is_empty());
    let audit = lab.audit().await;
    assert!(audit.iter().any(|e| e.action == "updates.apply"));
    // A machine of the pool reports its packages: they are checked too.
    let mut machine = registration("nas");
    let mut packages = paapeos_core::updates::packages::PackageReport {
        os: paapeos_core::updates::packages::parse_os_release("ID=debian\nVERSION_ID=12\n"),
        format: "dpkg".into(),
        packages: paapeos_core::updates::packages::parse_dpkg_status(
            "Package: libssl3\nSource: openssl\nVersion: 3.0.11-1\n",
        ),
        pending: Vec::new(),
        lists_refreshed_at: 0,
        can_apply: false,
        pending_unknown: false,
        unread: None,
        reboot_required: true,
        at: 0,
    };
    machine.packages = Some(packages.clone());
    let agent = Scripted::join(&lab, machine).await;
    let overview = scan(&lab).await;
    let nas = item(&overview, "packages:pool/machines/nas");
    assert!(nas.coverage.checked());
    assert_eq!(nas.advisories[0].exploited, Some(true));
    assert_eq!(nas.fixes, ["CVE-2026-99999"]);
    assert_eq!(
        nas.decision.when,
        When::Manual,
        "its administrator did not let paapeOS install them"
    );
    // While it runs, a heartbeat brings what its package manager would
    // update: the package, where the advisory names its source.
    packages.pending = vec![paapeos_core::updates::packages::PendingPackage {
        name: "libssl3".into(),
        installed: "3.0.11-1".into(),
        candidate: "3.0.15-1".into(),
        security: true,
    }];
    let answer = agent.beat_with_packages(packages.clone()).await.unwrap();
    assert!(answer.wants_packages);
    let overview = scan(&lab).await;
    let nas = item(&overview, "packages:pool/machines/nas");
    let candidate = nas.candidate.as_ref().unwrap();
    assert_eq!(candidate.version, "1 security updates");
    assert_eq!(nas.fixes, ["CVE-2026-99999"]);
    assert_eq!(nas.newer_error, None);
    // One whose package manager cannot answer is not taken as up to date.
    packages.pending.clear();
    packages.pending_unknown = true;
    agent.beat_with_packages(packages).await.unwrap();
    let overview = scan(&lab).await;
    let nas = item(&overview, "packages:pool/machines/nas");
    assert!(nas.newer_error.is_some());
    // A viewer reads the screen but may not act.
    let screen = lab.viewer.updates_screen().await.unwrap();
    assert!(!screen.blocks.is_empty());
    assert!(lab
        .viewer
        .updates_action("updates_scan", Map::new())
        .await
        .is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_update_is_applied_pinned_and_a_bad_one_is_put_back() {
    let world = World::new();
    let secrets = TempDir::new("updates-apply-secrets");
    let lab = lab("updates-apply", &world, &secrets, true).await;
    scan(&lab).await;
    act(&lab, "updates_apply", json!({"item": SITE}))
        .await
        .unwrap();
    let run = last_run(&lab, SITE).await;
    assert_eq!(
        run.state,
        RunState::Succeeded,
        "{run:?}\n{}",
        lab.server_log()
    );
    assert_eq!(
        world.declared.lock().unwrap()["site"],
        world.reference("1.0.1", true),
        "an exact tag and digest"
    );
    let audit = lab.audit().await;
    for action in [
        "updates.run.applying",
        "updates.run.verifying",
        "updates.run.succeeded",
    ] {
        assert!(audit.iter().any(|e| e.action == action), "{action}");
    }
    // The next version breaks: it is put back, and updates stop.
    world
        .behaviour
        .lock()
        .unwrap()
        .insert(world.reference("1.0.1", true), Behaviour::Failing);
    world
        .declared
        .lock()
        .unwrap()
        .insert("site".into(), world.reference("1.0.0", false));
    scan(&lab).await;
    act(&lab, "updates_apply", json!({"item": SITE}))
        .await
        .unwrap();
    let run = eventually("a restored run", Duration::from_secs(90), || async {
        lab.viewer
            .updates_runs(Some(SITE), 1)
            .await
            .ok()
            .and_then(|r| r.into_iter().next())
            .filter(|r| r.state.ended() && r.state != RunState::Succeeded)
    })
    .await;
    assert_eq!(
        run.state,
        RunState::Restored,
        "{run:?}\n{}",
        lab.server_log()
    );
    assert_eq!(
        world.declared.lock().unwrap()["site"],
        world.reference("1.0.0", true),
        "what it ran before, at the digest it ran: the tag may have moved"
    );
    // The journal records Restored before the scheduler persists the pause.
    eventually(
        "updates to stop after rollback",
        Duration::from_secs(5),
        || async { lab.viewer.updates().await.unwrap().stopped },
    )
    .await;
    act(&lab, "updates_resume", json!({})).await.unwrap();
    assert!(lab.viewer.updates().await.unwrap().stopped.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unhealthy_lab_is_refused_and_a_stateful_item_waits_for_its_snapshots() {
    let world = World::new();
    let secrets = TempDir::new("updates-refuse-secrets");
    let lab = lab("updates-refuse", &world, &secrets, true).await;
    scan(&lab).await;
    // Another workload of the same namespace is down: nothing starts.
    *world.other_ready.lock().unwrap() = false;
    act(&lab, "updates_apply", json!({"item": SITE}))
        .await
        .unwrap();
    let run = last_run(&lab, SITE).await;
    assert_eq!(run.state, RunState::Skipped, "{run:?}");
    assert!(run.detail.unwrap().contains("not healthy"));
    *world.other_ready.lock().unwrap() = true;
    // The database keeps data, and its snapshots never become ready: after
    // `health_minutes` the run fails, with nothing changed or left behind.
    *world.snapshots_ready.lock().unwrap() = false;
    act(&lab, "updates_apply", json!({"item": DB}))
        .await
        .unwrap();
    let run = last_run(&lab, DB).await;
    assert_eq!(run.state, RunState::Failed, "{run:?}");
    let detail = run.detail.unwrap();
    assert!(detail.contains("claim data-db-0"), "{detail}");
    assert!(
        world.patches.lock().unwrap().is_empty(),
        "nothing was changed"
    );
    assert!(world.snapshots.lock().unwrap().is_empty());
    assert!(lab.viewer.updates().await.unwrap().stopped.is_none());
    // Once they do, every claim has one before the image changes.
    *world.snapshots_ready.lock().unwrap() = true;
    world.changes.lock().unwrap().clear();
    act(&lab, "updates_apply", json!({"item": DB}))
        .await
        .unwrap();
    let run = last_run(&lab, DB).await;
    assert_eq!(
        run.state,
        RunState::Succeeded,
        "{run:?}\n{}",
        lab.server_log()
    );
    assert_eq!(
        *world.changes.lock().unwrap(),
        ["snapshot data-db-0", "snapshot data-db-1", "patch db"]
    );
    let taken: Vec<String> = world.snapshots.lock().unwrap().keys().cloned().collect();
    assert_eq!(run.snapshot.unwrap(), taken.join(", "));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_killed_while_checking_health_finishes_the_run_after_a_restart() {
    let world = World::new();
    let secrets = TempDir::new("updates-crash-secrets");
    let mut lab = lab("updates-crash", &world, &secrets, true).await;
    scan(&lab).await;
    let target = world.reference("1.0.1", true);
    world
        .behaviour
        .lock()
        .unwrap()
        .insert(target.clone(), Behaviour::Slow);
    act(&lab, "updates_apply", json!({"item": SITE}))
        .await
        .unwrap();
    eventually(
        "the run checking health",
        Duration::from_secs(30),
        || async {
            lab.viewer
                .updates_runs(Some(SITE), 1)
                .await
                .ok()
                .and_then(|r| r.into_iter().next())
                .filter(|r| r.state == RunState::Verifying)
        },
    )
    .await;
    lab.kill().await;
    // While the server is down the rollout ends well.
    world.behaviour.lock().unwrap().remove(&target);
    lab.restart().await;
    let run = last_run(&lab, SITE).await;
    assert_eq!(
        run.state,
        RunState::Succeeded,
        "{run:?}\n{}",
        lab.server_log()
    );
    let patches: BTreeSet<String> = world
        .patches
        .lock()
        .unwrap()
        .iter()
        .map(|(_, body)| body.to_string())
        .collect();
    assert_eq!(patches.len(), 1, "the change was made once");
    assert!(lab.server_log().contains("finished or undone"));
}

/// The system of a machine, in a directory, and its root helper: the real
/// one, over an `apt-get` the test plays.
struct System {
    dir: TempDir,
}

impl System {
    fn new() -> System {
        let dir = TempDir::new("updates-system");
        std::fs::create_dir_all(dir.path().join("etc")).unwrap();
        std::fs::create_dir_all(dir.path().join("var/lib/dpkg")).unwrap();
        let release = "ID=debian\nVERSION_ID=12\n";
        std::fs::write(dir.path().join("etc/os-release"), release).unwrap();
        let system = System { dir };
        system.install("3.0.11-1");
        system
    }

    fn result(&self) -> std::path::PathBuf {
        self.dir.path().join("result.json")
    }

    fn install(&self, version: &str) {
        let text = format!("Package: libssl3\nSource: openssl\nVersion: {version}\n");
        std::fs::write(self.dir.path().join("var/lib/dpkg/status"), text).unwrap();
    }

    /// The package lists, just refreshed.
    fn refresh(&self) {
        std::fs::create_dir_all(self.dir.path().join("var/lib/apt/lists")).unwrap();
    }

    /// Does once what systemd does when the agent asks: runs the helper,
    /// whose installation ends as `installs` says.
    async fn help(&self, agent: &RealAgent, installs: Result<(), &str>) {
        let request = agent.paths.updates_request();
        eventually("the agent's request", Duration::from_secs(30), || async {
            request.exists().then_some(())
        })
        .await;
        let helper = paapeos_agent::maintenance::Helper {
            request,
            result: self.result(),
            manager: paapeos_agent::maintenance::PackageManager::Apt,
            run: &|_, args| {
                if args.contains(&"update") {
                    self.refresh();
                } else if args.contains(&"-s") {
                    return Ok("Inst libssl3 [3.0.11-1] (3.0.13-1 Debian-Security:12/stable-security [amd64])\n".into());
                } else if args.contains(&"install") {
                    assert!(args.contains(&"libssl3=3.0.13-1"), "{args:?}");
                    installs?;
                    self.install("3.0.13-1");
                }
                Ok(String::new())
            },
        };
        assert_eq!(helper.apply().is_ok(), installs.is_ok());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_s_security_packages_are_installed_through_its_agent() {
    const NAS: &str = "packages:pool/machines/nas";
    let world = World::new();
    let secrets = TempDir::new("updates-machine-secrets");
    let lab = lab("updates-machine", &world, &secrets, true).await;
    let system = System::new();
    let agent = RealAgent::join_as(&lab, "nas", |agent| {
        agent.registration.packages = None;
        agent.packages_root = Some(system.dir.path().to_path_buf());
        agent.security_updates = Some(system.result());
    })
    .await;
    // A person may ask for only so many scans in a minute: the agent gets the
    // time to report first.
    let offered = || async {
        tokio::time::sleep(Duration::from_secs(4)).await;
        let overview = scan(&lab).await;
        let items = overview.scan.unwrap().items;
        let nas = items
            .into_iter()
            .find(|status| status.installed.item.to_string() == NAS)?;
        (nas.appliable && nas.fixes == ["CVE-2026-99999"]).then_some(nas)
    };
    let nas = eventually("the machine's update", Duration::from_secs(30), offered).await;
    assert_eq!(nas.decision.when, When::Tonight, "it is exploited");
    act(&lab, "updates_apply", json!({"item": NAS}))
        .await
        .unwrap();
    system.help(&agent, Ok(())).await;
    let view = lab.machine(agent.machine()).await;
    assert!(view.machine.drain, "it takes no work meanwhile");
    let run = last_run(&lab, NAS).await;
    assert_eq!(
        run.state,
        RunState::Succeeded,
        "{run:?}\n{}",
        lab.server_log()
    );
    assert!(!lab.machine(agent.machine()).await.machine.drain);
    let overview = scan(&lab).await;
    let nas = item(&overview, NAS);
    assert!(nas.candidate.is_none() && nas.advisories.is_empty());
    // It cannot be put back, and says so.
    let refused = act(&lab, "updates_restore", json!({"item": NAS})).await;
    assert!(refused.is_err(), "{refused:?}");

    // The next one fails: the run ends failed, and updates stop.
    system.install("3.0.11-1");
    std::fs::remove_dir_all(system.dir.path().join("var/lib/apt/lists")).unwrap();
    eventually("the next update", Duration::from_secs(30), offered).await;
    act(&lab, "updates_apply", json!({"item": NAS}))
        .await
        .unwrap();
    system.help(&agent, Err("no space left on device")).await;
    let why = eventually("updates to stop", Duration::from_secs(60), || async {
        lab.viewer.updates().await.unwrap().stopped
    })
    .await;
    assert!(why.contains("no space left on device"), "{why}");
    let run = last_run(&lab, NAS).await;
    assert_eq!(run.state, RunState::Failed, "{run:?}");
    assert!(!lab.machine(agent.machine()).await.machine.drain);
    let audit = lab.audit().await;
    assert!(!audit.iter().any(|e| e.action == "updates.run.restoring"));
    let drains = audit
        .iter()
        .filter(|e| e.action == "pool.machine.drain" && e.actor == "updates");
    assert_eq!(drains.count(), 8, "two runs, drained and let go of");
    agent.stop().await.unwrap();
}

/// Somebody's index of apps on a static host: its `index.json` and the
/// manifests it lists, by path.
type StaticHost = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

async fn static_file(State(host): State<StaticHost>, Path(name): Path<String>) -> Response {
    match host.lock().unwrap().get(&name) {
        Some(bytes) => bytes.clone().into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The manifest of the link app `id`.
fn link_app(id: &str, version: &str) -> String {
    format!(
        "manifest_version = 1\n\n[app]\nid = \"{id}\"\nversion = \"{version}\"\nname = \"Notes\"\nsection = \"apps\"\nicon = \"apps\"\nlevels = [\"shortcut\"]\n\n[entry]\nkind = \"link\"\nurl = \"https://notes.example.org\"\n"
    )
}

/// Publishes `apps` (id and version), and nothing else.
fn publish(host: &StaticHost, apps: &[(&str, &str)]) {
    let mut files = host.lock().unwrap();
    let entries: Vec<Value> = apps
        .iter()
        .map(|(id, version)| {
            let manifest = link_app(id, version).into_bytes();
            let name = format!("app-{id}-{version}.toml");
            let entry = json!({
                "key": id, "kind": "app", "name": "Notes", "version": version,
                "server": {"min": "0.1.0"},
                "files": [{"platform": "any", "url": name, "size": manifest.len(),
                           "sha256": hex(&Sha256::digest(&manifest))}],
            });
            files.insert(name, manifest);
            entry
        })
        .collect();
    let index = json!({"format": 1, "id": "home", "name": "Home apps", "entries": entries});
    files.insert("index.json".into(), index.to_string().into_bytes());
}

/// Serves other bytes of the same size as `name`; answers the SHA-256 the
/// index gives and the one of what is served.
fn spoil(host: &StaticHost, name: &str) -> [String; 2] {
    let mut files = host.lock().unwrap();
    let file = files.get_mut(name).unwrap();
    let listed = hex(&Sha256::digest(&*file));
    let last = file.len() - 1;
    file[last] = b' ';
    [listed, hex(&Sha256::digest(&*file))]
}

/// `paapeos` with `args`, as the operator: what it prints.
async fn command(lab: &Lab, args: &[&str]) -> Result<String, String> {
    use clap::Parser;
    use paapeos_cli::config::{Environment, Settings, UserConfig};
    let url = lab.url();
    let global = ["paapeos", "--url", &url, "--token", support::OPERATOR_TOKEN];
    let cli = paapeos_cli::args::Cli::try_parse_from(global.iter().chain(args)).unwrap();
    let settings = Settings::combine(
        &cli.global,
        UserConfig::default(),
        lab.dir.path().join("none.toml"),
        &Environment::default(),
    );
    let mut out = Vec::new();
    paapeos_cli::commands::execute(&cli, &settings, &mut out)
        .await
        .map_err(|error| error.to_string())?;
    Ok(String::from_utf8(out).unwrap())
}

/// The versions of `notes` the operator was told of, once the newest is
/// `newest`.
async fn told(lab: &Lab, newest: &str) -> Vec<String> {
    eventually(
        &format!("a notice of {newest}"),
        Duration::from_secs(30),
        || async {
            let list = lab.operator.notifications(false).await.ok()?;
            let texts: Vec<String> = list
                .notifications
                .iter()
                .map(|notification| serde_json::to_string(notification).unwrap())
                .collect();
            let versions = ["1.1.0", "1.2.0"];
            let found: Vec<String> = versions
                .iter()
                .flat_map(|version| {
                    let of = texts.iter().filter(move |text| text.contains(version));
                    of.map(|_| (*version).to_string())
                })
                .collect();
            found.iter().any(|v| v == newest).then_some(found)
        },
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_of_somebody_elses_index_is_installed_told_of_and_updated() {
    const NOTES: &str = "app:apps/home/notes";
    let host = StaticHost::default();
    publish(&host, &[("notes", "1.0.0")]);
    let app = Router::new()
        .route("/{name}", get(static_file))
        .with_state(host.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/index.json", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let start = (paapeos_core::model::time::now_unix() / 3600 + 12) % 24;
    let end = (start + 1) % 24;
    let extra = format!(
        r#"
[app_platform]
enabled = true

[comms]
enabled = true

[comms.channels.inbox]
adapter = "centre"

[[comms.routes]]
channels = ["inbox"]

[updates]
enabled = true
apply = true
health_minutes = 1
notify = ["operator"]

[updates.nights]
start = "{start:02}:00"
end = "{end:02}:00"

[updates.window]
start = "{start:02}:00"
hours = 1
"#
    );
    let options = LabOptions {
        extra,
        ..LabOptions::default()
    };
    let lab = Lab::start_with("updates-index", options).await;

    // Added and installed with the command, which says it is not signed.
    let added = command(&lab, &["updates", "index", "add", &address])
        .await
        .unwrap();
    assert!(
        added.contains("Home apps (home): 1") && added.contains("Not signed"),
        "{added}"
    );
    let asked = command(&lab, &["updates", "install", "home", "notes"]).await;
    assert!(
        lab.operator.installed_apps().await.unwrap().apps.is_empty(),
        "without a yes nothing is installed: {asked:?}"
    );
    let installed = command(&lab, &["updates", "install", "home", "notes", "--yes"])
        .await
        .unwrap();
    assert!(installed.contains("Installed notes"), "{installed}");
    let listed = command(&lab, &["updates"]).await.unwrap();
    assert!(listed.contains("Not signed"), "{listed}");
    assert_eq!(
        item(&lab.viewer.updates().await.unwrap(), NOTES).candidate,
        None
    );

    // A higher version is told once; skipped, no more; the next one is.
    publish(&host, &[("notes", "1.1.0")]);
    let overview = scan(&lab).await;
    let candidate = item(&overview, NOTES).candidate.clone().unwrap();
    assert_eq!(candidate.version, "1.1.0");
    assert_eq!(told(&lab, "1.1.0").await, ["1.1.0"]);
    act(&lab, "updates_skip", json!({"item": NOTES}))
        .await
        .unwrap();
    let overview = scan(&lab).await;
    assert_eq!(item(&overview, NOTES).decision.when, When::Held);
    publish(&host, &[("notes", "1.2.0"), ("other", "1.0.0")]);
    scan(&lab).await;
    assert_eq!(told(&lab, "1.2.0").await, ["1.1.0", "1.2.0"]);

    // What is served is not what the index lists: refused, with both sums,
    // wherever it is read, and the app is the one it was.
    let before = lab.operator.installed_app("notes").await.unwrap();
    let sums = spoil(&host, "app-notes-1.2.0.toml");
    act(&lab, "updates_apply", json!({"item": NOTES}))
        .await
        .unwrap();
    let run = last_run(&lab, NOTES).await;
    assert_eq!(run.state, RunState::Failed, "{run:?}");
    let printed = command(&lab, &["updates", "runs", "--item", NOTES])
        .await
        .unwrap();
    let target = paapeos_core::presentation::ui::Target::UpdatesItem { item: NOTES.into() };
    let page = lab.operator.open(&target).await.unwrap().screen;
    let page = serde_json::to_string(&page).unwrap();
    for sum in &sums {
        for seen in [run.detail.as_ref().unwrap(), &printed, &page] {
            assert!(seen.contains(sum), "{sum} is not in {seen}");
        }
    }
    assert_eq!(lab.operator.installed_app("notes").await.unwrap(), before);
    // So is an install, at once.
    let sums = spoil(&host, "app-other-1.0.0.toml");
    let refused = command(&lab, &["updates", "install", "home", "other", "--yes"]).await;
    let refused = refused.unwrap_err();
    assert!(sums.iter().all(|sum| refused.contains(sum)), "{refused}");

    // The right bytes again: updated, and still of that index.
    publish(&host, &[("notes", "1.2.0"), ("other", "1.0.0")]);
    act(&lab, "updates_apply", json!({"item": NOTES}))
        .await
        .unwrap();
    let run = eventually("the update", Duration::from_secs(60), || async {
        let runs = lab.viewer.updates_runs(Some(NOTES), 1).await.ok()?;
        runs.into_iter()
            .next()
            .filter(|run| run.state == RunState::Succeeded)
    })
    .await;
    assert_eq!(run.version, "1.2.0");
    let after = lab.operator.installed_app("notes").await.unwrap().app;
    assert_eq!(after.manifest.app.version.to_string(), "1.2.0");
    let (was, is) = (before.app.origin.unwrap(), after.origin.unwrap());
    assert_eq!((&was.index, &was.address), (&is.index, &is.address));
    assert!(run.to.ends_with(&is.digest) && was.digest != is.digest);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_index_an_app_writes_of_itself_is_accepted_and_the_app_installs_from_it() {
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/apps/bookmarks/paapeos-app.toml");
    let text = std::fs::read_to_string(example).unwrap();
    // One host: the published files, and the app itself at its endpoint.
    let host = StaticHost::default();
    let parsed = paapeos_core::apps::Manifest::from_toml(&text).unwrap();
    let served = serde_json::to_value(parsed).unwrap();
    let app = Router::new()
        .route("/{name}", get(static_file))
        .with_state(host.clone())
        .route(
            "/.well-known/paapeos/manifest",
            get(move || async move { Json(served) }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let authority = listener.local_addr().unwrap().to_string();
    let base = format!("http://{authority}");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let extra = format!(
        "[app_platform]\nenabled = true\nallowed_hosts = [\"{authority}\"]\n\n[updates]\nenabled = true\n"
    );
    let options = LabOptions {
        extra,
        ..LabOptions::default()
    };
    let lab = Lab::start_with("updates-own-index", options).await;

    let work = TempDir::new("app-index");
    let manifest = work.path().join("paapeos-app.toml");
    let out = work.path().join("dist");
    // Writes the index of `text` with the command and publishes it.
    let write = |text: String, previous: bool| {
        let (lab, host, base) = (&lab, &host, &base);
        let (manifest, out) = (&manifest, &out);
        async move {
            std::fs::write(manifest, text).unwrap();
            let index = out.join("index.json");
            let mut args = vec!["app", "index", manifest.to_str().unwrap()];
            args.extend(["--id", "home", "--name", "Home apps", "--base", base]);
            args.extend(["--out", out.to_str().unwrap()]);
            if previous {
                args.extend(["--previous", index.to_str().unwrap()]);
            }
            command(lab, &args).await.unwrap();
            let mut files = host.lock().unwrap();
            for entry in std::fs::read_dir(out).unwrap() {
                let entry = entry.unwrap();
                let name = entry.file_name().into_string().unwrap();
                files.insert(name, std::fs::read(entry.path()).unwrap());
            }
        }
    };

    write(text.clone(), false).await;
    let address = format!("{base}/index.json");
    let added = command(&lab, &["updates", "index", "add", &address])
        .await
        .unwrap();
    assert!(added.contains("Home apps (home): 1"), "{added}");
    let mut install = vec!["updates", "install", "home", "bookmarks"];
    install.extend(["--endpoint", &base, "--yes"]);
    let installed = command(&lab, &install).await.unwrap();
    assert!(installed.contains("Installed bookmarks"), "{installed}");

    // The next version, written over the first index, is offered.
    let written = paapeos_core::apps::Manifest::from_toml(&text)
        .unwrap()
        .app
        .version;
    let newer = text.replace(&format!("version = \"{written}\""), "version = \"9.0.0\"");
    write(newer, true).await;
    let overview = scan(&lab).await;
    let found = item(&overview, "app:apps/home/bookmarks");
    assert_eq!(found.candidate.as_ref().unwrap().version, "9.0.0");
}
