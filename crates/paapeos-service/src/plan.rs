//! The plan: the typed steps that install or remove a service, computed
//! from its [`Description`], the [`System`], its [`Layout`] and the
//! [`Facts`]. No I/O happens here; [`crate::exec`] runs a plan.

use crate::facts::{AccountTool, Facts};
use crate::layout::{with_upgrade_args, Description, HelperLayout, Layout, Manager, Os, System};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Who owns a file or directory the installer makes (Unix; Windows uses the
/// directory's access list).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    /// `root`, group `root` (or `wheel`).
    Root,
    /// `root`, with the account's group (to let the account read).
    RootGroup(String),
    /// The account and its group.
    Account(String),
}

/// One step of a plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Runs a program of the system (never through a shell).
    Command {
        /// The program and its arguments.
        argv: Vec<String>,
        /// What undoes it, if anything.
        undo: Option<Vec<String>>,
        /// A failure is said and the plan goes on (stopping something that
        /// may not run, say).
        may_fail: bool,
    },
    /// Makes a directory, or, when it exists, checks it is a real directory
    /// and gives it this owner and mode.
    Directory {
        /// The directory.
        path: PathBuf,
        /// Its mode (Unix).
        mode: u32,
        /// Its owner (Unix).
        owner: Owner,
    },
    /// Copies the running program to its place: written beside it, then
    /// renamed over it, so the old one is whole until the new one is.
    Binary {
        /// The program that runs now.
        from: PathBuf,
        /// Where it goes.
        to: PathBuf,
    },
    /// Writes a file: beside it, then renamed over it.
    File {
        /// The file.
        path: PathBuf,
        /// Its text.
        contents: String,
        /// Its mode (Unix).
        mode: u32,
        /// Its owner (Unix).
        owner: Owner,
    },
    /// Removes a file: it is moved aside, and deleted once the plan is done.
    Remove {
        /// The file.
        path: PathBuf,
    },
    /// Removes a directory if it is empty.
    RemoveEmptyDir {
        /// The directory.
        path: PathBuf,
    },
    /// Removes a directory and everything in it, for good (`--purge`).
    Purge {
        /// The directory.
        path: PathBuf,
    },
    /// Runs the installed program once to set the service up (the agent
    /// joins the pool), as the service's account on Unix.
    Setup {
        /// The program and its arguments.
        argv: Vec<String>,
        /// The account it runs as; `None` runs it as the installer.
        account: Option<String>,
        /// The variable that hands it the secret; the value is never in the
        /// plan, an argument or a file.
        secret_env: &'static str,
        /// Its working directory.
        cwd: PathBuf,
    },
    /// Registers a Windows service, or updates it when it exists.
    WindowsService {
        /// Its name.
        name: String,
        /// The name shown.
        display: String,
        /// Its program.
        binary: PathBuf,
        /// Its arguments.
        args: Vec<String>,
        /// The account it runs as (`NT SERVICE\<name>`).
        account: String,
        /// It exists already: updated, not created, and not deleted on undo.
        exists: bool,
    },
    /// Runs a probe until it fails, at most for `timeout` (an old job that
    /// is still stopping).
    WaitUntilFails {
        /// The probe.
        argv: Vec<String>,
        /// How long to wait at most.
        timeout: Duration,
    },
    /// Starts a Windows service.
    StartWindowsService {
        /// Its name.
        name: String,
    },
    /// Stops a Windows service and waits for it.
    StopWindowsService {
        /// Its name.
        name: String,
        /// How long it may take.
        timeout: Duration,
    },
    /// Removes a Windows service.
    DeleteWindowsService {
        /// Its name.
        name: String,
    },
}

/// A plan: the steps, in order, and what the person should know.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// The steps.
    pub steps: Vec<Step>,
    /// Commands run after an undo, once the files are back (a service
    /// manager reloads its units, a service the run replaced starts again).
    pub after_undo: Vec<Vec<String>>,
    /// Lines for the person: what is kept, what to do next.
    pub notes: Vec<String>,
}

