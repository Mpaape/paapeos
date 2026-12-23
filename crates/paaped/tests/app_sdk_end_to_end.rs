//! The app SDK end to end (ADR 21): an app written outside this
//! workspace, depending on `paapeos-app-sdk` alone, is built from its own
//! Cargo workspace, run as its own process, checked with `paapeos app
//! validate` and `paapeos app check`, installed into the real `paaped`, and
//! used through it: its screen, a granted action, its search, the button of a
//! row, its form. `paapeos app new` writes a repository whose program passes the checks
//! its own workflow runs: format, lints and tests.
//!
//! The apps are built with the versions of this repository's `Cargo.lock`
//! and `--offline`, into `target/example-apps`, so the test needs no
//! network and stays fast after the first run.

mod support;

use paapeos_cli::app_dev::{self, Seen};
use paapeos_core::api::apps::{ActionRequest, InstallRequest};
use paapeos_core::api::commands::CommandAnswer;
use paapeos_core::apps::{Grants, LocalId};
use paapeos_core::model::{AuditOutcome, Role};
use paapeos_core::presentation::ui::{Block, Cell, Command as Press, Screen};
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

/// The title of the screen's table and its buttons.
fn buttons_of(screen: &Screen) -> (&str, Vec<(String, Press)>) {
    let Block::Table { title, rows, .. } = &screen.blocks[0] else {
        panic!("a table: {screen:?}")
    };
    let buttons = rows
        .iter()
        .flatten()
        .filter_map(|cell| match cell {
            Cell::Command { label, command } => Some((label.clone(), command.clone())),
            _ => None,
        })
        .collect();
    (title, buttons)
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
        let checks = app_dev::check(&url, None, Duration::from_secs(2), &Seen::default()).await;
        (checks.first().and_then(|check| check.ok) == Some(true)).then_some(())
    })
    .await;

    // Without the secret, only what needs none is asked, and the app
    // refuses the rest: it has no secret yet, so it refuses everything.
    let checks = app_dev::check(&url, None, Duration::from_secs(5), &Seen::default()).await;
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
                actions: ["add", "remove"]
                    .map(|id| LocalId::new(id).unwrap())
                    .to_vec(),
                notify: true,
                ..Grants::default()
            },
            ..InstallRequest::default()
        })
        .await
        .unwrap();
    std::fs::write(&secret_file, &installed.secret).unwrap();

    // Every route passes the check with the secret.
    let checks = app_dev::check(
        &url,
        Some(&installed.secret),
        Duration::from_secs(5),
        &Seen::default(),
    )
    .await;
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
    let checks = app_dev::check(
        &url,
        Some(&installed.secret),
        Duration::from_secs(5),
        &Seen::default(),
    )
    .await;
    let events = checks.iter().find(|check| check.name == "events").unwrap();
    assert_eq!(events.ok, Some(true), "{events:?}");
    assert!(events.detail.starts_with("1 event"), "{events:?}");

    // The button of the row: read as an operator would, it is left.
    let operator = Seen {
        person: Some("0f".repeat(16)),
        role: Some(Role::Operator),
        expect_buttons: true,
    };
    let checks = app_dev::check(
        &url,
        Some(&installed.secret),
        Duration::from_secs(5),
        &operator,
    )
    .await;
    assert!(
        checks.iter().all(|check| check.ok != Some(false)),
        "{checks:#?}"
    );
    let member = Seen {
        role: Some(Role::Member),
        ..operator
    };
    let checks = app_dev::check(
        &url,
        Some(&installed.secret),
        Duration::from_secs(5),
        &member,
    )
    .await;
    let failed: Vec<_> = checks.iter().filter(|c| c.ok == Some(false)).collect();
    assert_eq!(failed.len(), 1, "{checks:#?}");
    assert_eq!(failed[0].name, "buttons");
    assert!(checks
        .iter()
        .any(|check| check.name == "button \"Remove\" of screen bookmarks"));

    // Through paapeOS: its label, whose it is, and what is asked first are
    // the core's; a viewer reads the same rows without it.
    let screen = lab
        .operator
        .app_screen("bookmarks", "bookmarks")
        .await
        .unwrap();
    let (title, buttons) = buttons_of(&screen);
    assert_eq!(title, "Bookmarks: Addresses");
    let [(label, press)] = &buttons[..] else {
        panic!("one button: {screen:?}")
    };
    assert_eq!(label, "Remove");
    let Press::Call { confirm, .. } = press else {
        panic!("a call: {press:?}")
    };
    assert_eq!(confirm.as_deref(), Some("Bookmarks: Remove Docs?"));
    let read_only = lab
        .viewer
        .app_screen("bookmarks", "bookmarks")
        .await
        .unwrap();
    assert!(buttons_of(&read_only).1.is_empty(), "{read_only:?}");
    let no_fields = std::collections::BTreeMap::new();

    // Pressed by who was not shown it, it does nothing.
    let refused = lab.viewer.run_command(press, &no_fields).await.unwrap();
    assert_eq!(refused.status, 403, "{refused:?}");

    // Pressed, the app's sentence comes back and the row is gone.
    let pressed = lab.operator.run_command(press, &no_fields).await.unwrap();
    assert_eq!(pressed.status, 200, "{pressed:?}");
    let CommandAnswer::Screen { screen } = &pressed.answer else {
        panic!("what was said: {pressed:?}")
    };
    let Block::Notice { detail, .. } = &screen.blocks[0] else {
        panic!("a notice: {screen:?}")
    };
    let said = detail.as_deref().unwrap_or_default();
    assert!(said.ends_with(" · Docs was removed"), "{said}");
    let screen = lab
        .operator
        .app_screen("bookmarks", "bookmarks")
        .await
        .unwrap();
    assert!(
        matches!(&screen.blocks[0], Block::Notice { text, .. } if text == "No bookmarks yet."),
        "{screen:?}"
    );

    // The form, whose fields, words and question are the core's; a viewer is
    // shown none.
    let Block::Form {
        title,
        command: add,
        fields,
        submit,
        ..
    } = &screen.blocks[1]
    else {
        panic!("a form: {screen:?}")
    };
    assert_eq!(title, "Bookmarks: Add a bookmark");
    assert_eq!(submit, "Add a bookmark");
    let asked: Vec<_> = fields.iter().map(|f| (&*f.name, &*f.label)).collect();
    assert_eq!(asked, [("p.title", "Title"), ("p.url", "Address")]);
    let Press::Call { confirm, .. } = add else {
        panic!("a call: {add:?}")
    };
    assert_eq!(
        confirm.as_deref(),
        Some("Bookmarks: Run \"Add a bookmark\"?")
    );
    let read_only = lab
        .viewer
        .app_screen("bookmarks", "bookmarks")
        .await
        .unwrap();
    assert_eq!(read_only.blocks.len(), 1, "{read_only:?}");

    // A value that is too long comes back in its field; the rest stays.
    let filled = |title: &str| {
        [("p.title", title), ("p.url", "https://maps.example.org/")]
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let long = "x".repeat(121);
    let refused = lab.operator.run_command(add, &filled(&long)).await.unwrap();
    assert_eq!(refused.status, 422, "{refused:?}");
    let CommandAnswer::Screen { screen } = &refused.answer else {
        panic!("the form again: {refused:?}")
    };
    let Block::Form { fields, .. } = &screen.blocks[0] else {
        panic!("the form again: {screen:?}")
    };
    assert_eq!(fields[0].value, long);
    assert_eq!(
        fields[0].error.as_deref(),
        Some("At most 120 characters, on one line.")
    );
    assert_eq!(fields[1].error, None);
    assert_eq!(fields[1].value, "https://maps.example.org/");

    // Filled in right, the row is there.
    let sent = lab
        .operator
        .run_command(add, &filled("Maps"))
        .await
        .unwrap();
    assert_eq!(sent.status, 200, "{sent:?}");
    let screen = lab
        .operator
        .app_screen("bookmarks", "bookmarks")
        .await
        .unwrap();
    let Block::Table { rows, .. } = &screen.blocks[0] else {
        panic!("a table: {screen:?}")
    };
    assert_eq!(rows[0][0], Cell::text("Maps"));

    lab.kill().await;
}
