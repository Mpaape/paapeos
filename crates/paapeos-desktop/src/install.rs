//! The program's entry in the system's menu, for the person running it:
//! `paapeos-desktop install` writes it, `uninstall` removes it.
//!
//! - Linux: a desktop entry (`applications/paapeos-desktop.desktop`) and
//!   its icon under `$XDG_DATA_HOME` (`~/.local/share`), which every
//!   desktop that follows the freedesktop.org standards reads.
//! - Windows: a shortcut in the person's Start menu, with its icon.
//! - macOS: an application bundle, `~/Applications/paapeOS.app`, whose
//!   program is a link to the binary, so an update of the binary is the
//!   bundle's too.
//!
//! [`plan`] is pure and tested for every system on every system; [`install`]
//! writes a plan and removes what it wrote when a step fails; [`uninstall`]
//! removes the plan's files, then its own directories when they are empty,
//! and nothing else.

use std::path::{Path, PathBuf};

/// The program's icon, drawn as SVG (the server's own).
const ICON_SVG: &[u8] = include_bytes!("../../paapeos-web/assets/icon.svg");
/// The program's icon, 512 pixels square, as PNG.
const ICON_PNG: &[u8] = include_bytes!("../../paapeos-web/assets/icon-512.png");
/// The name of the program in menus.
const NAME: &str = "paapeOS";
/// The file stem of the entry and its icon, and the window's class.
pub const ID: &str = "paapeos-desktop";

/// A system the program installs an entry on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    /// Linux and the other systems with freedesktop.org menus.
    Linux,
    /// Windows.
    Windows,
    /// macOS.
    MacOs,
}

impl System {
    /// The system this program runs on.
    #[must_use]
    pub fn current() -> System {
        if cfg!(windows) {
            System::Windows
        } else if cfg!(target_os = "macos") {
            System::MacOs
        } else {
            System::Linux
        }
    }
}

/// The person's directories an entry goes in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// `$XDG_DATA_HOME`, else `~/.local/share` (Linux).
    pub data_home: PathBuf,
    /// The person's Start menu programs (Windows).
    pub start_menu: PathBuf,
    /// The person's application data, `%APPDATA%` (Windows).
    pub app_data: PathBuf,
    /// `~/Applications` (macOS).
    pub applications: PathBuf,
}

impl Places {
    /// The current person's directories; `None` when the system names no
    /// home directory.
    #[must_use]
    pub fn current() -> Option<Places> {
        let home = dirs::home_dir()?;
        let app_data = dirs::config_dir().unwrap_or_else(|| home.join("AppData").join("Roaming"));
        Some(Places {
            data_home: dirs::data_dir().unwrap_or_else(|| home.join(".local").join("share")),
            start_menu: app_data
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
            app_data,
            applications: home.join("Applications"),
        })
    }
}

/// One thing an install writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// A file and its contents.
    File {
        /// Where.
        path: PathBuf,
        /// What.
        contents: Vec<u8>,
    },
    /// A Windows shortcut (`.lnk`) to a program.
    Shortcut {
        /// Where.
        path: PathBuf,
        /// The program it opens.
        target: PathBuf,
        /// Its icon file.
        icon: PathBuf,
    },
    /// A symbolic link.
    Link {
        /// Where.
        path: PathBuf,
        /// What it points at.
        target: PathBuf,
    },
}

impl Item {
    /// Where it is written.
    #[must_use]
    pub fn path(&self) -> &Path {
        match self {
            Item::File { path, .. } | Item::Shortcut { path, .. } | Item::Link { path, .. } => path,
        }
    }
}

/// What an install writes, and the directories of its own that an
/// uninstall removes once they are empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// What to write, in order.
    pub items: Vec<Item>,
    /// The directories that belong to the program alone, deepest first.
    pub dirs: Vec<PathBuf>,
}

