//! The deployment files in `deploy/` must run the version being built.
//!
//! A manifest that pins an older image with a newer configuration fails at
//! start: before 0.9 unknown configuration keys are errors. And the state file
//! has a single writer, so a rolling update with a surge pod never finishes.

const KUBERNETES: &str = include_str!("../../../deploy/kubernetes/paapeos.yaml");
const KUBERNETES_CONFIG: &str = include_str!("../../../deploy/kubernetes/config.toml");
const UPDATER: &str = include_str!("../../../deploy/kubernetes/updates.yaml");
const COMPOSE: &str = include_str!("../../../deploy/compose/compose.yaml");
const DEPLOY_DOC: &str = include_str!("../../../docs/how-to/install-offline.md");
const COMPOSE_TUTORIAL: &str = include_str!("../../../docs/tutorials/first-deploy-compose.md");
const DOCKERFILE: &str = include_str!("../../../Dockerfile");

fn image() -> String {
    format!("ghcr.io/mpaape/paapeos:{}", env!("CARGO_PKG_VERSION"))
}

#[test]
fn the_kubernetes_manifest_runs_this_version() {
    assert!(
        KUBERNETES.contains(&image()),
        "deploy/kubernetes/paapeos.yaml must use {}",
        image()
    );
}

/// The rules of a manifest, comments apart: the text from `- apiGroups:` to
/// the next one or the end of its document.
fn rules(manifest: &str) -> Vec<String> {
    let text: String = manifest
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .map(|line| format!("{}\n", line.trim()))
        .collect();
    text.split("\n---\n")
        .flat_map(|document| document.split("- apiGroups:").skip(1))
        .map(|rule| rule.trim_end().to_string())
        .collect()
}

#[test]
fn the_updater_may_snapshot_claims_and_the_server_account_may_not() {
    let updater = rules(UPDATER);
    for rule in [
        " [\"\"]\nresources: [persistentvolumeclaims]\nverbs: [get]",
        " [snapshot.storage.k8s.io]\nresources: [volumesnapshots]\nverbs: [create, get, list, delete]",
    ] {
        assert!(
            updater.iter().any(|found| found == rule),
            "deploy/kubernetes/updates.yaml must have the rule {rule:?}: {updater:?}"
        );
    }
    assert!(
        !KUBERNETES.contains("volumesnapshots"),
        "snapshots are the updater's, which is opt-in"
    );
}

#[test]
fn the_compose_file_runs_this_version() {
    assert!(
        COMPOSE.contains(&image()),
        "deploy/compose/compose.yaml must use {}",
        image()
    );
}

#[test]
fn the_compose_server_keeps_its_state() {
    const DIRECTORY: &str = "/var/lib/paapeos";
    // A checkout on Windows may have other line ends.
    let compose = COMPOSE.replace('\r', "");
    let tutorial = COMPOSE_TUTORIAL.replace('\r', "");
    let dockerfile = DOCKERFILE.replace('\r', "");
    // A named volume at the state's directory, declared below.
    assert!(
        compose.contains(&format!("\n      - state:{DIRECTORY}\n"))
            && compose.contains("\nvolumes:\n  state:"),
        "deploy/compose/compose.yaml must mount a named volume at {DIRECTORY}"
    );
    // The configuration the tutorial writes keeps the state inside it.
    let written = tutorial
        .split_once("<<'TOML'\n")
        .and_then(|(_, rest)| rest.split_once("\nTOML\n"))
        .expect("the tutorial writes config.toml")
        .0;
    let config: toml::Table = toml::from_str(written).unwrap();
    let path = config
        .get("state")
        .and_then(|state| state.get("path"))
        .and_then(toml::Value::as_str)
        .expect("[state] path in the tutorial's configuration");
    assert!(path.starts_with(&format!("{DIRECTORY}/")), "{path}");
    // The image runs as nonroot with a read-only root: the volume takes its
    // owner from a directory the image has.
    assert!(
        dockerfile.contains(&format!(
            "COPY --from=state --chown=nonroot:nonroot {DIRECTORY} {DIRECTORY}\n"
        )),
        "the Dockerfile must make {DIRECTORY} owned by the account it runs as"
    );
    assert!(dockerfile.contains("\nUSER nonroot:nonroot\n"));
}

/// A new server starts with nobody signed in and keeps who comes: without a
/// volume at the state's directory the users would go with the pod.
#[test]
fn the_kubernetes_server_asks_for_a_sign_in_and_keeps_its_users() {
    let config: toml::Table = toml::from_str(KUBERNETES_CONFIG).unwrap();
    assert_eq!(config["auth"]["mode"].as_str(), Some("token"));
    let path = config["state"]["path"].as_str().unwrap();
    let directory = path.rsplit_once('/').unwrap().0;
    let manifest = KUBERNETES.replace('\r', "");
    assert!(
        manifest.contains(&format!(
            "- name: state\n              mountPath: {directory}\n"
        )),
        "a volume at {directory}"
    );
    assert!(manifest.contains("claimName: paapeos-state"));
    assert!(manifest.contains("kind: PersistentVolumeClaim\nmetadata:\n  name: paapeos-state"));
    assert!(manifest.contains("fsGroup: 65532"), "it is writable");
}

#[test]
fn the_deploy_guide_loads_this_version() {
    let tar = format!("paapeos-image-{}-amd64.tar", env!("CARGO_PKG_VERSION"));
    assert!(
        DEPLOY_DOC.contains(&tar),
        "docs/how-to/install-offline.md must name {tar}"
    );
}

#[test]
fn the_kubernetes_update_never_runs_two_pods_on_one_state_file() {
    assert!(
        KUBERNETES.contains("type: Recreate"),
        "the deployment must use strategy Recreate"
    );
    assert!(
        !KUBERNETES.contains("type: RollingUpdate"),
        "a rolling update would open the state file twice"
    );
}