/// Why the installer refuses before changing anything.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// Not root or administrator.
    #[error("{0}")]
    NotAdmin(String),
    /// No service manager the installer knows runs here.
    #[error("{0}")]
    NoManager(String),
    /// A package of the system already installs the service.
    #[error("{0}")]
    PackageOwns(String),
    /// A directory on the way is writable by someone other than root.
    #[error("{0}")]
    UnsafeDirectory(String),
    /// The system has no tool the installer knows to create an account.
    #[error("{0}")]
    NoAccountTool(String),
    /// What the program asked for cannot be done (its own reason).
    #[error("{0}")]
    Other(String),
}

/// The refusal when not root or administrator, in one sentence.
#[must_use]
pub fn not_admin(command: &str, os: Os) -> Refusal {
    Refusal::NotAdmin(match os {
        Os::Windows => format!(
            "`{command}` must run as an administrator (an elevated PowerShell); nothing was changed"
        ),
        _ => format!("`{command}` must run as root (sudo {command}); nothing was changed"),
    })
}

/// What the program runs once while it is installed (the agent's join).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    /// Its arguments, after the program.
    pub args: Vec<String>,
    /// The variable that hands it the secret.
    pub secret_env: &'static str,
}

/// Whether the installed service may upgrade itself
/// ([`crate::layout::UpgradeUnits`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Upgrades {
    /// As it was; no on a first install.
    #[default]
    Keep,
    /// No: the units are removed if they are there.
    Off,
    /// Yes, with these arguments after the helper's `upgrade`. They go into
    /// a unit as they are: words without spaces or quotes.
    On(Vec<String>),
}

