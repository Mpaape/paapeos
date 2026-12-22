//! The system's security updates (ADR 56), in two halves with a privilege
//! boundary between them.
//!
//! The agent, without privileges, only **asks**: it makes an empty file in
//! its directory, once for each run the server names, and reads how the run
//! ended. The **helper** (`paapeos-agent apply-security-updates`,
//! [`Helper`]) runs as root, once per request. It reads nothing the agent's
//! account can write: tasks run under it. What it installs it asks the
//! package manager itself, and it writes only where root alone can. It never
//! restarts the machine.

use crate::state::AgentPaths;
use paapeos_core::model::time::now_unix;
use paapeos_core::pool::{MaintenanceReport, MaintenanceState};
use paapeos_core::updates::packages::apt_replacements;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The name of the file the helper writes in its directory.
pub const RESULT: &str = "result.json";

/// How long the helper has to take a request.
const TAKEN: Duration = Duration::from_secs(60);

// ---------------------------------------------------------------- the agent

/// How the helper's last run ended, as it wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Ended {
    /// When.
    finished_unix: u64,
    /// Why it failed; nothing when it did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// What the agent remembers of the run it asked for, so that a restart of
/// the agent does not ask again.
#[derive(Serialize, Deserialize)]
struct Asked {
    /// The server's name of it.
    run: String,
    /// When the run before it ended: another end is this one's.
    before: Option<u64>,
}

fn read<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Writes `value` to `path`: whole or not there.
fn write<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let new = path.with_extension("new");
    std::fs::write(&new, serde_json::to_vec(value)?)?;
    std::fs::rename(&new, path)
}

/// Asks the helper for `run` if it was not asked yet, and says how it stands.
/// The helper writes how it ended to `result`.
pub(crate) fn follow(paths: &AgentPaths, result: &Path, run: &str) -> MaintenanceReport {
    let request = paths.updates_request();
    let ended: Option<Ended> = read(result);
    let asked = read::<Asked>(&paths.updates_asked()).filter(|asked| asked.run == run);
    let (state, detail) = match (asked, ended) {
        (None, ended) => {
            let asked = Asked {
                run: run.to_string(),
                before: ended.map(|ended| ended.finished_unix),
            };
            let done = write(&paths.updates_asked(), &asked)
                .and_then(|()| std::fs::File::create(&request).map(drop));
            match done {
                Ok(()) => (MaintenanceState::Waiting, None),
                Err(error) => {
                    let _ = std::fs::remove_file(paths.updates_asked());
                    let why = format!("the agent cannot ask for them: {error}");
                    (MaintenanceState::Failed, Some(why))
                }
            }
        }
        (Some(asked), Some(ended)) if asked.before != Some(ended.finished_unix) => {
            match ended.error {
                None => (MaintenanceState::Done, None),
                Some(why) => (MaintenanceState::Failed, Some(why)),
            }
        }
        _ => {
            let untaken = std::fs::metadata(&request)
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > TAKEN));
            if untaken {
                let _ = std::fs::remove_file(&request);
                let why = "nothing took the request (systemctl status paapeos-agent-updates.path)";
                (MaintenanceState::Failed, Some(why.to_string()))
            } else {
                (MaintenanceState::Waiting, None)
            }
        }
    };
    MaintenanceReport {
        run: run.to_string(),
        state,
        detail: detail.map(|why| short(&why)),
    }
}

/// `text` on one line, as long as the server takes.
fn short(text: &str) -> String {
    let mut line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    line.retain(|c| !c.is_control());
    while line.len() > MaintenanceReport::DETAIL_MAX {
        line.pop();
    }
    line
}

// --------------------------------------------------------------- the helper

/// Which package manager installs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageManager {
    /// `apt-get`, whose security archives say which updates are for security.
    Apt,
    /// `apk`, which does not mark them: it installs every update.
    Apk,
}

/// Runs a program with its arguments; answers what it printed, or why it
/// failed.
pub type Run<'a> = dyn Fn(&str, &[&str]) -> Result<String, String> + 'a;

/// The root helper. It has no input: everything here comes from the system's
/// layout and this build.
pub struct Helper<'a> {
    /// The agent's request, whose content is never read.
    pub request: PathBuf,
    /// Where it writes how it ended, in a directory only root writes.
    pub result: PathBuf,
    /// The system's package manager.
    pub manager: PackageManager,
    /// Runs its programs: [`run_program`], but in tests.
    pub run: &'a Run<'a>,
}

