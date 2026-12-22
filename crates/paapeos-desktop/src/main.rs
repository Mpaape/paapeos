//! `paapeos-desktop`: the visual shell of paapeOS in a window of its own,
//! on Linux, Windows and macOS (ADR 42).
//!
//! Without a command it opens paapeOS; `install` and `uninstall` add it to
//! the system's menu and take it away; `sign-out` forgets this device.

// The window, on Windows, is a program of its own: no console opens with it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
// WebView2's COM interface, for what `wry` does not pass on (ADR 42).
#[cfg(windows)]
#[allow(unsafe_code)]
mod gesture;
mod icon;
mod outside;

use clap::Parser;
use paapeos_desktop::config::{Command, Options, Settings};
use paapeos_desktop::install::{self, Places, System};
use paapeos_desktop::vault::{Keeper, SystemVault};
use std::process::ExitCode;

fn main() -> ExitCode {
    let options = Options::parse();
    let settings = match Settings::resolve(&options) {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("paapeos-desktop: {error}");
            return ExitCode::FAILURE;
        }
    };
    let done = match &options.command {
        None => app::run(&options, settings),
        Some(Command::Install) => install_entry(),
        Some(Command::Uninstall) => uninstall_entry(),
        Some(Command::SignOut) => sign_out(&settings),
        Some(Command::Icon { file }) => std::fs::write(file, install::windows_icon())
            .map_err(|error| format!("{}: {error}", file.display())),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("paapeos-desktop: {message}");
            ExitCode::FAILURE
        }
    }
}

fn the_plan() -> Result<install::Plan, String> {
    let exe = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(|error| format!("cannot find this program's own file: {error}"))?;
    let places = Places::current().ok_or("this system names no home directory")?;
    Ok(install::plan(System::current(), &places, &exe))
}

fn install_entry() -> Result<(), String> {
    let plan = the_plan()?;
    let written = install::install(&plan).map_err(|error| error.to_string())?;
    for path in written {
        println!("wrote {}", path.display());
    }
    Ok(())
}

fn uninstall_entry() -> Result<(), String> {
    let plan = the_plan()?;
    let removed = install::uninstall(&plan).map_err(|error| error.to_string())?;
    if removed.is_empty() {
        println!("nothing to remove");
    }
    for path in removed {
        println!("removed {}", path.display());
    }
    Ok(())
}

/// Revokes this device's credential on the server when it can, then
/// forgets it here in any case.
fn sign_out(settings: &Settings) -> Result<(), String> {
    let url = settings
        .url
        .clone()
        .ok_or("no server: pass --url, set PAAPEOS_URL or open paapeos-desktop once")?;
    let config = settings
        .client_config(&url)
        .map_err(|error| error.to_string())?;
    let keeper = Keeper::new(Box::new(SystemVault));
    let server = config.base().as_str().to_string();
    let Some(credential) = keeper.load(&server) else {
        println!("this device holds no credential for {server}");
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let revoked = runtime.block_on(async {
        let client = paapeos_client::Client::new(config.with_token(credential))?;
        let list = client.sessions().await?;
        let paapeos_core::Section::Ready(sessions) = list.sessions else {
            return Ok(false);
        };
        match sessions.iter().find(|session| session.current) {
            Some(own) => client.revoke_session(&own.id).await.map(|_| true),
            None => Ok(false),
        }
    });
    keeper.forget(&server);
    match revoked {
        Ok(true) => println!("revoked on {server} and forgotten here"),
        Ok(false) => println!("forgotten here; revoke it under Devices if it is still listed"),
        Err(error) => println!(
            "forgotten here; the server could not be told ({error}): revoke it under Devices"
        ),
    }
    Ok(())
}