/// The plan that installs `description`, or upgrades it when it is there.
/// `updates` says whether it may ask for the system's security updates
/// ([`crate::layout::UpdateUnits`]); `None` leaves that as it was.
///
/// # Errors
///
/// A [`Refusal`] when it cannot be done here; nothing was changed then.
pub fn install(
    description: &Description,
    system: &System,
    layout: &Layout,
    facts: &Facts,
    setup: Option<&Setup>,
    upgrades: &Upgrades,
    updates: Option<bool>,
) -> Result<Plan, Refusal> {
    let on = matches!(upgrades, Upgrades::On(_));
    if let Some(unit) = facts
        .vendor_unit
        .as_ref()
        .filter(|_| on && !facts.unit_exists)
    {
        return Err(Refusal::PackageOwns(format!(
            "a package of this system installed {} ({}): its upgrades come from the package's \
             repository, with the system's package manager, not from --upgrades; nothing was \
             changed",
            description.name,
            unit.display()
        )));
    }
    let manager = check(description, system, layout, facts, true)?;
    if on && layout.upgrade.is_none() {
        return Err(Refusal::Other(format!(
            "--upgrades works only with systemd on Linux in this version, and this system starts \
             {} with {}; nothing was changed. Leave --upgrades out, and upgrade by running \
             install with the new program",
            description.name,
            manager.name()
        )));
    }
    if updates == Some(true) && layout.updates.is_none() {
        return Err(Refusal::Other(format!(
            "--security-updates works only with systemd on Linux in this version, and this system \
             starts {} with {}; nothing was changed. Leave --security-updates out: the updates \
             that wait are still reported",
            description.name,
            manager.name()
        )));
    }
    let mut plan = Plan::default();
    let name = description.name;
    let upgrade = facts.unit_exists;
    if manager == Manager::WindowsScm && facts.running {
        // A running program cannot be replaced on Windows.
        plan.steps.push(Step::StopWindowsService {
            name: name.into(),
            timeout: description.stop_timeout,
        });
    }
    if let Some(account) = layout.account.as_ref().filter(|_| system.os != Os::Windows) {
        if !facts.account_exists {
            create_account(&mut plan, facts, account, &layout.data)?;
        }
    }
    let config_owner = || match &layout.account {
        Some(account) if system.os != Os::Windows => (0o640, Owner::RootGroup(account.clone())),
        _ => (0o644, Owner::Root),
    };
    // The data directory: made by systemd for a dynamic user; on Windows
    // once the service exists, since its access list names the service.
    let unix_data = layout.account.is_some() && system.os != Os::Windows;
    if system.os == Os::MacOs && layout.config.is_some() && layout.config_dir_default {
        if let Some(dir) = layout.config_dir() {
            plan.steps.push(Step::Directory {
                path: dir.to_path_buf(),
                mode: 0o750,
                owner: config_owner().1,
            });
        }
    }
    if unix_data {
        plan.steps.push(Step::Directory {
            path: layout.data.clone(),
            mode: 0o700,
            owner: Owner::Account(layout.account.clone().unwrap_or_default()),
        });
    }
    if system.os != Os::Windows {
        write_config(&mut plan, description, layout, facts, config_owner())?;
    }
    if facts.current_exe == facts.installed_exe {
        plan.notes.push(format!(
            "{} is the program that runs now: it stays as it is",
            layout.binary.display()
        ));
    } else {
        if let (Os::Windows, Some(dir)) = (system.os, layout.binary.parent()) {
            plan.steps.push(Step::Directory {
                path: dir.to_path_buf(),
                mode: 0o755,
                owner: Owner::Root,
            });
        }
        plan.steps.push(Step::Binary {
            from: facts.current_exe.clone(),
            to: layout.binary.clone(),
        });
    }
    if manager == Manager::WindowsScm {
        let account = layout.account.clone().unwrap_or_default();
        plan.steps.push(Step::WindowsService {
            name: name.into(),
            display: description.summary.into(),
            binary: layout.binary.clone(),
            args: (description.windows_args)(layout),
            account: account.clone(),
            exists: upgrade,
        });
        plan.steps.push(Step::Directory {
            path: layout.data.clone(),
            mode: 0o700,
            owner: Owner::Root,
        });
        if upgrade {
            let dir = layout.data.to_string_lossy().into_owned();
            // An administrator may have narrowed the old directory, but a
            // pre-existing owner or explicit entries on the directory may
            // still be hostile. Take the directory itself, reset it, then
            // apply our access list. Files already inside keep the access
            // they inherited when the service made them; a fresh install
            // above refuses a directory it did not make, so unowned files
            // are never adopted.
            plan.steps.push(Step::Command {
                argv: vec!["takeown".into(), "/F".into(), dir.clone(), "/A".into()],
                undo: None,
                may_fail: false,
            });
            plan.steps.push(Step::Command {
                argv: vec!["icacls".into(), dir, "/reset".into(), "/C".into()],
                undo: None,
                may_fail: false,
            });
        }
        plan.steps.push(Step::Command {
            argv: windows_acl(&layout.data, &account),
            undo: None,
            may_fail: false,
        });
        write_config(&mut plan, description, layout, facts, (0o600, Owner::Root))?;
    }
    if let Some(setup) = setup {
        let mut argv = vec![layout.binary.to_string_lossy().into_owned()];
        argv.extend(setup.args.iter().cloned());
        plan.steps.push(Step::Setup {
            argv,
            account: layout.account.clone().filter(|_| system.os != Os::Windows),
            secret_env: setup.secret_env,
            cwd: layout.data.clone(),
        });
    }
    let default = Layout::new(
        description,
        &System {
            root: PathBuf::from("/"),
            ..system.clone()
        },
        None,
    );
    let unit = |template: &str| layout.fill(template, &default);
    match manager {
        Manager::Systemd => {
            push_unit(&mut plan, layout, unit(description.systemd_unit), 0o644);
            if *upgrades == Upgrades::Off {
                remove_helper(&mut plan, layout.upgrade.as_ref(), facts.upgrade_exists);
            }
            if updates == Some(false) {
                remove_helper(&mut plan, layout.updates.as_ref(), facts.updates_exists);
            }
            // The path units to watch with, and whether they are there.
            let mut watch = Vec::new();
            if let (Upgrades::On(args), Some(units), Some(paths)) =
                (upgrades, description.upgrade, &layout.upgrade)
            {
                let service = with_upgrade_args(&unit(units.service), args);
                write_helper(&mut plan, paths, unit(units.path), service);
                watch.push((unit_name(&paths.path), facts.upgrade_exists));
            }
            if let (Some(true), Some(units), Some(paths)) =
                (updates, description.updates, &layout.updates)
            {
                write_helper(&mut plan, paths, unit(units.path), unit(units.service));
                watch.push((unit_name(&paths.path), facts.updates_exists));
            }
            plan.steps
                .push(command(&["systemctl", "daemon-reload"], None));
            plan.after_undo.push(argv(&["systemctl", "daemon-reload"]));
            for (path, there) in watch {
                // Never the one-shot itself: it may be what runs this.
                for (verb, back) in [("enable", "disable"), ("restart", "stop")] {
                    plan.steps.push(command(
                        &["systemctl", verb, &path],
                        (!there).then(|| argv(&["systemctl", back, &path])),
                    ));
                }
            }
            let fresh = |args: &[&str]| (!upgrade).then(|| argv(args));
            plan.steps.push(command(
                &["systemctl", "enable", name],
                fresh(&["systemctl", "disable", name]),
            ));
            plan.steps.push(command(
                &["systemctl", "restart", name],
                fresh(&["systemctl", "stop", name]),
            ));
            if upgrade {
                plan.after_undo.push(argv(&["systemctl", "restart", name]));
            }
        }
        Manager::OpenRc => {
            push_unit(&mut plan, layout, unit(description.openrc_script), 0o755);
            let fresh = |args: &[&str]| (!upgrade).then(|| argv(args));
            plan.steps.push(command(
                &["rc-update", "add", name, "default"],
                fresh(&["rc-update", "del", name, "default"]),
            ));
            plan.steps.push(command(
                &["rc-service", name, "restart"],
                fresh(&["rc-service", name, "stop"]),
            ));
            if upgrade {
                plan.after_undo.push(argv(&["rc-service", name, "restart"]));
            }
        }
        Manager::Launchd => {
            let target = format!("system/{name}");
            if upgrade {
                plan.steps.push(Step::Command {
                    argv: argv(&["launchctl", "bootout", &target]),
                    undo: None,
                    may_fail: true,
                });
                // launchd refuses to load a label whose old job still exits.
                plan.steps.push(Step::WaitUntilFails {
                    argv: argv(&["launchctl", "print", &target]),
                    timeout: description.stop_timeout,
                });
            }
            push_unit(&mut plan, layout, unit(description.launchd_plist), 0o644);
            let plist = layout
                .unit
                .as_deref()
                .unwrap_or(Path::new(""))
                .to_string_lossy()
                .into_owned();
            plan.steps
                .push(command(&["launchctl", "enable", &target], None));
            plan.steps.push(command(
                &["launchctl", "bootstrap", "system", &plist],
                Some(argv(&["launchctl", "bootout", &target])),
            ));
            if upgrade {
                plan.after_undo
                    .push(argv(&["launchctl", "bootstrap", "system", &plist]));
            }
        }
        Manager::WindowsScm => {
            plan.steps
                .push(Step::StartWindowsService { name: name.into() });
            if facts.running {
                plan.after_undo.push(argv(&["sc.exe", "start", name]));
            }
        }
    }
    if let (Some(config), true) = (&layout.config, facts.config_exists) {
        plan.notes.push(format!(
            "the configuration {} is kept as it is",
            config.display()
        ));
    }
    Ok(plan)
}

