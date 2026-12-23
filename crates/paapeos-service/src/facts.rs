//! What the installer learns about the system before it plans: read only,
//! nothing is changed. The plan itself ([`crate::plan`]) does no I/O, so
//! tests give it facts of any system.

use crate::layout::{Description, HelperLayout, Layout, Manager, Os, System};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// How an account is created on this system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountTool {
    /// `useradd` (shadow, most Linux systems).
    Useradd,
    /// The `adduser` of `BusyBox` (`addgroup -S`, `adduser -S`).
    BusyboxAdduser,
    /// The `adduser` script of some distributions (`--system --group`).
    Adduser,
    /// macOS directory services (`dscl`).
    Dscl,
}

/// The owner and mode of an existing directory above a path the installer
/// writes (Unix).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirFacts {
    /// The directory.
    pub path: PathBuf,
    /// Its owner.
    pub uid: u32,
    /// Its group.
    pub gid: u32,
    /// Its permission bits.
    pub mode: u32,
}

/// What the installer knows about the system and the service on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// It runs as root (Unix) or as an administrator (Windows).
    pub admin: bool,
    /// The program that runs now, copied to the layout's binary.
    pub current_exe: PathBuf,
    /// Where the layout's binary really is, links in its directory followed
    /// (`/usr/local` may be one), or as the layout names it when there is no
    /// such directory: what [`current_exe`](Facts::current_exe) is when the
    /// installed program runs. The program itself is not followed when it is
    /// a link: that is not a program an installer put there.
    pub installed_exe: PathBuf,
    /// The account the service runs as exists.
    pub account_exists: bool,
    /// How to create an account, if the system has a way the installer knows.
    pub account_tool: Option<AccountTool>,
    /// The shell of an account nobody signs in as.
    pub nologin: PathBuf,
    /// User and group ids already taken (macOS), to choose a free one.
    pub taken_ids: Vec<u32>,
    /// The binary is already installed.
    pub binary_exists: bool,
    /// This installer's unit, script or property list is there, or the
    /// Windows service is registered.
    pub unit_exists: bool,
    /// One of the upgrade units is there ([`Layout::upgrade`]).
    pub upgrade_exists: bool,
    /// One of the units for security updates is there ([`Layout::updates`]).
    pub updates_exists: bool,
    /// The service runs now (Windows; elsewhere the service manager is told
    /// to restart, which starts it too).
    pub running: bool,
    /// A unit of the same name that a package of the system installed.
    pub vendor_unit: Option<PathBuf>,
    /// The data directory exists.
    pub data_exists: bool,
    /// The configuration file exists.
    pub config_exists: bool,
    /// The description's marker file exists (the agent joined).
    pub marker_exists: bool,
    /// The existing directories above the paths written (Unix).
    pub ancestors: Vec<DirFacts>,
    /// The user that asked for root through `sudo` (`SUDO_UID`), whose
    /// directories are as trusted as root's.
    pub invoking_uid: Option<u32>,
}

