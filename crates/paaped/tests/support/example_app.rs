//! An app of `examples/apps`, built from its own Cargo workspace and run as
//! its own process, for the tests that install one.
//!
//! The apps are built with the versions of this repository's `Cargo.lock`
//! and `--offline`, into `target/example-apps`, so a test needs no network
//! and stays fast after the first run.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// The root of this repository.
pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Copies an app's workspace into `into`, points its SDK at this
/// repository's, gives it this repository's lock file, and builds it.
/// Returns the binary.
pub fn build(app: &Path, into: &Path, name: &str) -> PathBuf {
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
pub fn cargo(app: &Path, args: &[&str]) {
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
pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A running app, stopped when dropped.
pub struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts an app at `authority`, its secret read from `secret_file`.
pub fn run(binary: &Path, authority: &str, secret_file: &Path) -> Running {
    Running(
        Command::new(binary)
            .env("PAAPEOS_APP_ADDRESS", authority)
            .env("PAAPEOS_APP_SECRET_FILE", secret_file)
            .env_remove("PAAPEOS_APP_SECRET")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the app starts"),
    )
}

/// Starts the bookmarks app at `authority`, its secret read from
/// `secret_file` and its list from `bookmarks`.
pub fn run_bookmarks(
    binary: &Path,
    authority: &str,
    secret_file: &Path,
    bookmarks: &Path,
) -> Running {
    Running(
        Command::new(binary)
            .env("PAAPEOS_APP_ADDRESS", authority)
            .env("PAAPEOS_APP_SECRET_FILE", secret_file)
            .env_remove("PAAPEOS_APP_SECRET")
            .env("BOOKMARKS_FILE", bookmarks)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the app starts"),
    )
}
