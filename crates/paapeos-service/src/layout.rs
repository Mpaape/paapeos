//! What a service is ([`Description`]), the system it goes on ([`System`]),
//! and where its files go there ([`Layout`]).

use std::path::{Path, PathBuf};
use std::time::Duration;

/// An operating system the installer knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    /// Linux, any distribution.
    Linux,
    /// macOS.
    MacOs,
    /// Windows.
    Windows,
}

impl Os {
    /// The system this program was built for, if the installer knows it.
    #[must_use]
    pub fn current() -> Option<Os> {
        if cfg!(target_os = "linux") {
            Some(Os::Linux)
        } else if cfg!(target_os = "macos") {
            Some(Os::MacOs)
        } else if cfg!(windows) {
            Some(Os::Windows)
        } else {
            None
        }
    }
}

/// The service manager that starts the service at boot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Manager {
    /// systemd (Linux).
    Systemd,
    /// `OpenRC` (Linux).
    OpenRc,
    /// launchd (macOS).
    Launchd,
    /// The service control manager (Windows).
    WindowsScm,
}

impl Manager {
    /// Its name, for messages.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Manager::Systemd => "systemd",
            Manager::OpenRc => "OpenRC",
            Manager::Launchd => "launchd",
            Manager::WindowsScm => "the Windows service control manager",
        }
    }
}

/// The system the service goes on: what [`crate::facts::system`] finds, or
/// what a test says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct System {
    /// The operating system.
    pub os: Os,
    /// The service manager that runs, if one the installer knows does.
    pub manager: Option<Manager>,
    /// Where the file system starts: `/` on Unix, a temporary directory in
    /// tests. Every Unix path of the layout is under it.
    pub root: PathBuf,
    /// `%ProgramFiles%` on Windows.
    pub program_files: PathBuf,
    /// `%ProgramData%` on Windows.
    pub program_data: PathBuf,
}

/// The configuration file a service is installed with.
#[derive(Clone, Copy, Debug)]
pub struct ConfigFile {
    /// The name of its directory: `/etc/<dir>` on Linux.
    pub dir: &'static str,
    /// Its text on first install, for a layout (the paths inside it differ
    /// per system). An existing file is never overwritten.
    pub contents: fn(&Layout) -> String,
}

/// A service, as the binary that installs itself describes it.
#[derive(Clone, Copy, Debug)]
pub struct Description {
    /// The service's name: the systemd unit, the `OpenRC` script, the launchd
    /// label, the Windows service, the account it runs as and its data
    /// directory.
    pub name: &'static str,
    /// One line about it, for the service manager.
    pub summary: &'static str,
    /// The file name of the binary, without `.exe`.
    pub program: &'static str,
    /// The systemd unit, as in `deploy/`.
    pub systemd_unit: &'static str,
    /// The `OpenRC` script, as in `deploy/`.
    pub openrc_script: &'static str,
    /// The launchd property list, as in `deploy/`.
    pub launchd_plist: &'static str,
    /// The systemd unit runs it as a dynamic user (`DynamicUser=yes`): no
    /// account is created there, and systemd makes its state directory.
    pub systemd_dynamic_user: bool,
    /// Its configuration file, if it has one.
    pub config: Option<ConfigFile>,
    /// A file in its data directory whose presence means it was set up
    /// (the agent's `state.toml`).
    pub marker: Option<&'static str>,
    /// How long it has to stop, at most, before it is killed.
    pub stop_timeout: Duration,
    /// The arguments it runs with as a Windows service; the program
    /// recognises from them that the service control manager started it.
    pub windows_args: fn(&Layout) -> Vec<String>,
    /// What a person runs to start it by hand where no service manager is
    /// known, for the refusal.
    pub by_hand: fn(&Layout) -> String,
}