/// The plan that removes `description`: the service and its binary; with
/// `purge`, also its configuration, its data and its account.
///
/// # Errors
///
/// A [`Refusal`] when it cannot be done here; nothing was changed then.
pub fn uninstall(
    description: &Description,
    system: &System,
    layout: &Layout,
    facts: &Facts,
    purge: bool,
) -> Result<Plan, Refusal> {
    let manager = check(description, system, layout, facts, false)?;
    let mut plan = Plan::default();
    let name = description.name;
    let unit_file = layout.unit.clone();
    match manager {
        Manager::Systemd if facts.unit_exists => {
            plan.steps.push(Step::Command {
                argv: argv(&["systemctl", "disable", "--now", name]),
                undo: Some(argv(&["systemctl", "enable", "--now", name])),
                may_fail: true,
            });
            remove_helper(&mut plan, layout.upgrade.as_ref(), facts.upgrade_exists);
            remove_helper(&mut plan, layout.updates.as_ref(), facts.updates_exists);
            plan.steps
                .extend(unit_file.map(|path| Step::Remove { path }));
            plan.steps
                .push(command(&["systemctl", "daemon-reload"], None));
            plan.after_undo.push(argv(&["systemctl", "daemon-reload"]));
        }
        Manager::OpenRc if facts.unit_exists => {
            plan.steps.push(Step::Command {
                argv: argv(&["rc-service", name, "stop"]),
                undo: Some(argv(&["rc-service", name, "start"])),
                may_fail: true,
            });
            plan.steps.push(Step::Command {
                argv: argv(&["rc-update", "del", name, "default"]),
                undo: Some(argv(&["rc-update", "add", name, "default"])),
                may_fail: true,
            });
            plan.steps
                .extend(unit_file.map(|path| Step::Remove { path }));
        }
        Manager::Launchd if facts.unit_exists => {
            let plist = unit_file.clone().unwrap_or_default();
            plan.steps.push(Step::Command {
                argv: argv(&["launchctl", "bootout", &format!("system/{name}")]),
                undo: Some(argv(&[
                    "launchctl",
                    "bootstrap",
                    "system",
                    &plist.to_string_lossy(),
                ])),
                may_fail: true,
            });
            plan.steps.push(Step::Remove { path: plist });
        }
        Manager::WindowsScm if facts.unit_exists => {
            if facts.running {
                plan.steps.push(Step::StopWindowsService {
                    name: name.into(),
                    timeout: description.stop_timeout,
                });
            }
            plan.steps
                .push(Step::DeleteWindowsService { name: name.into() });
        }
        _ => plan
            .notes
            .push(format!("the service {name} is not installed")),
    }
    if facts.binary_exists {
        if system.os == Os::Windows && facts.current_exe == facts.installed_exe {
            plan.notes.push(format!(
                "{} is the program that runs now: Windows keeps it; delete it once this ends",
                layout.binary.display()
            ));
        } else {
            plan.steps.push(Step::Remove {
                path: layout.binary.clone(),
            });
            if system.os == Os::Windows {
                if let Some(dir) = layout.binary.parent() {
                    plan.steps.push(Step::RemoveEmptyDir {
                        path: dir.to_path_buf(),
                    });
                }
            }
        }
    }
    if !purge {
        let mut kept = Vec::new();
        if let Some(config) = layout.config.as_ref().filter(|_| facts.config_exists) {
            kept.push(config.display().to_string());
        }
        if facts.data_exists {
            kept.push(layout.data.display().to_string());
        }
        if !kept.is_empty() {
            plan.notes.push(format!(
                "kept {} (remove them with --purge)",
                kept.join(" and ")
            ));
        }
        return Ok(plan);
    }
    // --purge: this service's configuration, data and account, nothing else.
    if let Some(config) = &layout.config {
        match layout.config_dir().filter(|_| layout.config_dir_default) {
            Some(dir) if dir != layout.data => {
                plan.steps.push(Step::Purge {
                    path: dir.to_path_buf(),
                });
            }
            _ if facts.config_exists => plan.steps.push(Step::Remove {
                path: config.clone(),
            }),
            _ => {}
        }
    }
    let helpers = [&layout.upgrade, &layout.updates].into_iter().flatten();
    for path in std::iter::once(&layout.data)
        .chain(&layout.extra_state)
        .chain(helpers.map(|units| &units.state))
    {
        let inside_config = layout.config_dir_default
            && layout
                .config_dir()
                .is_some_and(|dir| dir != path && path.starts_with(dir));
        if !inside_config {
            plan.steps.push(Step::Purge { path: path.clone() });
        }
    }
    if let (Some(account), true) = (&layout.account, facts.account_exists) {
        if system.os != Os::Windows {
            remove_account(&mut plan, system.os, facts, account);
        }
    }
    Ok(plan)
}

