//! `paaped install`, `paaped uninstall` and, on Windows, `paaped service`:
//! the server as a service of the system it runs on.

use crate::Cli;
use paapeos_service::cli::{self, Action, Request};
use paapeos_service::{ConfigFile, Description, Layout, Upgrades};
use std::path::Path;
use std::time::Duration;

/// The first configuration for `paaped install`: it listens only on this
/// machine. Packages use token mode instead; only the state's path differs
/// per system here.
const FIRST_CONFIG: &str = include_str!("first-config.toml");

/// The state's path in [`FIRST_CONFIG`], as written there.
const STATE_IN_FIRST_CONFIG: &str = "\"/var/lib/paapeos/state.redb\"";

/// The first configuration for a layout.
fn first_config(layout: &Layout) -> String {
    let state = layout.data.join("state.redb");
    let quoted = toml::Value::String(state.to_string_lossy().into_owned()).to_string();
    FIRST_CONFIG.replace(STATE_IN_FIRST_CONFIG, &quoted)
}

/// The server as a service: the units come from `deploy/`.
pub(crate) fn description() -> Description {
    Description {
        name: "paapeos",
        summary: "paapeOS",
        program: "paaped",
        systemd_unit: include_str!("../../../deploy/systemd/paapeos.service"),
        openrc_script: include_str!("../../../deploy/openrc/paapeos.openrc"),
        launchd_plist: include_str!("../../../deploy/launchd/paapeos.plist"),
        systemd_dynamic_user: true,
        upgrade: None,
        updates: None,
        config: Some(ConfigFile {
            dir: "paapeos",
            contents: first_config,
        }),
        marker: None,
        stop_timeout: Duration::from_secs(30),
        windows_args: |layout| {
            let config = layout.config.as_deref().unwrap_or(Path::new("config.toml"));
            vec![
                "--config".into(),
                config.to_string_lossy().into_owned(),
                "service".into(),
            ]
        },
        by_hand: |layout| {
            format!(
                "{} --config {}",
                layout.binary.display(),
                layout
                    .config
                    .as_deref()
                    .unwrap_or(Path::new("config.toml"))
                    .display()
            )
        },
    }
}

fn after_install(layout: &Layout) -> Vec<String> {
    let config = layout
        .config
        .as_deref()
        .unwrap_or(Path::new("config.toml"))
        .display()
        .to_string();
    vec![
        format!("Its configuration: {config}. After a change: paaped --check --config \"{config}\", then install again or restart the service."),
        "A new configuration answers on http://127.0.0.1:8080 only.".to_string(),
    ]
}

/// `paaped install`.
pub(crate) fn install(config: Option<&Path>, dry_run: bool) -> i32 {
    let description = description();
    cli::run(
        &Request {
            command: "paaped install",
            description: &description,
            config,
            dry_run,
            after: &after_install,
        },
        &Action::Install {
            setup: &|_, _| Ok(None),
            secrets: &[],
            upgrades: &Upgrades::Off,
            updates: None,
        },
    )
}

/// `paaped uninstall`.
pub(crate) fn uninstall(purge: bool, dry_run: bool) -> i32 {
    let description = description();
    cli::run(
        &Request {
            command: "paaped uninstall",
            description: &description,
            config: None,
            dry_run,
            after: &|_| Vec::new(),
        },
        &Action::Uninstall { purge },
    )
}