/// What `install` writes on `system`, for the binary at `exe`.
///
/// # Examples
///
/// ```
/// use paapeos_desktop::install::{plan, Places, System};
/// use std::path::Path;
///
/// let home = Path::new("/home/someone");
/// let places = Places {
///     data_home: home.join(".local/share"),
///     start_menu: home.join("start"),
///     app_data: home.join("appdata"),
///     applications: home.join("Applications"),
/// };
/// let plan = plan(System::Linux, &places, Path::new("/usr/bin/paapeos-desktop"));
/// assert_eq!(
///     plan.items[1].path(),
///     home.join(".local/share/applications/paapeos-desktop.desktop"),
/// );
/// ```
#[must_use]
pub fn plan(system: System, places: &Places, exe: &Path) -> Plan {
    match system {
        System::Linux => Plan {
            items: vec![
                Item::File {
                    path: places
                        .data_home
                        .join("icons/hicolor/scalable/apps")
                        .join(format!("{ID}.svg")),
                    contents: ICON_SVG.to_vec(),
                },
                Item::File {
                    path: places
                        .data_home
                        .join("applications")
                        .join(format!("{ID}.desktop")),
                    contents: desktop_entry(exe).into_bytes(),
                },
            ],
            dirs: Vec::new(),
        },
        System::Windows => {
            let dir = places.app_data.join(ID);
            let icon = dir.join("paapeos.ico");
            Plan {
                items: vec![
                    Item::File {
                        path: icon.clone(),
                        contents: windows_icon(),
                    },
                    Item::Shortcut {
                        path: places.start_menu.join(format!("{NAME}.lnk")),
                        target: plain(exe),
                        icon,
                    },
                ],
                dirs: vec![dir],
            }
        }
        System::MacOs => {
            let bundle = places.applications.join(format!("{NAME}.app"));
            let contents = bundle.join("Contents");
            Plan {
                items: vec![
                    Item::File {
                        path: contents.join("Info.plist"),
                        contents: info_plist().into_bytes(),
                    },
                    Item::File {
                        path: contents.join("Resources").join("paapeos.icns"),
                        contents: icns(ICON_PNG),
                    },
                    Item::Link {
                        path: contents.join("MacOS").join(ID),
                        target: exe.to_path_buf(),
                    },
                ],
                dirs: vec![
                    contents.join("MacOS"),
                    contents.join("Resources"),
                    contents,
                    bundle,
                ],
            }
        }
    }
}

/// `path` without Windows's verbatim prefix (`\\?\C:\...` is `C:\...`,
/// `\\?\UNC\server\share` is `\\server\share`), which
/// `std::fs::canonicalize` adds: Windows did not start the program from a
/// Start menu shortcut to a verbatim path (seen on a hosted runner, "The
/// operation was canceled by the user"). Any other form is left as it is.
fn plain(path: &Path) -> PathBuf {
    let verbatim = path.to_str().and_then(|text| text.strip_prefix(r"\\?\"));
    match verbatim {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        Some(rest) => rest.strip_prefix(r"UNC\").map_or_else(
            || path.to_path_buf(),
            |share| PathBuf::from(format!(r"\\{share}")),
        ),
        None => path.to_path_buf(),
    }
}

/// The `Exec` value of a desktop entry for `exe`: quoted, with the
/// characters the standard reserves escaped, then escaped again as the
/// file's strings are.
#[must_use]
pub fn exec_line(exe: &Path) -> String {
    let mut quoted = String::from("\"");
    for c in exe.to_string_lossy().chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                // `\` inside the quotes, then `\\` for the file's string.
                quoted.push_str("\\\\");
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            '\n' | '\r' => {}
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

fn desktop_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.5\n\
         Name={NAME}\n\
         GenericName=Homelab\n\
         Comment=The paapeOS shell in a window of its own\n\
         Exec={}\n\
         Icon={ID}\n\
         Terminal=false\n\
         Categories=Network;System;\n\
         StartupNotify=true\n\
         StartupWMClass={ID}\n",
        exec_line(exe)
    )
}

fn info_plist() -> String {
    let version = env!("CARGO_PKG_VERSION");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n  \
<key>CFBundleExecutable</key>\n  <string>{ID}</string>\n  \
<key>CFBundleIconFile</key>\n  <string>paapeos</string>\n  \
<key>CFBundleIdentifier</key>\n  <string>paapeos.desktop</string>\n  \
<key>CFBundleName</key>\n  <string>{NAME}</string>\n  \
<key>CFBundleDisplayName</key>\n  <string>{NAME}</string>\n  \
<key>CFBundlePackageType</key>\n  <string>APPL</string>\n  \
<key>CFBundleShortVersionString</key>\n  <string>{version}</string>\n  \
<key>CFBundleVersion</key>\n  <string>{version}</string>\n  \
<key>LSApplicationCategoryType</key>\n  <string>public.app-category.utilities</string>\n  \
<key>NSHighResolutionCapable</key>\n  <true/>\n\
</dict>\n\
</plist>\n"
    )
}