impl Helper<'_> {
    /// Takes the request, installs what waits, and writes how it ended;
    /// answers what it installed.
    ///
    /// # Errors
    ///
    /// Why it failed, as it was written.
    pub fn apply(&self) -> Result<Vec<String>, String> {
        // Deleted first: while it is there, the path unit starts this again.
        let done = std::fs::remove_file(&self.request)
            .or_else(|_| std::fs::remove_dir(&self.request))
            .map_err(|error| format!("cannot take the request: {error}"))
            .and_then(|()| match self.manager {
                PackageManager::Apt => self.apt(),
                PackageManager::Apk => self.apk(),
            });
        let ended = Ended {
            finished_unix: now_unix(),
            error: done.as_ref().err().map(|why| short(why)),
        };
        write(&self.result, &ended)
            .map_err(|error| format!("cannot write {}: {error}", self.result.display()))?;
        done
    }

    fn apt(&self) -> Result<Vec<String>, String> {
        // Another package manager may be at work: it is waited for.
        const LOCK: &str = "DPkg::Lock::Timeout=600";
        (self.run)("apt-get", &["-o", LOCK, "update"])?;
        let simulated = (self.run)("apt-get", &["-s", "dist-upgrade"])?;
        let waiting: Vec<_> = apt_replacements(&simulated)
            .into_iter()
            .filter(|(_, package)| package.security)
            .collect();
        if waiting.is_empty() {
            return Ok(Vec::new());
        }
        // Naming a package marks it as wanted by a person: what was installed
        // for another is marked so again, or it would never be removed.
        let mut names = vec!["showauto"];
        names.extend(waiting.iter().map(|(name, _)| name.as_str()));
        let automatic = (self.run)("apt-mark", &names)?;
        let exact: Vec<String> = waiting
            .iter()
            .map(|(name, package)| format!("{name}={}", package.candidate))
            .collect();
        let mut install = vec![
            "-y",
            "--no-remove",
            "--only-upgrade",
            "-o",
            LOCK,
            "-o",
            "Dpkg::Options::=--force-confdef",
            "-o",
            "Dpkg::Options::=--force-confold",
            // Its progress bars make the journal unreadable.
            "-o",
            "Dpkg::Use-Pty=0",
            "install",
        ];
        install.extend(exact.iter().map(String::as_str));
        let installed = (self.run)("apt-get", &install);
        let mut mark = vec!["auto"];
        mark.extend(automatic.split_whitespace());
        let marked = if mark.len() > 1 {
            (self.run)("apt-mark", &mark).map(drop)
        } else {
            Ok(())
        };
        installed?;
        marked.map(|()| exact)
    }

    fn apk(&self) -> Result<Vec<String>, String> {
        (self.run)("apk", &["update"])?;
        (self.run)("apk", &["upgrade"]).map(|_| vec!["every update of apk".into()])
    }
}

/// Runs `program` of the system with nothing to answer a question with, and
/// prints what it printed, for the journal. [`Helper::run`] on a real system.
///
/// # Errors
///
/// Why it could not run, or how it ended with its last words.
pub fn run_program(program: &str, args: &[&str]) -> Result<String, String> {
    let path = paapeos_service::facts::find_tool(program)
        .ok_or_else(|| format!("{program} is not on this system"))?;
    println!("running {program} {}", args.join(" "));
    let output = std::process::Command::new(path)
        .args(args)
        .envs([
            ("LC_ALL", "C"),
            ("DEBIAN_FRONTEND", "noninteractive"),
            ("APT_LISTCHANGES_FRONTEND", "none"),
        ])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| format!("{program} cannot run: {error}"))?;
    let (out, err) = (
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    print!("{out}");
    eprint!("{err}");
    if output.status.success() {
        return Ok(out.into_owned());
    }
    // The first error is the cause; apt starts its lines with `E:`.
    let why = err
        .lines()
        .find(|line| line.starts_with("E:"))
        .or_else(|| err.lines().rfind(|line| !line.trim().is_empty()))
        .unwrap_or("it said nothing");
    Err(format!("{program}: {}: {why}", output.status))
}

#[cfg(test)]
mod tests;