/// The checks both plans make: the service manager, a package that owns
/// the service, the directories on the way.
fn check(
    description: &Description,
    system: &System,
    layout: &Layout,
    facts: &Facts,
    installing: bool,
) -> Result<Manager, Refusal> {
    let name = description.name;
    let Some(manager) = system.manager else {
        return Err(Refusal::NoManager(format!(
            "no service manager this installer knows runs here (systemd or OpenRC); nothing was \
             changed. By hand: copy this program to {}, create an account without privileges \
             that owns {}, and have this system start, as that account, at boot: {}",
            layout.binary.display(),
            layout.data.display(),
            (description.by_hand)(layout)
        )));
    };
    if let Some(unit) = facts.vendor_unit.as_ref().filter(|_| !facts.unit_exists) {
        let what = if installing {
            format!(
                "use that service (systemctl enable --now {name}) instead of installing it twice"
            )
        } else {
            "remove that package instead".to_string()
        };
        return Err(Refusal::PackageOwns(format!(
            "a package of this system already installs the service {name} ({}): {what}; nothing \
             was changed",
            unit.display()
        )));
    }
    if installing {
        if system.os == Os::Windows && !facts.unit_exists && facts.data_exists {
            return Err(Refusal::UnsafeDirectory(format!(
                "the data directory {} already exists and was not made by this installer; nothing \
                 was changed. Remove it deliberately, then run install again",
                layout.data.display()
            )));
        }
        let unsafe_dirs: Vec<String> = facts
            .ancestors
            .iter()
            .filter(|dir| !trusted(system.os, facts, dir))
            .map(|dir| dir.path.display().to_string())
            .collect();
        if !unsafe_dirs.is_empty() {
            return Err(Refusal::UnsafeDirectory(format!(
                "{} can be written by users other than root, so a file installed there could be \
                 swapped; nothing was changed. Make it owned by root and not writable by others",
                unsafe_dirs.join(", ")
            )));
        }
    }
    Ok(manager)
}

