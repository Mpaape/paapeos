//! Starting the streaming program on this computer: Moonlight, whose command
//! is `moonlight stream <host> <app>`. paapeOS neither streams nor pairs; the
//! person pairs the computer inside that program.
//!
//! The host and the app come from the server's API. Each is passed as one
//! argument, never through a shell, and one that would be read as an option
//! is refused.
//!
//! Where the program is looked for, from its own sources: on `PATH`
//! (`moonlight` on Linux, the name its desktop entry runs), in
//! `Moonlight Game Streaming` under Program Files (where its Windows
//! installer puts it), in `Moonlight.app` under Applications on macOS, and as
//! the Flatpak `com.moonlight_stream.Moonlight`.

use paapeos_core::gaming::{ComputerStatus, ComputersView};
use paapeos_core::Section;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The program's name, as a computer's entry names it.
pub const PROGRAM: &str = "Moonlight";

/// The program's Flatpak application id.
const FLATPAK: &str = "com.moonlight_stream.Moonlight";

/// The systems the program is looked for on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    /// Linux and the other free Unix systems.
    Linux,
    /// Windows.
    Windows,
    /// macOS.
    MacOs,
}

/// The folders of this computer the program may be in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// Which system this is.
    pub system: System,
    /// The folders of `PATH`.
    pub path: Vec<PathBuf>,
    /// The Program Files folders (Windows).
    pub program_files: Vec<PathBuf>,
    /// The Applications folders (macOS).
    pub applications: Vec<PathBuf>,
    /// The folders Flatpak exports programs to (Linux).
    pub flatpak: Vec<PathBuf>,
}

impl Places {
    /// This computer's folders, read from its environment.
    #[must_use]
    pub fn here() -> Places {
        let system = if cfg!(windows) {
            System::Windows
        } else if cfg!(target_os = "macos") {
            System::MacOs
        } else {
            System::Linux
        };
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        let path = var("PATH")
            .map(|path| std::env::split_paths(&path).collect())
            .unwrap_or_default();
        let program_files = ["ProgramW6432", "ProgramFiles"]
            .iter()
            .filter_map(|name| var(name).map(PathBuf::from))
            .collect();
        let mut applications = vec![PathBuf::from("/Applications")];
        applications.extend(dirs::home_dir().map(|home| home.join("Applications")));
        let mut flatpak = Vec::new();
        flatpak.extend(dirs::data_dir().map(|data| data.join("flatpak/exports/bin")));
        flatpak.push(PathBuf::from("/var/lib/flatpak/exports/bin"));
        Places {
            system,
            path,
            program_files,
            applications,
            flatpak,
        }
    }

    /// Every file that would be the program, in the order they are tried. A
    /// relative folder of `PATH` is left out: what is there depends on where
    /// this program was started from.
    #[must_use]
    pub fn candidates(&self) -> Vec<PathBuf> {
        let name = match self.system {
            System::Linux => "moonlight",
            System::Windows => "Moonlight.exe",
            System::MacOs => "Moonlight",
        };
        let mut found: Vec<PathBuf> = self
            .path
            .iter()
            .filter(|folder| folder.has_root())
            .map(|folder| folder.join(name))
            .collect();
        match self.system {
            System::Linux => found.extend(self.flatpak.iter().map(|f| f.join(FLATPAK))),
            System::Windows => found.extend(
                self.program_files
                    .iter()
                    .map(|f| f.join("Moonlight Game Streaming").join(name)),
            ),
            System::MacOs => found.extend(
                self.applications
                    .iter()
                    .map(|f| f.join("Moonlight.app/Contents/MacOS").join(name)),
            ),
        }
        found
    }

    /// The first candidate that is a program.
    #[must_use]
    pub fn find(&self) -> Option<PathBuf> {
        self.candidates().into_iter().find(|file| is_program(file))
    }
}

#[cfg(unix)]
fn is_program(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_program(file: &Path) -> bool {
    file.is_file()
}

/// Why the program was not started.
#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    /// The program is not on this computer, in any place looked at.
    #[error("the program was not found")]
    Missing,
    /// A value from the server is empty or would be read as an option.
    #[error("the server gave a value that cannot be passed to it: {0:?}")]
    Refused(String),
    /// The system would not start it.
    #[error("{0}")]
    Start(#[from] std::io::Error),
}

/// The arguments that start a stream of `app` from `host`.
///
/// # Errors
///
/// [`LaunchError::Refused`] for a value that is empty or starts with `-`.
///
/// # Examples
///
/// ```
/// use paapeos_desktop::stream::arguments;
///
/// let args = arguments("192.0.2.40:47989", "Big Picture")?;
/// assert_eq!(args, ["stream", "192.0.2.40:47989", "Big Picture"]);
/// assert!(arguments("192.0.2.40", "--quit-after").is_err());
/// # Ok::<(), paapeos_desktop::stream::LaunchError>(())
/// ```
pub fn arguments(host: &str, app: &str) -> Result<[OsString; 3], LaunchError> {
    for value in [host, app] {
        if value.is_empty() || value.starts_with('-') {
            return Err(LaunchError::Refused(value.to_string()));
        }
    }
    Ok(["stream".into(), host.into(), app.into()])
}

/// The command that starts `program` streaming `app` from `host`.
///
/// # Errors
///
/// As [`arguments`].
pub fn command(program: &Path, host: &str, app: &str) -> Result<Command, LaunchError> {
    let mut command = Command::new(program);
    command
        .args(arguments(host, app)?)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(command)
}

/// Finds the program in `places` and starts it, without waiting for it.
///
/// # Errors
///
/// Any [`LaunchError`].
pub fn launch(places: &Places, host: &str, app: &str) -> Result<(), LaunchError> {
    let program = places.find().ok_or(LaunchError::Missing)?;
    let mut child = command(&program, host, app)?.spawn()?;
    // Waited for elsewhere, so that it leaves nothing behind when it ends.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// What to do about playing, from what the server said of its computers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// It answers: start the program.
    Start {
        /// The computer's name.
        computer: String,
        /// Where its streaming service answers.
        host: String,
        /// The app to play.
        app: String,
    },
    /// It is being woken: ask again.
    Wait {
        /// The computer's name.
        computer: String,
    },
    /// It is off and nothing is waking it.
    Off {
        /// The computer's name.
        computer: String,
    },
    /// Its stream is played with another program, one this client cannot
    /// start.
    Other {
        /// The computer's name.
        computer: String,
        /// The program its entry names.
        program: String,
    },
    /// The server lists no such computer.
    Unlisted,
    /// The computer's list has no app at that place.
    NoApp {
        /// The computer's name.
        computer: String,
    },
    /// The server could not say how the computer is: its own sentence.
    Failed(String),
}

/// What to do about playing the app at `app` on the computer `id`.
#[must_use]
pub fn next(view: &ComputersView, id: &str, app: usize) -> Next {
    let Some(entry) = view.computers.iter().find(|c| c.id == id) else {
        return Next::Unlisted;
    };
    let computer = entry.name.clone();
    if !entry.program.eq_ignore_ascii_case(PROGRAM) {
        return Next::Other {
            computer,
            program: entry.program.clone(),
        };
    }
    let Some(app) = entry.apps.get(app).cloned() else {
        return Next::NoApp { computer };
    };
    match &entry.state {
        Section::Ready(state) if state.status != ComputerStatus::Off => Next::Start {
            computer,
            host: entry.address.clone(),
            app,
        },
        _ if entry.waking => Next::Wait { computer },
        Section::Failed(failure) => Next::Failed(failure.message.clone()),
        _ => Next::Off { computer },
    }
}