/// A path without Windows's verbatim prefix (`\\?\C:\...` is `C:\...`), so
/// it compares with the paths of a layout.
fn plain(path: PathBuf) -> PathBuf {
    let stripped = path
        .to_string_lossy()
        .strip_prefix(r"\\?\")
        .filter(|rest| !rest.starts_with("UNC\\"))
        .map(PathBuf::from);
    stripped.unwrap_or(path)
}

/// `binary` with the links in its directory followed; itself when that
/// cannot be done.
fn resolved(binary: &Path) -> PathBuf {
    let dir = binary.parent().and_then(|dir| dir.canonicalize().ok());
    match (dir, binary.file_name()) {
        (Some(dir), Some(name)) => plain(dir.join(name)),
        _ => binary.to_path_buf(),
    }
}

/// The system this program runs on: its kind and service manager.
///
/// # Errors
///
/// When the installer does not know this operating system.
pub fn system() -> Result<System, String> {
    let os = Os::current().ok_or("this operating system has no service installer")?;
    let manager = match os {
        Os::Linux => {
            if Path::new("/run/systemd/system").is_dir() {
                Some(Manager::Systemd)
            } else if Path::new("/run/openrc").is_dir() && find_tool("openrc-run").is_some() {
                Some(Manager::OpenRc)
            } else {
                None
            }
        }
        Os::MacOs => Some(Manager::Launchd),
        Os::Windows => Some(Manager::WindowsScm),
    };
    let env_dir = |name: &str, default: &str| {
        std::env::var_os(name).map_or_else(|| PathBuf::from(default), PathBuf::from)
    };
    Ok(System {
        os,
        manager,
        root: PathBuf::from("/"),
        program_files: env_dir("ProgramFiles", r"C:\Program Files"),
        program_data: env_dir("ProgramData", r"C:\ProgramData"),
    })
}

/// Looks for a system tool in the usual directories, then in `PATH`.
#[must_use]
pub fn find_tool(name: &str) -> Option<PathBuf> {
    let fixed = ["/usr/sbin", "/sbin", "/usr/bin", "/bin"].map(PathBuf::from);
    let path = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    fixed
        .into_iter()
        .chain(path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// Gathers the facts for `description` laid out as `layout` on `system`.
#[must_use]
pub fn gather(description: &Description, system: &System, layout: &Layout) -> Facts {
    let current_exe = std::env::current_exe()
        .and_then(|path| path.canonicalize())
        .map(plain)
        .unwrap_or_default();
    let marker_exists = description
        .marker
        .is_some_and(|marker| layout.data.join(marker).exists());
    let mut facts = Facts {
        admin: is_admin(),
        current_exe,
        installed_exe: resolved(&layout.binary),
        account_exists: false,
        account_tool: None,
        nologin: PathBuf::from("/usr/sbin/nologin"),
        taken_ids: Vec::new(),
        binary_exists: layout.binary.exists(),
        unit_exists: layout.unit.as_ref().is_some_and(|unit| unit.exists()),
        upgrade_exists: layout.upgrade.as_ref().is_some_and(HelperLayout::exists),
        updates_exists: layout.updates.as_ref().is_some_and(HelperLayout::exists),
        running: false,
        vendor_unit: None,
        data_exists: layout.data.exists(),
        config_exists: layout.config.as_ref().is_some_and(|config| config.exists()),
        marker_exists,
        ancestors: Vec::new(),
        invoking_uid: std::env::var("SUDO_UID")
            .ok()
            .and_then(|uid| uid.parse().ok()),
    };
    match system.os {
        Os::Linux | Os::MacOs => unix_facts(description, system, layout, &mut facts),
        Os::Windows => windows_facts(description, &mut facts),
    }
    facts
}

fn unix_facts(description: &Description, system: &System, layout: &Layout, facts: &mut Facts) {
    if let Some(account) = &layout.account {
        facts.account_exists = Command::new("id")
            .args(["-u", account])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
    }
    facts.nologin = [
        "/usr/sbin/nologin",
        "/sbin/nologin",
        "/usr/bin/false",
        "/bin/false",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|path| path.exists())
    .unwrap_or_else(|| PathBuf::from("/usr/bin/false"));
    match system.os {
        Os::MacOs => {
            facts.account_tool = find_tool("dscl").map(|_| AccountTool::Dscl);
            facts.taken_ids = taken_ids();
        }
        _ => {
            facts.account_tool = if find_tool("useradd").is_some() {
                Some(AccountTool::Useradd)
            } else if let Some(adduser) = find_tool("adduser") {
                let target = adduser.canonicalize().unwrap_or(adduser);
                if target.file_name().is_some_and(|name| name == "busybox") {
                    Some(AccountTool::BusyboxAdduser)
                } else {
                    Some(AccountTool::Adduser)
                }
            } else {
                None
            };
            if system.manager == Some(Manager::Systemd) {
                facts.vendor_unit = ["/usr/lib/systemd/system", "/lib/systemd/system"]
                    .iter()
                    .map(|dir| {
                        system
                            .root
                            .join(dir.trim_start_matches('/'))
                            .join(format!("{}.service", description.name))
                    })
                    .find(|unit| unit.exists());
            }
        }
    }
    let mut written: Vec<&Path> = vec![&layout.binary, &layout.data];
    written.extend(layout.config.as_deref());
    written.extend(layout.unit.as_deref());
    for path in written {
        for dir in path.ancestors().skip(1) {
            let Ok(real) = dir.canonicalize() else {
                continue;
            };
            if facts.ancestors.iter().any(|known| known.path == real) {
                continue;
            }
            if let Some(found) = dir_facts(&real) {
                facts.ancestors.push(found);
            }
        }
    }
}

#[cfg(unix)]
fn dir_facts(path: &Path) -> Option<DirFacts> {
    use std::os::unix::fs::MetadataExt;
    let metadata = std::fs::metadata(path).ok()?;
    Some(DirFacts {
        path: path.to_path_buf(),
        uid: metadata.uid(),
        gid: metadata.gid(),
        mode: metadata.mode() & 0o7777,
    })
}

#[cfg(not(unix))]
fn dir_facts(_path: &Path) -> Option<DirFacts> {
    None
}

/// The user and group ids taken in macOS directory services.
fn taken_ids() -> Vec<u32> {
    let mut ids = Vec::new();
    for (kind, key) in [("/Users", "UniqueID"), ("/Groups", "PrimaryGroupID")] {
        let Ok(output) = Command::new("dscl")
            .args([".", "-list", kind, key])
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        let text = String::from_utf8_lossy(&output.stdout);
        ids.extend(
            text.lines()
                .filter_map(|line| line.split_whitespace().last()?.parse::<u32>().ok()),
        );
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

#[cfg(unix)]
fn is_admin() -> bool {
    // `id -u` is in every Unix, BusyBox too, and needs no unsafe call.
    Command::new("id")
        .arg("-u")
        .output()
        .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).trim() == "0")
}

#[cfg(windows)]
fn is_admin() -> bool {
    crate::windows::can_create_services()
}

#[cfg(not(any(unix, windows)))]
fn is_admin() -> bool {
    false
}

#[cfg(windows)]
fn windows_facts(description: &Description, facts: &mut Facts) {
    let state = crate::windows::service_state(description.name);
    facts.unit_exists = state.is_some();
    facts.running = state == Some(true);
    facts.account_exists = true;
}

#[cfg(not(windows))]
fn windows_facts(_description: &Description, _facts: &mut Facts) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_program_in_a_linked_directory_is_known_where_it_is() {
        let dir = std::env::temp_dir().join(format!("paapeos-linked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data/bin")).unwrap();
        std::os::unix::fs::symlink(dir.join("data"), dir.join("local")).unwrap();
        let real = dir.join("data/bin/demo-agent");
        std::fs::write(&real, "").unwrap();
        // As the system names the program that runs.
        let running = real.canonicalize().unwrap();
        let named = dir.join("local/bin/demo-agent");
        assert_eq!(resolved(&named), running);
        // A link to somebody's own program is not the installed one.
        std::fs::rename(&real, dir.join("own")).unwrap();
        std::os::unix::fs::symlink(dir.join("own"), &real).unwrap();
        assert_ne!(resolved(&named), named.canonicalize().unwrap());
        let nowhere = dir.join("none/bin/demo-agent");
        assert_eq!(resolved(&nowhere), nowhere);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_verbatim_windows_path_compares_with_a_plain_one() {
        assert_eq!(
            plain(PathBuf::from(r"\\?\C:\Program Files\paapeOS\paaped.exe")),
            PathBuf::from(r"C:\Program Files\paapeOS\paaped.exe")
        );
        let share = PathBuf::from(r"\\?\UNC\server\share\paaped.exe");
        assert_eq!(plain(share.clone()), share);
        assert_eq!(
            plain(PathBuf::from("/usr/local/bin/paaped")),
            PathBuf::from("/usr/local/bin/paaped")
        );
    }
}