/// A directory root may write in: owned by root (or by the person who ran
/// `sudo`), not writable by others, and writable by its group only when
/// that group is root's (or macOS's administrators).
fn trusted(os: Os, facts: &Facts, dir: &crate::facts::DirFacts) -> bool {
    let owner = dir.uid == 0 || Some(dir.uid) == facts.invoking_uid;
    let others = dir.mode & 0o002 != 0;
    let admin_group = dir.gid == 0 || (os == Os::MacOs && dir.gid == 80);
    let group = dir.mode & 0o020 != 0 && !admin_group;
    owner && !others && !group
}

fn argv(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_string()).collect()
}

fn command(args: &[&str], undo: Option<Vec<String>>) -> Step {
    Step::Command {
        argv: argv(args),
        undo,
        may_fail: false,
    }
}

fn push_unit(plan: &mut Plan, layout: &Layout, contents: String, mode: u32) {
    if let Some(path) = &layout.unit {
        plan.steps.push(Step::File {
            path: path.clone(),
            contents,
            mode,
            owner: Owner::Root,
        });
    }
}

/// The name systemd knows the unit file at `path` by.
fn unit_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

/// Writes the two units of a helper of root; the reload that follows is the
/// caller's.
fn write_helper(plan: &mut Plan, paths: &HelperLayout, path: String, service: String) {
    for (file, contents) in [(&paths.path, path), (&paths.service, service)] {
        plan.steps.push(Step::File {
            path: file.clone(),
            contents,
            mode: 0o644,
            owner: Owner::Root,
        });
    }
}

/// Stops watching for a helper's requests and removes both units, if they
/// are there; the reload that follows is the caller's.
fn remove_helper(plan: &mut Plan, paths: Option<&HelperLayout>, exists: bool) {
    let Some(paths) = paths.filter(|_| exists) else {
        return;
    };
    let unit = unit_name(&paths.path);
    plan.steps.push(Step::Command {
        argv: argv(&["systemctl", "disable", "--now", &unit]),
        undo: Some(argv(&["systemctl", "enable", "--now", &unit])),
        may_fail: true,
    });
    for path in [&paths.path, &paths.service] {
        plan.steps.push(Step::Remove { path: path.clone() });
    }
}

