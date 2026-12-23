//! The app SDK end to end (ADR 21): an app written outside this
//! workspace, depending on `paapeos-app-sdk` alone, is built from its own
//! Cargo workspace, run as its own process, checked with `paapeos app
//! validate` and `paapeos app check`, installed into the real `paaped`, and
//! used through it: its screen, a granted action, its search. `paapeos app
//! new` writes a repository whose program passes the checks its own workflow
//! runs: format, lints and tests.
//!
//! The apps are built with the versions of this repository's `Cargo.lock`
//! and `--offline`, into `target/example-apps`, so the test needs no
//! network and stays fast after the first run.

mod support;

use paapeos_cli::app_dev;
use paapeos_core::api::apps::{ActionRequest, InstallRequest};
use paapeos_core::apps::{Grants, LocalId};
use paapeos_core::model::AuditOutcome;
use paapeos_core::presentation::ui::{Block, Cell};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use support::{eventually, Lab, LabOptions, TempDir};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Copies an app's workspace into `into`, points its SDK at this
/// repository's, gives it this repository's lock file, and builds it.
/// Returns the binary.
fn build(app: &Path, into: &Path, name: &str) -> PathBuf {
    let sdk = root()
        .join("crates/paapeos-app-sdk")
        .canonicalize()
        .unwrap();
    std::fs::create_dir_all(into).unwrap();
    for entry in ["Cargo.toml", "paapeos-app.toml", "src", "tests"] {
        if app.join(entry).exists() {
            copy(&app.join(entry), &into.join(entry));
        }
    }
    let manifest = into.join("Cargo.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    let pointed: String = text
        .lines()
        .map(|line| {
            if line.starts_with("paapeos-app-sdk") {
                format!(
                    "paapeos-app-sdk = {{ path = {:?} }}",
                    sdk.display().to_string()
                )
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&manifest, pointed).unwrap();
    std::fs::copy(root().join("Cargo.lock"), into.join("Cargo.lock")).unwrap();
    cargo(into, &["build", "--offline", "--quiet"]);
    target()
        .join("debug")
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

fn target() -> PathBuf {
    root().join("target/example-apps")
}

/// Runs cargo in an app's workspace, which must succeed.
fn cargo(app: &Path, args: &[&str]) {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let status = Command::new(cargo)
        .args(args)
        .current_dir(app)
        .env("CARGO_TARGET_DIR", target())
        .status()
        .expect("cargo runs");
    assert!(status.success(), "cargo {args:?} in {}", app.display());
}

fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            copy(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        std::fs::copy(from, to).unwrap();
    }
}

/// A free port on the loopback interface.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_on_the_sdk_alone_is_built_checked_installed_and_used() {
    let work = TempDir::new("sdk");

    // `paapeos app new` writes an app that validates, builds and passes the
    // checks of its own workflow.
    let fresh = work.path().join("hello-lab");
    let sdk = root()
        .join("crates/paapeos-app-sdk")
        .canonicalize()
        .unwrap();
    let repository = app_dev::Files::Repository { license: true };
    let (_, files) = app_dev::new(&fresh, None, Some(&sdk), repository).unwrap();
    for file in &files {
        assert!(fresh.join(file).is_file(), "{file}");
    }
    assert_eq!(
        app_dev::validate(&fresh).unwrap().app.id.as_str(),
        "hello-lab"
    );
    let built = work.path().join("hello-build");
    build(&fresh, &built, "hello-lab");
    cargo(&built, &["fmt", "--all", "--", "--check"]);
    cargo(
        &built,
        &[
            "clippy",
            "--offline",
            "--quiet",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
    );
    cargo(&built, &["test", "--offline", "--quiet"]);

    // The example, from its own workspace.
    let example = root().join("examples/apps/bookmarks");
    assert_eq!(
        app_dev::validate(&example).unwrap().app.id.as_str(),
        "bookmarks"
    );
    let binary = build(&example, &work.path().join("bookmarks"), "bookmarks");

    let port = free_port();
    let authority = format!("127.0.0.1:{port}");
    let url = format!("http://{authority}");
    let secret_file = work.path().join("secret");
    let _app = Running(
        Command::new(&binary)
            .env("PAAPEOS_APP_ADDRESS", &authority)
            .env("PAAPEOS_APP_SECRET_FILE", &secret_file)
            .env_remove("PAAPEOS_APP_SECRET")
            .env("BOOKMARKS_FILE", work.path().join("bookmarks.json"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the app starts"),
    );
    eventually("the app answers", Duration::from_secs(20), || async {
        let checks = app_dev::check(&url, None, Duration::from_secs(2)).await;
        (checks.first().and_then(|check| check.ok) == Some(true)).then_some(())
    })
    .await;

    // Without the secret, only what needs none is asked, and the app
    // refuses the rest: it has no secret yet, so it refuses everything.
    let checks = app_dev::check(&url, None, Duration::from_secs(5)).await;
    assert!(
        checks.iter().all(|check| check.ok != Some(false)),
        "{checks:#?}"
    );
    assert!(checks
        .iter()
        .any(|check| check.name == "secret (no secret)" && check.ok == Some(true)));

    // Installed into the real server, which makes the secret.
    let mut lab = Lab::start_with(
        "sdk",
        LabOptions {
            extra: format!("[app_platform]\nenabled = true\nallowed_hosts = [\"{authority}\"]\n"),
            ..LabOptions::default()
        },
    )
    .await;
    let installed = lab
        .operator
        .install_app(&InstallRequest {
            endpoint: Some(url.clone()),
            grants: Grants {
                actions: vec![LocalId::new("add").unwrap()],
                notify: true,
                ..Grants::default()
            },
            ..InstallRequest::default()
        })
        .await
        .unwrap();
    std::fs::write(&secret_file, &installed.secret).unwrap();

    // Every route passes the check with the secret.
    let checks = app_dev::check(&url, Some(&installed.secret), Duration::from_secs(5)).await;
    assert!(
        checks.iter().all(|check| check.ok != Some(false)),
        "{checks:#?}"
    );
    assert!(checks
        .iter()
        .any(|check| check.name == "screen bookmarks" && check.ok == Some(true)));

    // Used through paapeOS: the granted action, then the screen and search.
    let added = lab
        .operator
        .run_app_action(
            "bookmarks",
            "add",
            &ActionRequest {
                params: json!({ "title": "Docs", "url": "https://docs.example.org/" })
                    .as_object()
                    .unwrap()
                    .clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(added.event.outcome, AuditOutcome::Succeeded, "{added:?}");
    let screen = lab
        .viewer
        .app_screen("bookmarks", "bookmarks")
        .await
        .unwrap();
    let Block::Table { rows, .. } = &screen.blocks[0] else {
        panic!("a table: {screen:?}")
    };
    assert_eq!(rows[0][0], Cell::text("Docs"));
    let found = lab.viewer.search_apps("doc").await.unwrap();
    assert_eq!(found.hits.len(), 1, "{found:?}");
    assert_eq!(found.hits[0].title, "Docs");

    // The addition is an event, sent once after its cursor.
    let checks = app_dev::check(&url, Some(&installed.secret), Duration::from_secs(5)).await;
    let events = checks.iter().find(|check| check.name == "events").unwrap();
    assert_eq!(events.ok, Some(true), "{events:?}");
    assert!(events.detail.starts_with("1 event"), "{events:?}");

    lab.kill().await;
}
