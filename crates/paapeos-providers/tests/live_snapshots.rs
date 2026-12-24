//! Snapshots before an update against a real cluster: the kind cluster, the
//! CSI hostpath driver and the snapshot controller that
//! `.github/live/updates/snapshots.sh` starts, with the account of
//! `deploy/kubernetes/updates.yaml`. Without them the test says it was
//! skipped and passes, and proves nothing.

mod live;

use paapeos_core::config::Config;
use paapeos_core::updates::{ItemRef, Snapshots, Updater};
use paapeos_providers::http::HttpSettings;
use paapeos_providers::updates::kubernetes::KubeApi;
use paapeos_providers::updates::snapshots::{VolumeSnapshots, KEPT};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

/// `kubectl` as the cluster's administrator, to set up and to look: the
/// adapters use the updater's account only.
fn kubectl(arguments: &[&str]) -> String {
    let output = Command::new("kubectl")
        .args(["--namespace", "web"])
        .args(arguments)
        .output()
        .expect("kubectl runs");
    assert!(
        output.status.success(),
        "kubectl {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn snapshot_names() -> Vec<String> {
    kubectl(&["get", "volumesnapshots", "-o", "name"])
        .lines()
        .map(|line| line.rsplit('/').next().unwrap_or(line).to_string())
        .collect()
}

fn marker() -> String {
    kubectl(&["exec", "deploy/site", "--", "cat", "/data/marker"])
}

fn rolled_out() {
    kubectl(&["rollout", "status", "deploy/site", "--timeout=180s"]);
}

async fn healthy(updater: &Arc<dyn Updater>, item: &ItemRef) {
    live::eventually("a healthy workload", Duration::from_secs(240), || async {
        updater.health(item).await.ok().filter(|h| h.healthy())
    })
    .await;
}

/// The steps of docs/how-to/keep-the-lab-patched.md, as a person takes them.
fn restore(snapshot: &str, image: &str) {
    kubectl(&["scale", "deploy/site", "--replicas=0"]);
    kubectl(&[
        "wait",
        "--for=delete",
        "pod",
        "-l",
        "app=site",
        "--timeout=180s",
    ]);
    kubectl(&["set", "image", "deploy/site", &format!("app={image}")]);
    kubectl(&["delete", "pvc", "site-data", "--timeout=180s"]);
    let claim = serde_json::json!({
        "apiVersion": "v1",
        "kind": "PersistentVolumeClaim",
        "metadata": {"name": "site-data", "namespace": "web"},
        "spec": {
            "storageClassName": "csi-hostpath-sc",
            "accessModes": ["ReadWriteOnce"],
            "resources": {"requests": {"storage": "64Mi"}},
            "dataSource": {
                "apiGroup": "snapshot.storage.k8s.io",
                "kind": "VolumeSnapshot",
                "name": snapshot,
            },
        },
    });
    let file = tempfile::TempDir::with_prefix("paapeos-restored-claim.json-").unwrap();
    let file = file.path().join("d");
    std::fs::write(&file, claim.to_string()).expect("written");
    kubectl(&["apply", "-f", file.to_str().expect("a path")]);
    kubectl(&["scale", "deploy/site", "--replicas=1"]);
    rolled_out();
}

#[tokio::test]
async fn snapshots() {
    let Some(product) = live::product("snapshots") else {
        return;
    };
    let (token, ca) = (product.token_file(), product.var("CA_FILE"));
    let (old, new) = (product.var("OLD_IMAGE"), product.var("NEW_IMAGE"));
    let config = Config::from_toml(&format!(
        "[[services]]\nid = 'cluster'\nadapter = 'kubernetes'\nurl = '{}'\n\
         token_file = '{token}'\n[services.options]\nca_file = '{ca}'\n\
         [updates]\nenabled = true\napply = true\n\
         [[updates.clusters]]\nservice = 'cluster'\nnamespaces = ['web']\n\
         token_file = '{token}'\nsnapshot_class = 'csi-hostpath-snapclass'\n",
        product.url
    ))
    .expect("a valid file");
    let built = paapeos_providers::updates::build(
        &config.updates,
        &config.services,
        &HttpSettings::default(),
    )
    .expect("it builds");
    let (updater, adapter) = (built.updaters[0].clone(), built.snapshots[0].clone());
    let item = |name: &str| -> ItemRef {
        format!("image:cluster/web/{name}/app")
            .parse()
            .expect("an item")
    };
    let site = item("site");
    rolled_out();
    assert_eq!(marker(), "before the update");

    // A ready snapshot of the claim, and only then the new image.
    assert!(adapter.can(&site));
    let first = adapter
        .snapshot(&site, "run-0000000001")
        .await
        .expect("a snapshot");
    assert_eq!(snapshot_names(), [first.as_str()]);
    let ready = kubectl(&[
        "get",
        "volumesnapshot",
        &first,
        "-o",
        "jsonpath={.status.readyToUse} {.spec.source.persistentVolumeClaimName}",
    ]);
    assert_eq!(ready, "true site-data");
    updater.apply(&site, &new).await.expect("applied");
    healthy(&updater, &site).await;
    assert_eq!(updater.current(&site).await.expect("its image"), new);

    // What the new version wrote is undone by hand, with the data of before.
    kubectl(&[
        "exec",
        "deploy/site",
        "--",
        "sh",
        "-c",
        "echo 'after the update' > /data/marker && sync",
    ]);
    restore(&first, &old);
    assert_eq!(marker(), "before the update");

    // Older sets than the ones kept go.
    let mut taken = vec![first];
    for n in 2..=KEPT + 2 {
        tokio::time::sleep(Duration::from_millis(1100)).await;
        let name = adapter.snapshot(&site, &format!("run-{n:010}")).await;
        taken.push(name.expect("a snapshot"));
    }
    let mut kept = taken.split_off(taken.len() - KEPT);
    kept.sort();
    live::eventually("the old ones gone", Duration::from_secs(120), || async {
        let mut left = snapshot_names();
        left.sort();
        (left == kept).then_some(())
    })
    .await;

    // What cannot be snapshotted says why, and nothing is left behind.
    let refused = adapter
        .snapshot(&item("host"), "run-0000000100")
        .await
        .expect_err("a hostPath");
    assert!(
        refused.to_string().contains("volume files is a hostPath"),
        "{refused}"
    );
    let api = KubeApi::new(
        &config.services[0],
        Some(token.clone().into()),
        &HttpSettings::default(),
    )
    .expect("a client");
    let impatient = VolumeSnapshots::new(
        "cluster",
        vec!["web".to_string()],
        Some("csi-hostpath-snapclass".to_string()),
        api,
        Duration::from_secs(30),
    );
    // Its claim is of the storage kind ships with, which takes none.
    let refused = impatient
        .snapshot(&item("local"), "run-0000000101")
        .await
        .expect_err("no snapshot support");
    println!("storage with no snapshot support: {refused}");
    assert!(
        refused.to_string().contains("claim local-data"),
        "{refused}"
    );
    assert!(!refused.to_string().contains("gave no reason"), "{refused}");
    assert!(!adapter.can(&"image:cluster/other/site/app".parse().expect("an item")));
    live::eventually("nothing more", Duration::from_secs(120), || async {
        (snapshot_names().len() == KEPT).then_some(())
    })
    .await;
}