fn write_config(
    plan: &mut Plan,
    description: &Description,
    layout: &Layout,
    facts: &Facts,
    (mode, owner): (u32, Owner),
) -> Result<(), Refusal> {
    let (Some(file), Some(path)) = (description.config, &layout.config) else {
        return Ok(());
    };
    if facts.config_exists {
        return Ok(());
    }
    let Some(dir) = layout.config_dir() else {
        return Err(Refusal::Other(format!(
            "{} is not a file in a directory",
            path.display()
        )));
    };
    let already = plan
        .steps
        .iter()
        .any(|step| matches!(step, Step::Directory { path, .. } if path == dir));
    if !already && dir != layout.data && layout.config_dir_default {
        plan.steps.push(Step::Directory {
            path: dir.to_path_buf(),
            mode: if mode == 0o640 { 0o750 } else { 0o755 },
            owner: owner.clone(),
        });
    }
    plan.steps.push(Step::File {
        path: path.clone(),
        contents: (file.contents)(layout),
        mode,
        owner,
    });
    Ok(())
}

/// `icacls`: only the service's account, the system and the
/// administrators may enter the directory, and what is made in it inherits
/// that.
fn windows_acl(dir: &Path, account: &str) -> Vec<String> {
    vec![
        "icacls".into(),
        dir.to_string_lossy().into_owned(),
        "/inheritance:r".into(),
        "/grant:r".into(),
        "*S-1-5-18:(OI)(CI)F".into(),
        "*S-1-5-32-544:(OI)(CI)F".into(),
        format!("{account}:(OI)(CI)F"),
    ]
}

/// The first id from 200 to 399 that is neither a user's nor a group's:
/// macOS keeps those below 500 for role accounts, which are hidden.
fn free_id(taken: &[u32]) -> Option<u32> {
    (200..400).find(|id| !taken.contains(id))
}

fn create_account(
    plan: &mut Plan,
    facts: &Facts,
    account: &str,
    home: &Path,
) -> Result<(), Refusal> {
    let home = home.to_string_lossy();
    let shell = facts.nologin.to_string_lossy();
    let Some(tool) = facts.account_tool else {
        return Err(Refusal::NoAccountTool(format!(
            "this system has neither useradd nor adduser to create the account {account}; \
             create it (a system account with no login, home {home}) and run this again; \
             nothing was changed"
        )));
    };
    let user_undo = |args: &[&str]| Some(argv(args));
    match tool {
        AccountTool::Useradd => plan.steps.push(command(
            &[
                "useradd",
                "--system",
                "--user-group",
                "--home-dir",
                &home,
                "--no-create-home",
                "--shell",
                &shell,
                account,
            ],
            user_undo(&["userdel", account]),
        )),
        AccountTool::BusyboxAdduser => {
            plan.steps.push(command(
                &["addgroup", "-S", account],
                user_undo(&["delgroup", account]),
            ));
            plan.steps.push(command(
                &[
                    "adduser", "-S", "-D", "-H", "-h", &home, "-s", &shell, "-G", account, account,
                ],
                user_undo(&["deluser", account]),
            ));
        }
        AccountTool::Adduser => plan.steps.push(command(
            &[
                "adduser",
                "--system",
                "--group",
                "--home",
                &home,
                "--no-create-home",
                "--shell",
                &shell,
                account,
            ],
            user_undo(&["deluser", "--system", account]),
        )),
        AccountTool::Dscl => {
            let Some(id) = free_id(&facts.taken_ids) else {
                return Err(Refusal::NoAccountTool(format!(
                    "no free id from 200 to 399 for the hidden account {account}; nothing was \
                     changed"
                )));
            };
            let id = id.to_string();
            let group = format!("/Groups/{account}");
            let user = format!("/Users/{account}");
            plan.steps.push(command(
                &["dscl", ".", "-create", &group],
                user_undo(&["dscl", ".", "-delete", &group]),
            ));
            for (key, value) in [("PrimaryGroupID", id.as_str()), ("Password", "*")] {
                plan.steps
                    .push(command(&["dscl", ".", "-create", &group, key, value], None));
            }
            plan.steps.push(command(
                &["dscl", ".", "-create", &user],
                user_undo(&["dscl", ".", "-delete", &user]),
            ));
            for (key, value) in [
                ("UniqueID", id.as_str()),
                ("PrimaryGroupID", id.as_str()),
                ("UserShell", &shell),
                ("NFSHomeDirectory", &home),
                ("RealName", account),
                // No password can sign in, and the account is not listed.
                ("Password", "*"),
                ("IsHidden", "1"),
            ] {
                plan.steps
                    .push(command(&["dscl", ".", "-create", &user, key, value], None));
            }
        }
    }
    Ok(())
}