/// Where a service's files are on one system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    /// The installed binary.
    pub binary: PathBuf,
    /// Its data directory, owned by its account (made by systemd for a
    /// dynamic user).
    pub data: PathBuf,
    /// Its configuration file, if it has one.
    pub config: Option<PathBuf>,
    /// Whether the configuration's directory is the default one, which the
    /// installer makes and removes; a directory given with `--config` is
    /// the operator's.
    pub config_dir_default: bool,
    /// The file of the unit (systemd), script (`OpenRC`) or property list
    /// (launchd); none on Windows.
    pub unit: Option<PathBuf>,
    /// The account it runs as; `None` for a systemd dynamic user.
    pub account: Option<String>,
    /// The other paths a systemd dynamic user's state has
    /// (`/var/lib/private/<name>`), removed on purge.
    pub extra_state: Vec<PathBuf>,
}

impl Layout {
    /// The layout of `description` on `system`, with the configuration at
    /// `config` when given (else the default of the system).
    #[must_use]
    pub fn new(description: &Description, system: &System, config: Option<&Path>) -> Layout {
        let name = description.name;
        let program = description.program;
        let root = &system.root;
        let at = |path: &str| root.join(path.trim_start_matches('/'));
        match system.os {
            Os::Linux => {
                let dynamic =
                    description.systemd_dynamic_user && system.manager == Some(Manager::Systemd);
                Layout {
                    binary: at(&format!("/usr/local/bin/{program}")),
                    data: at(&format!("/var/lib/{name}")),
                    config: description.config.map(|file| {
                        config.map_or_else(
                            || at(&format!("/etc/{}/config.toml", file.dir)),
                            Path::to_path_buf,
                        )
                    }),
                    config_dir_default: config.is_none(),
                    unit: match system.manager {
                        Some(Manager::OpenRc) => Some(at(&format!("/etc/init.d/{name}"))),
                        _ => Some(at(&format!("/etc/systemd/system/{name}.service"))),
                    },
                    account: (!dynamic).then(|| name.to_string()),
                    extra_state: if dynamic {
                        vec![at(&format!("/var/lib/private/{name}"))]
                    } else {
                        Vec::new()
                    },
                }
            }
            Os::MacOs => {
                let base = at(&format!("/Library/Application Support/{name}"));
                let has_config = description.config.is_some();
                Layout {
                    binary: at(&format!("/usr/local/bin/{program}")),
                    // With a configuration, the base directory holds it
                    // (owned by root) and the account's data is below.
                    data: if has_config {
                        base.join("data")
                    } else {
                        base.clone()
                    },
                    config: description.config.map(|_| {
                        config.map_or_else(|| base.join("config.toml"), Path::to_path_buf)
                    }),
                    config_dir_default: config.is_none(),
                    unit: Some(at(&format!("/Library/LaunchDaemons/{name}.plist"))),
                    account: Some(format!("_{name}")),
                    extra_state: Vec::new(),
                }
            }
            Os::Windows => {
                let data = system.program_data.join(name);
                Layout {
                    binary: system
                        .program_files
                        .join("paapeOS")
                        .join(format!("{program}.exe")),
                    config: description.config.map(|_| {
                        config.map_or_else(|| data.join("config.toml"), Path::to_path_buf)
                    }),
                    data,
                    config_dir_default: config.is_none(),
                    unit: None,
                    account: Some(format!("NT SERVICE\\{name}")),
                    extra_state: Vec::new(),
                }
            }
        }
    }

    /// The directory of the configuration file.
    #[must_use]
    pub fn config_dir(&self) -> Option<&Path> {
        self.config.as_deref().and_then(Path::parent)
    }

    /// The text of a unit from `deploy/`, with this layout's paths in place
    /// of the defaults it names (`default`, the layout of the same system
    /// with nothing changed and the root at `/`).
    #[must_use]
    pub fn fill(&self, template: &str, default: &Layout) -> String {
        let mut text = template.to_string();
        let mut swap = |from: &Path, to: &Path| {
            let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
            if from != to {
                text = text.replace(from.as_ref(), to.as_ref());
            }
        };
        if let (Some(from), Some(to)) = (&default.config, &self.config) {
            swap(from, to);
        }
        swap(&default.data, &self.data);
        swap(&default.binary, &self.binary);
        text
    }
}