/// `paaped service`: what the Windows service control manager starts. The
/// server logs to `paaped.log` beside its configuration, from the start of
/// this run.
#[cfg(windows)]
pub(crate) fn run(cli: Cli) -> i32 {
    use std::sync::{Mutex, OnceLock};
    static WORK: OnceLock<Mutex<Option<Cli>>> = OnceLock::new();
    fn body(stop: std::sync::mpsc::Receiver<()>) -> i32 {
        let Some(cli) = WORK
            .get()
            .and_then(|work| work.lock().ok().and_then(|mut work| work.take()))
        else {
            return 1;
        };
        let stopped = async move {
            let _ = tokio::task::spawn_blocking(move || stop.recv()).await;
            tracing::info!("the service is stopping");
        };
        // The service control manager's thread has one mebibyte of stack:
        // the server runs on one with the program's stack (issue 61).
        let result = paapeos_core::stack::on_program_stack(|| {
            tokio::runtime::Runtime::new()
                .map_err(anyhow::Error::from)
                .and_then(|runtime| runtime.block_on(crate::serve(cli, stopped)))
        })
        .map_err(anyhow::Error::from)
        .and_then(|result| result);
        match result {
            Ok(()) => 0,
            Err(error) => {
                tracing::error!("{error:#}");
                1
            }
        }
    }
    if let Some(dir) = cli.config.parent() {
        if let Ok(log) = std::fs::File::create(dir.join("paaped.log")) {
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_writer(Mutex::new(log))
                .init();
        }
    }
    let cli = Cli {
        command: None,
        ..cli
    };
    let _ = WORK.set(Mutex::new(Some(cli)));
    match paapeos_service::windows::run("paapeos", Duration::from_secs(40), body) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("error: {error}");
            1
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn run(_cli: Cli) -> i32 {
    eprintln!(
        "error: `paaped service` is what the Windows service control manager runs; run paaped \
         itself here"
    );
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_service::{Manager, Os, System};
    use std::path::PathBuf;

    fn system(os: Os, manager: Manager) -> System {
        System {
            os,
            manager: Some(manager),
            root: PathBuf::from("/"),
            program_files: PathBuf::from(r"C:\Program Files"),
            program_data: PathBuf::from(r"C:\ProgramData"),
        }
    }

    #[test]
    fn the_first_configuration_is_loopback_with_sign_in_and_this_systems_state() {
        let description = description();
        let linux = Layout::new(&description, &system(Os::Linux, Manager::Systemd), None);
        // A simulated Unix layout still uses the host separator on join.
        let unix_config = |layout: &Layout| {
            let config = first_config(layout);
            let parsed: toml::Value = toml::from_str(&config).unwrap();
            let state = &parsed["state"]["path"];
            let unix = state.as_str().unwrap().replace('\\', "/");
            config.replace(&state.to_string(), &toml::Value::String(unix).to_string())
        };
        assert_eq!(unix_config(&linux), FIRST_CONFIG, "on Linux, the same text");
        assert!(FIRST_CONFIG.contains("listen = \"127.0.0.1:8080\""));
        assert!(FIRST_CONFIG.contains(STATE_IN_FIRST_CONFIG));
        let mac = Layout::new(&description, &system(Os::MacOs, Manager::Launchd), None);
        assert!(unix_config(&mac)
            .contains("path = \"/Library/Application Support/paapeos/data/state.redb\""));
        let windows = Layout::new(
            &description,
            &system(Os::Windows, Manager::WindowsScm),
            None,
        );
        let text = first_config(&windows);
        // Whatever the separator, it is valid TOML and names the state.
        let parsed: toml::Value = toml::from_str(&text).unwrap();
        let state = parsed["state"]["path"].as_str().unwrap();
        assert_eq!(Path::new(state), windows.data.join("state.redb"));
        for layout in [&linux, &mac, &windows] {
            let parsed: toml::Value = toml::from_str(&first_config(layout)).unwrap();
            assert_eq!(parsed["server"]["listen"].as_str(), Some("127.0.0.1:8080"));
            assert_eq!(parsed["auth"]["mode"].as_str(), Some("token"));
        }
    }

    #[test]
    fn the_units_name_the_paths_the_installer_makes() {
        let description = description();
        for (os, manager, unit) in [
            (Os::Linux, Manager::Systemd, description.systemd_unit),
            (Os::Linux, Manager::OpenRc, description.openrc_script),
            (Os::MacOs, Manager::Launchd, description.launchd_plist),
        ] {
            let layout = Layout::new(&description, &system(os, manager), None);
            assert!(
                unit.contains(&*layout.binary.to_string_lossy()),
                "{manager:?}"
            );
            let config = layout.config.as_deref().unwrap().to_string_lossy();
            assert!(unit.contains(&config.replace('\\', "/")), "{manager:?}");
            if let Some(account) = &layout.account {
                assert!(unit.contains(account.as_str()), "{manager:?}");
            }
        }
    }
}
