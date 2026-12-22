//! The agent on Android, under the terminal app Termux and without root
//! ([ADR 51](https://github.com/Mpaape/paapeos/blob/main/docs/adr/0051-phones-as-machines.md)):
//! there is no service manager, so `paapeos-agent install` writes a script
//! that Termux:Boot runs when the phone starts.
//!
//! Everything here is plain files under Termux's own home, so it is tested
//! on every system.

use crate::AgentPaths;
use std::io;
use std::path::{Path, PathBuf};

/// Why `install` or `uninstall` changed nothing, in words.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}; nothing was changed")]
pub struct Refused(pub String);

/// Where Termux keeps its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Termux {
    home: PathBuf,
    prefix: PathBuf,
}

impl Termux {
    /// Termux with its home directory `home` and its programs under
    /// `prefix`.
    #[must_use]
    pub fn new(home: impl Into<PathBuf>, prefix: impl Into<PathBuf>) -> Termux {
        Termux {
            home: home.into(),
            prefix: prefix.into(),
        }
    }

    /// The Termux this program runs under, which its shell names in `HOME`
    /// and `PREFIX`.
    ///
    /// # Errors
    ///
    /// [`Refused`] outside Termux.
    pub fn current() -> Result<Termux, Refused> {
        let dir = |name| std::env::var_os(name).filter(|dir| !dir.is_empty());
        match (dir("HOME"), dir("PREFIX")) {
            (Some(home), Some(prefix)) => Ok(Termux::new(home, prefix)),
            _ => Err(Refused(
                "on Android this works only in a Termux session (HOME and PREFIX are not both \
                 set): elsewhere use `paapeos-agent join`, then `paapeos-agent run`"
                    .into(),
            )),
        }
    }

    /// The script Termux:Boot runs when the phone starts.
    #[must_use]
    pub fn boot_file(&self) -> PathBuf {
        self.home.join(".termux/boot/paapeos-agent")
    }

    /// What [`boot_file`](Termux::boot_file) holds: it keeps the phone
    /// awake, then runs `agent` from the directory of `paths` in the
    /// foreground, with its log beside its state.
    #[must_use]
    pub fn boot_script(&self, agent: &Path, paths: &AgentPaths) -> String {
        format!(
            "#!{}/bin/sh\n\
             # Written by `paapeos-agent install`; Termux:Boot runs it when the phone starts.\n\
             termux-wake-lock\n\
             exec {} --dir {} run > {} 2>&1\n",
            self.prefix.display(),
            quoted(agent),
            quoted(paths.root()),
            quoted(&log_file(paths)),
        )
    }

    /// Writes the boot script, or writes it again for an upgrade.
    ///
    /// # Errors
    ///
    /// The I/O error that stopped it.
    pub fn install(&self, agent: &Path, paths: &AgentPaths) -> io::Result<()> {
        let file = self.boot_file();
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&file, self.boot_script(agent, paths))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    /// Removes the boot script; whether there was one.
    ///
    /// # Errors
    ///
    /// The I/O error that stopped it.
    pub fn uninstall(&self) -> io::Result<bool> {
        removed(std::fs::remove_file(self.boot_file()))
    }
}

/// The log of an agent the boot script started, from its last start.
#[must_use]
pub fn log_file(paths: &AgentPaths) -> PathBuf {
    paths.root().join("agent.log")
}

/// Deletes what the agent keeps in the directory of `paths`, its credential
/// and identity included, and the directory when nothing else is in it.
///
/// # Errors
///
/// The I/O error that stopped it.
pub fn purge(paths: &AgentPaths) -> io::Result<()> {
    for dir in [paths.work_dir(), paths.secrets_dir(), paths.bundles_dir()] {
        removed(std::fs::remove_dir_all(dir))?;
    }
    for file in [
        paths.state_file(),
        paths.status_file(),
        log_file(paths),
        paths.lock_file(),
    ] {
        removed(std::fs::remove_file(file))?;
    }
    // What a person put there is not the agent's to delete.
    let _ = std::fs::remove_dir(paths.root());
    Ok(())
}

/// Whether something was removed: what is not there needs no removing.
fn removed(result: io::Result<()>) -> io::Result<bool> {
    match result {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// `path` as one word of a shell script.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::TempDir;

    #[test]
    fn the_boot_script_holds_the_wake_lock_and_runs_the_agent_in_the_foreground() {
        let termux = Termux::new(
            "/data/data/com.termux/files/home",
            "/data/data/com.termux/files/usr",
        );
        let script = termux.boot_script(
            Path::new("/data/data/com.termux/files/home/it's here/paapeos-agent"),
            &AgentPaths::new("/data/data/com.termux/files/home/agent"),
        );
        let log = log_file(&AgentPaths::new("/data/data/com.termux/files/home/agent"));
        assert_eq!(
            script.lines().collect::<Vec<_>>(),
            [
                "#!/data/data/com.termux/files/usr/bin/sh",
                "# Written by `paapeos-agent install`; Termux:Boot runs it when the phone starts.",
                "termux-wake-lock",
                &format!(
                    r"exec '/data/data/com.termux/files/home/it'\''s here/paapeos-agent' --dir '/data/data/com.termux/files/home/agent' run > '{}' 2>&1",
                    log.display()
                ),
            ]
        );
    }

    #[test]
    fn installing_twice_and_uninstalling_leaves_only_what_others_wrote() {
        let home = TempDir::new("termux");
        let termux = Termux::new(&home.0, "/usr");
        let paths = AgentPaths::new(home.0.join("agent"));
        let other = home.0.join(".termux/boot/sshd");
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        std::fs::write(&other, "sshd\n").unwrap();

        termux.install(Path::new("/old/agent"), &paths).unwrap();
        termux.install(Path::new("/new/agent"), &paths).unwrap();
        let script = std::fs::read_to_string(termux.boot_file()).unwrap();
        assert_eq!(script, termux.boot_script(Path::new("/new/agent"), &paths));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(termux.boot_file())
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700);
        }

        assert!(termux.uninstall().unwrap());
        assert!(!termux.uninstall().unwrap(), "nothing left to remove");
        assert!(other.exists());
    }

    #[test]
    fn purging_deletes_the_agent_s_files_and_no_other() {
        let home = TempDir::new("purge");
        let paths = AgentPaths::new(home.0.join("agent"));
        purge(&paths).unwrap();
        paths.create().unwrap();
        std::fs::write(paths.state_file(), "credential").unwrap();
        std::fs::write(log_file(&paths), "log").unwrap();
        purge(&paths).unwrap();
        assert!(!paths.root().exists());

        paths.create().unwrap();
        std::fs::write(paths.root().join("notes.txt"), "mine").unwrap();
        purge(&paths).unwrap();
        assert!(paths.root().join("notes.txt").exists());
        assert!(!paths.work_dir().exists());
    }

    /// The script is one a real shell runs, whatever the paths hold.
    #[cfg(unix)]
    #[test]
    fn a_shell_runs_the_boot_script() {
        let home = TempDir::new("boot run");
        let termux = Termux::new(&home.0, "/usr");
        let paths = AgentPaths::new(home.0.join("agent's"));
        paths.create().unwrap();
        // `echo` stands where the agent does and says how it was called.
        termux.install(Path::new("echo"), &paths).unwrap();
        let status = std::process::Command::new("sh")
            .arg(termux.boot_file())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(
            std::fs::read_to_string(log_file(&paths)).unwrap(),
            format!("--dir {} run\n", paths.root().display())
        );
    }
}