fn remove_account(plan: &mut Plan, os: Os, facts: &Facts, account: &str) {
    let mut push = |args: &[&str]| {
        plan.steps.push(Step::Command {
            argv: argv(args),
            undo: None,
            may_fail: true,
        });
    };
    match (os, facts.account_tool) {
        (Os::MacOs, _) => {
            push(&["dscl", ".", "-delete", &format!("/Users/{account}")]);
            push(&["dscl", ".", "-delete", &format!("/Groups/{account}")]);
        }
        (_, Some(AccountTool::BusyboxAdduser)) => {
            push(&["deluser", account]);
            push(&["delgroup", account]);
        }
        (_, Some(AccountTool::Adduser)) => {
            push(&["deluser", "--system", account]);
            push(&["delgroup", "--system", "--only-if-empty", account]);
        }
        _ => {
            push(&["userdel", account]);
            push(&["groupdel", account]);
        }
    }
}

impl fmt::Display for Owner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Owner::Root => f.write_str("root"),
            Owner::RootGroup(group) => write!(f, "root, group {group}"),
            Owner::Account(account) => f.write_str(account),
        }
    }
}

/// An argument as a person would type it: quoted when it has a space.
fn shown(arg: &str) -> String {
    if arg.is_empty() || arg.contains(char::is_whitespace) {
        format!("\"{arg}\"")
    } else {
        arg.to_string()
    }
}

fn line(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| shown(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Step::Command { argv, .. } => write!(f, "run: {}", line(argv)),
            Step::Directory { path, mode, owner } => {
                write!(f, "directory {} ({mode:04o}, {owner})", path.display())
            }
            Step::Binary { from, to } => {
                write!(f, "copy {} to {}", from.display(), to.display())
            }
            Step::File {
                path, mode, owner, ..
            } => write!(f, "write {} ({mode:04o}, {owner})", path.display()),
            Step::Remove { path } => write!(f, "remove {}", path.display()),
            Step::RemoveEmptyDir { path } => {
                write!(f, "remove {} if it is empty", path.display())
            }
            Step::Purge { path } => {
                write!(f, "delete {} and everything in it", path.display())
            }
            Step::Setup {
                argv,
                account,
                secret_env,
                ..
            } => {
                let who = account
                    .as_deref()
                    .map_or_else(String::new, |account| format!(" as {account}"));
                write!(
                    f,
                    "run{who}: {} (with {secret_env} from this run, not shown)",
                    line(argv)
                )
            }
            Step::WindowsService {
                name,
                binary,
                args,
                account,
                exists,
                ..
            } => {
                let verb = if *exists { "update" } else { "register" };
                let mut command = vec![binary.to_string_lossy().into_owned()];
                command.extend(args.iter().cloned());
                write!(
                    f,
                    "{verb} the service {name}: {}, as {account}, started at boot",
                    line(&command)
                )
            }
            Step::WaitUntilFails { argv, timeout } => write!(
                f,
                "wait until `{}` finds nothing (at most {}s)",
                line(argv),
                timeout.as_secs()
            ),
            Step::StartWindowsService { name } => write!(f, "start the service {name}"),
            Step::StopWindowsService { name, timeout } => {
                write!(f, "stop the service {name} (it has {}s)", timeout.as_secs())
            }
            Step::DeleteWindowsService { name } => write!(f, "remove the service {name}"),
        }
    }
}

impl fmt::Display for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (number, step) in self.steps.iter().enumerate() {
            writeln!(f, "{:>3}. {step}", number + 1)?;
        }
        for note in &self.notes {
            writeln!(f, "note: {note}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
