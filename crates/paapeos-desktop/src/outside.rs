//! Handing an address to the system: its browser, or its mail program for
//! `mailto:`, or its authenticator app. Only addresses the rules of `links` sent here arrive, and
//! they are passed as one argument, never through a shell.

use paapeos_client::Url;
use paapeos_desktop::links::AUTHENTICATOR;
use std::process::{Command, Stdio};

/// Opens `url` with the system's handler for its scheme.
pub fn open(url: &Url) {
    if !matches!(url.scheme(), "http" | "https" | "mailto" | AUTHENTICATOR) {
        return;
    }
    let mut command = handler();
    command
        .arg(url.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Err(error) = command.spawn() {
        eprintln!(
            "paapeos-desktop: cannot open {} in the browser: {error}",
            paapeos_desktop::links::shown(url)
        );
    }
}

#[cfg(target_os = "macos")]
fn handler() -> Command {
    Command::new("open")
}

#[cfg(windows)]
fn handler() -> Command {
    let mut command = Command::new("rundll32");
    command.arg("url.dll,FileProtocolHandler");
    command
}

#[cfg(not(any(windows, target_os = "macos")))]
fn handler() -> Command {
    Command::new("xdg-open")
}