/// The program's icon as a Windows icon file (`.ico`), which the MSI
/// carries for its shortcut.
#[must_use]
pub fn windows_icon() -> Vec<u8> {
    ico(ICON_PNG)
}

/// An icon file holding one PNG image (Windows Vista and later read it).
fn ico(png: &[u8]) -> Vec<u8> {
    let length = u32::try_from(png.len()).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(22 + png.len());
    out.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    // Width and height 0 mean 256 or more; no palette; one plane; 32 bits.
    out.extend_from_slice(&[0, 0, 0, 0, 1, 0, 32, 0]);
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes());
    out.extend_from_slice(png);
    out
}

/// An Apple icon file holding one 512-pixel PNG image (`ic09`).
fn icns(png: &[u8]) -> Vec<u8> {
    let entry = u32::try_from(png.len() + 8).unwrap_or(u32::MAX);
    let total = entry.saturating_add(8);
    let mut out = Vec::with_capacity(16 + png.len());
    out.extend_from_slice(b"icns");
    out.extend_from_slice(&total.to_be_bytes());
    out.extend_from_slice(b"ic09");
    out.extend_from_slice(&entry.to_be_bytes());
    out.extend_from_slice(png);
    out
}

/// Why an install or an uninstall stopped.
#[derive(Debug, thiserror::Error)]
#[error("{path}: {message}")]
pub struct InstallError {
    /// The file it stopped at.
    pub path: PathBuf,
    /// What went wrong.
    pub message: String,
}

/// Writes `plan`, replacing what an earlier install wrote, and returns the
/// paths written. When a step fails, what this run wrote is removed.
///
/// # Errors
///
/// [`InstallError`] naming the file that could not be written.
pub fn install(plan: &Plan) -> Result<Vec<PathBuf>, InstallError> {
    let mut written: Vec<PathBuf> = Vec::new();
    for item in &plan.items {
        if let Err(message) = write(item) {
            for path in written.iter().rev() {
                let _ = remove(path);
            }
            return Err(InstallError {
                path: item.path().to_path_buf(),
                message,
            });
        }
        written.push(item.path().to_path_buf());
    }
    Ok(written)
}

/// Removes what `plan` writes, and the plan's own directories once empty;
/// returns the paths removed. What is not there is skipped.
///
/// # Errors
///
/// [`InstallError`] naming a file that is there but cannot be removed.
pub fn uninstall(plan: &Plan) -> Result<Vec<PathBuf>, InstallError> {
    let mut removed = Vec::new();
    for item in plan.items.iter().rev() {
        let path = item.path();
        if path.symlink_metadata().is_err() {
            continue;
        }
        remove(path).map_err(|message| InstallError {
            path: path.to_path_buf(),
            message,
        })?;
        removed.push(path.to_path_buf());
    }
    for dir in &plan.dirs {
        // Only when empty: anything else in it is not the program's.
        let _ = std::fs::remove_dir(dir);
    }
    Ok(removed)
}

fn write(item: &Item) -> Result<(), String> {
    let path = item.path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    if path.symlink_metadata().is_ok() {
        remove(path)?;
    }
    match item {
        Item::File { contents, .. } => std::fs::write(path, contents).map_err(|e| e.to_string()),
        Item::Link { target, .. } => link(target, path),
        Item::Shortcut { target, icon, .. } => shortcut(target, icon, path),
    }
}

fn remove(path: &Path) -> Result<(), String> {
    std::fs::remove_file(path).map_err(|e| e.to_string())
}

#[cfg(unix)]
fn link(target: &Path, path: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, path).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn link(_target: &Path, _path: &Path) -> Result<(), String> {
    Err("a symbolic link is made only on Linux and macOS".into())
}

#[cfg(windows)]
fn shortcut(target: &Path, icon: &Path, path: &Path) -> Result<(), String> {
    let mut link = mslnk::ShellLink::new(target).map_err(|e| e.to_string())?;
    link.set_name(Some(NAME.to_string()));
    link.set_icon_location(Some(icon.to_string_lossy().into_owned()));
    if let Some(dir) = target.parent() {
        link.set_working_dir(Some(dir.to_string_lossy().into_owned()));
    }
    link.create_lnk(path).map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn shortcut(_target: &Path, _icon: &Path, _path: &Path) -> Result<(), String> {
    Err("a shortcut is written only on Windows".into())
}

#[cfg(test)]
mod tests;
