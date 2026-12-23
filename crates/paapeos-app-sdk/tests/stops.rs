//! An app served by [`run`] ends by itself when it is asked to stop as a
//! container or a service is, with SIGTERM. This test executable, run again,
//! is the app.
#![cfg(unix)]

use paapeos_app_sdk::{run, App, Manifest, Secret};
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Set, this executable serves an app instead of testing.
const SERVES: &str = "PAAPEOS_TEST_SERVES";

struct Quiet(Manifest);

impl App for Quiet {
    fn manifest(&self) -> &Manifest {
        &self.0
    }
}

/// The app, when this executable is run again; otherwise nothing.
#[test]
fn an_app_until_it_is_stopped() {
    if std::env::var_os(SERVES).is_none() {
        return;
    }
    let manifest = Manifest::from_toml(
        r#"
manifest_version = 1
[app]
id = "quiet"
version = "0.1.0"
name = "Quiet"
section = "apps"
icon = "apps"
levels = ["shortcut", "health"]
[entry]
kind = "http"
protocol = "paapeos-app/1"
[health]
path = "/healthz"
"#,
    )
    .unwrap();
    let secret = Secret::from_env().unwrap();
    run(Quiet(manifest), secret, "127.0.0.1:0").unwrap();
}

#[test]
fn an_app_asked_to_stop_ends_by_itself() {
    let mut app = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "an_app_until_it_is_stopped", "--nocapture"])
        .env(SERVES, "1")
        .env("PAAPEOS_APP_SECRET", "quiet")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(app.stderr.take().unwrap()).lines();
    assert!(
        said.any(|line| line.unwrap().contains("quiet listening on http://")),
        "the app never served"
    );
    let asked = Command::new("kill")
        .args(["-TERM", &app.id().to_string()])
        .status()
        .unwrap();
    assert!(asked.success());
    let limit = Instant::now() + Duration::from_secs(20);
    let ended = loop {
        if let Some(status) = app.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > limit {
            app.kill().unwrap();
            panic!("the app did not stop");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(
        ended.success(),
        "ended by the signal and not by itself: {ended}"
    );
}
