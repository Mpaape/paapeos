//! The deployment files in `deploy/` must run the version being built.
//!
//! A manifest that pins an older image with a newer configuration fails at
//! start: before 0.9 unknown configuration keys are errors. And the state file
//! has a single writer, so a rolling update with a surge pod never finishes.

const KUBERNETES: &str = include_str!("../../../deploy/kubernetes/paapeos.yaml");
const COMPOSE: &str = include_str!("../../../deploy/compose/compose.yaml");
const DEPLOY_DOC: &str = include_str!("../../../docs/how-to/install-offline.md");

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

#[test]
fn the_compose_file_runs_this_version() {
    assert!(
        COMPOSE.contains(&image()),
        "deploy/compose/compose.yaml must use {}",
        image()
    );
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
