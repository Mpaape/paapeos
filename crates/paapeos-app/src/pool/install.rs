//! The one-line installers (ADR 43): the two scripts the server serves,
//! filled in from a release whose signature was checked, and the line for
//! each system that checks a script before it runs it.

use paapeos_core::pool::{CheckedRelease, ReleaseError, Releases};
use paapeos_core::ports::{Clock, SystemClock};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

/// The script for Linux and macOS, as kept in `deploy/install`.
pub const UNIX_TEMPLATE: &str = include_str!("../../../../deploy/install/install.sh");
/// The script for Windows `PowerShell`.
pub const WINDOWS_TEMPLATE: &str = include_str!("../../../../deploy/install/install.ps1");

const BEGIN: &str = "# --- release: written by the server ---\n";
const END: &str = "# --- end of release ---\n";

/// How long, in seconds, a failure to read or check the release is kept
/// before the next request of a person tries again.
const RETRY_AFTER: u64 = 60;

/// How long, in seconds, the upgrade of the machines waits after the first,
/// second, third and every later failure in a row, so that a release source
/// that is away is asked once an hour, not once a minute.
const BACK_OFF: [u64; 4] = [60, 5 * 60, 15 * 60, 60 * 60];

/// The wait after `times` failures in a row.
fn back_off(times: usize) -> u64 {
    BACK_OFF[times.clamp(1, BACK_OFF.len()) - 1]
}

/// One script, and the SHA-256 the line checks it against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    /// The script, as served.
    pub body: String,
    /// Its SHA-256, in lower-case hex.
    pub sha256: String,
}

impl Script {
    fn new(body: String) -> Script {
        let sha256 = Sha256::digest(body.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Script { body, sha256 }
    }
}

/// Both scripts for one checked release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scripts {
    /// The release they install from.
    pub release: CheckedRelease,
    /// `/install`: Linux and macOS.
    pub unix: Script,
    /// `/install.ps1`: Windows.
    pub windows: Script,
}

impl Scripts {
    /// Both scripts, filled in from `release`.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_app::pool::install::Scripts;
    /// use paapeos_core::pool::{CheckedRelease, FileSum};
    ///
    /// let release = CheckedRelease {
    ///     version: "1.2.3".into(),
    ///     source: "https://mirror.example.org/paapeos".into(),
    ///     signer: "https://example.org/workflow".into(),
    ///     sums: vec![FileSum { name: "paapeos-agent-1.2.3-x86_64-pc-windows-msvc.zip".into(), sha256: "a".repeat(64) }],
    /// };
    /// let scripts = Scripts::new(release);
    /// assert!(scripts.windows.body.contains("$ReleaseVersion = '1.2.3'"));
    /// assert_eq!(scripts.unix.sha256.len(), 64);
    /// ```
    #[must_use]
    pub fn new(release: CheckedRelease) -> Scripts {
        let unix = Script::new(fill(UNIX_TEMPLATE, &unix_block(&release)));
        let windows = Script::new(fill(WINDOWS_TEMPLATE, &windows_block(&release)));
        Scripts {
            release,
            unix,
            windows,
        }
    }
}

/// `template` with its release block replaced by `block`.
fn fill(template: &str, block: &str) -> String {
    match (template.find(BEGIN), template.find(END)) {
        (Some(begin), Some(end)) if begin < end => {
            format!("{}{BEGIN}{block}{}", &template[..begin], &template[end..])
        }
        // The templates are compiled in and tested: never reached.
        _ => template.to_string(),
    }
}

/// `text` between single quotes for a POSIX shell.
#[must_use]
pub fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// `text` between single quotes for `PowerShell`.
///
/// `PowerShell` also ends a single-quoted string at the typographic single
/// quotes (U+2018 to U+201B), so each of them is doubled too.
#[must_use]
pub fn ps_quote(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('\'');
    for c in text.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted.push('\'');
    quoted
}

fn agent_archives<'a>(release: &'a CheckedRelease, suffixes: &'a [&str]) -> Vec<String> {
    let prefix = format!("paapeos-agent-{}-", release.version);
    release
        .sums
        .iter()
        .filter(|sum| {
            sum.name.starts_with(&prefix) && suffixes.iter().any(|end| sum.name.ends_with(end))
        })
        .map(|sum| format!("{}  {}", sum.sha256, sum.name))
        .collect()
}

fn unix_block(release: &CheckedRelease) -> String {
    let sums = agent_archives(
        release,
        &[
            "-unknown-linux-musl.tar.gz",
            "-apple-darwin.tar.gz",
            "-linux-android.tar.gz",
        ],
    );
    format!(
        "release_version={}\nrelease_source={}\nrelease_sums={}\n",
        sh_quote(&release.version),
        sh_quote(&release.source),
        sh_quote(&sums.join("\n")),
    )
}

fn windows_block(release: &CheckedRelease) -> String {
    let sums = agent_archives(release, &["-pc-windows-msvc.zip"]);
    let list = if sums.is_empty() {
        "@()".to_string()
    } else {
        format!(
            "@(\n{}\n)",
            sums.iter()
                .map(|line| format!("    {}", ps_quote(line)))
                .collect::<Vec<_>>()
                .join(",\n")
        )
    };
    format!(
        "$ReleaseVersion = {}\n$ReleaseSource = {}\n$ReleaseSums = {list}\n",
        ps_quote(&release.version),
        ps_quote(&release.source),
    )
}

/// A system the lines are written for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    /// Linux, any distribution.
    Linux,
    /// macOS.
    MacOs,
    /// Windows, in a `PowerShell` run as administrator.
    Windows,
    /// Android, in the terminal app Termux, without root.
    Android,
}

impl System {
    /// The systems of computers, in the order the enrolment page lists
    /// them. A phone gets a QR code of its own page instead.
    pub const ALL: [System; 3] = [System::Linux, System::MacOs, System::Windows];

    /// A short name for keys and anchors: `linux`, `macos`, `windows`,
    /// `android`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            System::Linux => "linux",
            System::MacOs => "macos",
            System::Windows => "windows",
            System::Android => "android",
        }
    }
}

/// What the line does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action<'a> {
    /// Installs the agent, joining with this single-use enrolment token.
    Install {
        /// The enrolment token, which goes into the environment only.
        token: &'a str,
    },
    /// Removes the agent and everything it made.
    Uninstall,
}

/// The line that downloads the script from `server`, checks it against
/// `scripts` and runs it on `system`.
///
/// # Examples
///
/// ```
/// use paapeos_app::pool::install::{line, Action, Scripts, System};
/// use paapeos_core::pool::CheckedRelease;
///
/// let scripts = Scripts::new(CheckedRelease {
///     version: "1.2.3".into(),
///     source: "https://mirror.example.org".into(),
///     signer: String::new(),
///     sums: Vec::new(),
/// });
/// let text = line(System::Linux, "https://paapeos.example.org", &scripts, Action::Install { token: "paapeos_enrol_x" });
/// assert!(text.starts_with(" f=$(mktemp)"));
/// assert!(text.contains(&scripts.unix.sha256));
/// assert!(text.contains("PAAPEOS_ENROLMENT_TOKEN='paapeos_enrol_x' sh"));
/// ```
#[must_use]
pub fn line(system: System, server: &str, scripts: &Scripts, action: Action<'_>) -> String {
    let server = server.trim_end_matches('/');
    match system {
        System::Linux | System::MacOs | System::Android => {
            let check = if system == System::MacOs {
                "shasum -a 256 -c"
            } else {
                "sha256sum -c"
            };
            let proto = if server.starts_with("https://") {
                " --proto '=https'"
            } else {
                ""
            };
            let run = match action {
                Action::Install { token } => format!(
                    "PAAPEOS_ENROLMENT_TOKEN={} sh \"$f\" --url {}",
                    sh_quote(token),
                    sh_quote(server)
                ),
                Action::Uninstall => "sh \"$f\" --uninstall".to_string(),
            };
            format!(
                " f=$(mktemp) && curl{proto} -fsSL -o \"$f\" {} && echo {}\"$f\" | {check} && {run}; rm -f \"$f\"",
                sh_quote(&format!("{server}/install")),
                sh_quote(&format!("{}  ", scripts.unix.sha256)),
            )
        }
        System::Windows => {
            let (set, run) = match action {
                Action::Install { token } => (
                    format!("$env:PAAPEOS_ENROLMENT_TOKEN = {}; ", ps_quote(token)),
                    format!("-Url {}", ps_quote(server)),
                ),
                Action::Uninstall => (String::new(), "-Uninstall".to_string()),
            };
            // The script is saved, checked and run in a directory of its own
            // under Program Files, where only administrators and the system
            // may write: a program of the signed-in user, which can write in
            // %TEMP% even when this PowerShell is elevated, cannot change it
            // between the check and the run (ADR 43).
            format!(
                "& {{ $ErrorActionPreference = 'Stop'; \
                 [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor 3072; \
                 $d = Join-Path $env:ProgramFiles ('paapeOS-install-' + [guid]::NewGuid()); New-Item -ItemType Directory $d | Out-Null; \
                 try {{ $f = Join-Path $d 'install.ps1'; \
                 Invoke-WebRequest -UseBasicParsing -Uri {} -OutFile $f; \
                 if ((Get-FileHash -Algorithm SHA256 $f).Hash -ne {}) {{ throw 'paapeos-install: the script does not match its checksum' }}; \
                 {set}powershell -NoProfile -ExecutionPolicy Bypass -File $f {run} }} \
                 finally {{ Remove-Item Env:\\PAAPEOS_ENROLMENT_TOKEN -ErrorAction SilentlyContinue; Remove-Item -Recurse -Force $d -ErrorAction SilentlyContinue }} }}",
                ps_quote(&format!("{server}/install.ps1")),
                ps_quote(&scripts.windows.sha256),
            )
        }
    }
}

/// The scripts of one version, read once and kept: a success for as long
/// as the server runs, a failure for a minute, and longer for the upgrade
/// of the machines the more often it repeats.
pub struct Installers {
    releases: Arc<dyn Releases>,
    version: String,
    clock: Arc<dyn Clock>,
    kept: Mutex<Option<Kept>>,
    /// Only one request reads the release at a time.
    reading: tokio::sync::Mutex<()>,
}

enum Kept {
    Scripts(Arc<Scripts>),
    Failed {
        error: ReleaseError,
        at: u64,
        /// How many reads failed in a row, this one included.
        times: usize,
    },
}

impl Installers {
    /// Scripts for `version`, from `releases`.
    #[must_use]
    pub fn new(releases: Arc<dyn Releases>, version: impl Into<String>) -> Installers {
        Installers {
            releases,
            version: version.into(),
            clock: Arc::new(SystemClock),
            kept: Mutex::new(None),
            reading: tokio::sync::Mutex::new(()),
        }
    }

    /// The same, telling the time with `clock`.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Installers {
        self.clock = clock;
        self
    }

    /// The version the scripts install.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    fn kept(&self) -> Option<Result<Arc<Scripts>, ReleaseError>> {
        let kept = self
            .kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match kept.as_ref()? {
            Kept::Scripts(scripts) => Some(Ok(scripts.clone())),
            Kept::Failed { error, at, .. }
                if self.clock.now_unix().saturating_sub(*at) < RETRY_AFTER =>
            {
                Some(Err(error.clone()))
            }
            Kept::Failed { .. } => None,
        }
    }

    /// How many reads failed in a row, and when the last one did.
    fn failures(&self) -> Option<(usize, u64)> {
        let kept = self
            .kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match kept.as_ref()? {
            Kept::Scripts(_) => None,
            Kept::Failed { at, times, .. } => Some((*times, *at)),
        }
    }

    /// The version, once its release passed the signature check. Until then
    /// `None`, and the release is read in the background: a heartbeat never
    /// waits for it. After a failure it is read again 1, 5, 15 and then
    /// every 60 minutes later.
    #[must_use]
    pub fn checked_version(self: &Arc<Self>) -> Option<&str> {
        if let Some(Ok(_)) = self.kept() {
            return Some(&self.version);
        }
        let waiting = self
            .failures()
            .is_some_and(|(times, at)| self.clock.now_unix().saturating_sub(at) < back_off(times));
        if !waiting && self.reading.try_lock().is_ok() {
            let installers = Arc::clone(self);
            // The outcome is kept, and a failure is logged there.
            tokio::spawn(async move { installers.scripts().await.map(drop) });
        }
        None
    }

    /// Both scripts, once the release is read and its signature checked.
    ///
    /// # Errors
    ///
    /// [`ReleaseError`] when the release cannot be read or is not trusted;
    /// then no script is served.
    pub async fn scripts(&self) -> Result<Arc<Scripts>, ReleaseError> {
        if let Some(kept) = self.kept() {
            return kept;
        }
        let _reading = self.reading.lock().await;
        if let Some(kept) = self.kept() {
            return kept;
        }
        let answer = self
            .releases
            .checked(&self.version)
            .await
            .map(|release| Arc::new(Scripts::new(release)));
        let kept = match &answer {
            Ok(scripts) => Kept::Scripts(scripts.clone()),
            Err(error) => {
                let times = self.failures().map_or(0, |(times, _)| times) + 1;
                // Said once per step of the wait, not at every try.
                if times <= BACK_OFF.len() {
                    let minutes = back_off(times) / 60;
                    tracing::warn!(%error, version = %self.version, "no install script: the release was not checked; upgrades try again in {minutes} min");
                }
                Kept::Failed {
                    error: error.clone(),
                    at: self.clock.now_unix(),
                    times,
                }
            }
        };
        *self
            .kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(kept);
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::pool::FileSum;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    fn release() -> CheckedRelease {
        let sum = |name: &str, digit: char| FileSum {
            name: name.into(),
            sha256: digit.to_string().repeat(64),
        };
        CheckedRelease {
            version: "1.2.3".into(),
            source: "https://mirror.example.org/paapeos".into(),
            signer: "https://example.org/workflow".into(),
            sums: vec![
                sum("paapeos-agent-1.2.3-x86_64-unknown-linux-musl.tar.gz", 'a'),
                sum("paapeos-agent-1.2.3-aarch64-apple-darwin.tar.gz", 'b'),
                sum("paapeos-agent-1.2.3-x86_64-pc-windows-msvc.zip", 'c'),
                sum("paapeos-agent-1.2.3-aarch64-linux-android.tar.gz", 'f'),
                sum("paapeos-1.2.3-x86_64-unknown-linux-musl.tar.gz", 'd'),
                sum("paaped-amd64", 'e'),
            ],
        }
    }

    #[test]
    fn templates_have_their_block() {
        for template in [UNIX_TEMPLATE, WINDOWS_TEMPLATE] {
            let begin = template.find(BEGIN).unwrap();
            assert!(template.find(END).unwrap() > begin);
            assert_eq!(template.matches(BEGIN).count(), 1);
            // Checked out with Windows line ends, the block would not be
            // found and the script would be served unfilled (.gitattributes).
            assert!(!template.contains('\r'), "a template has a carriage return");
        }
    }

    #[test]
    fn the_windows_lines_of_the_reference_and_of_ci_are_the_pages() {
        let scripts = Scripts::new(release());
        let with = |server: &str, token: &str, sum: &str, action: &str| {
            let action = if action == "install" {
                Action::Install { token }
            } else {
                Action::Uninstall
            };
            line(System::Windows, server, &scripts, action).replace(&scripts.windows.sha256, sum)
        };
        let reference = include_str!("../../../../docs/reference/install.md");
        assert!(reference.contains(&with(
            "https://paapeos.example.org",
            "<token>",
            "<sha256>",
            "install"
        )));
        let ci = include_str!("../../../../.github/workflows/ci.yml");
        assert!(ci.contains(&with("@URL@", "@TOKEN@", "@SUM@", "install")));
        assert!(ci.contains(&with("@URL@", "@TOKEN@", "@SUM@", "uninstall")));
    }

    #[test]
    fn the_unix_lines_of_the_reference_and_of_ci_are_the_pages() {
        let scripts = Scripts::new(release());
        let install = line(
            System::Linux,
            "https://paapeos.example.org",
            &scripts,
            Action::Install { token: "<token>" },
        )
        .replace(&scripts.unix.sha256, "<sha256>");
        let reference = include_str!("../../../../docs/reference/install.md");
        assert!(reference.contains(&install));
        // A phone's line is the Linux one, and the page says so.
        let android = line(
            System::Android,
            "https://paapeos.example.org",
            &scripts,
            Action::Install { token: "<token>" },
        )
        .replace(&scripts.unix.sha256, "<sha256>");
        assert_eq!(android, install);
        assert!(reference.contains("Android (Termux): the Linux line."));
        let ci = include_str!("../../../../.github/workflows/ci.yml");
        assert!(ci.contains("line=\" f=\\$(mktemp)"));
        assert!(ci.contains("uninstall=\" f=\\$(mktemp)"));
    }

    #[test]
    fn only_unix_lines_start_with_a_space_for_the_shell_history() {
        let scripts = Scripts::new(release());
        for system in [System::Linux, System::MacOs] {
            for action in [Action::Install { token: "secret" }, Action::Uninstall] {
                let text = line(system, "https://paapeos.example.org", &scripts, action);
                assert!(text.starts_with(' '), "{system:?}: {text}");
                assert!(!text.starts_with("  "), "{system:?}: one space only");
            }
        }
        for action in [Action::Install { token: "secret" }, Action::Uninstall] {
            let text = line(
                System::Windows,
                "https://paapeos.example.org",
                &scripts,
                action,
            );
            assert!(!text.starts_with(' '), "{text}");
        }
    }

    #[test]
    fn the_windows_script_unpacks_where_only_administrators_write() {
        let script = WINDOWS_TEMPLATE;
        assert!(script.contains("$under = $env:ProgramFiles"));
        // %TEMP% only for a dry run without an administrator.
        assert_eq!(script.matches("GetTempPath()").count(), 1);
        assert!(script
            .contains("if ($DryRun -and -not $elevated) { $under = [IO.Path]::GetTempPath() }"));
        // Closed to all but Administrators and SYSTEM before anything is
        // put in it, and removed whatever happens.
        let closed = script.find("Set-Acl -Path $work").unwrap();
        assert!(closed < script.find("Invoke-WebRequest").unwrap());
        assert!(script.contains("SetAccessRuleProtection($true, $false)"));
        assert!(script.contains("'S-1-5-32-544', 'S-1-5-18'"));
        assert!(script.contains("} finally {\n    Remove-Item -Recurse -Force -Path $work"));
    }

    #[test]
    fn each_script_carries_only_its_agents() {
        let scripts = Scripts::new(release());
        let unix = &scripts.unix.body;
        assert!(unix.starts_with("#!/bin/sh\n"));
        assert!(unix.contains("release_version='1.2.3'\n"));
        assert!(unix.contains("release_source='https://mirror.example.org/paapeos'\n"));
        assert!(unix.contains(&format!(
            "release_sums='{}  paapeos-agent-1.2.3-x86_64-unknown-linux-musl.tar.gz\n{}  paapeos-agent-1.2.3-aarch64-apple-darwin.tar.gz\n{}  paapeos-agent-1.2.3-aarch64-linux-android.tar.gz'\n",
            "a".repeat(64),
            "b".repeat(64),
            "f".repeat(64)
        )));
        assert!(!unix.contains(&"c".repeat(64)) && !unix.contains(&"d".repeat(64)));
        let windows = &scripts.windows.body;
        assert!(windows.contains(&format!(
            "$ReleaseSums = @(\n    '{}  paapeos-agent-1.2.3-x86_64-pc-windows-msvc.zip'\n)\n",
            "c".repeat(64)
        )));
        assert!(!windows.contains(&"a".repeat(64)));
        // The same release, the same bytes: the line's checksum holds.
        assert_eq!(Scripts::new(release()), scripts);
    }

    #[test]
    fn a_pre_release_fills_both_scripts_quoted() {
        let sum = |name: &str, digit: char| FileSum {
            name: name.into(),
            sha256: digit.to_string().repeat(64),
        };
        let scripts = Scripts::new(CheckedRelease {
            version: "1.0.0-rc.1".into(),
            source: "https://mirror.example.org/paapeos".into(),
            signer: "https://example.org/workflow".into(),
            sums: vec![
                sum(
                    "paapeos-agent-1.0.0-rc.1-x86_64-unknown-linux-musl.tar.gz",
                    'a',
                ),
                sum("paapeos-agent-1.0.0-rc.1-x86_64-pc-windows-msvc.zip", 'c'),
                sum("paapeos-agent-1.0.0~rc.1-1.x86_64.rpm", 'e'),
                sum("paapeos-agent_1.0.0~rc.1_amd64.deb", 'f'),
            ],
        });
        let unix = &scripts.unix.body;
        assert!(unix.contains("release_version='1.0.0-rc.1'\n"));
        assert!(unix.contains(&format!(
            "release_sums='{}  paapeos-agent-1.0.0-rc.1-x86_64-unknown-linux-musl.tar.gz'\n",
            "a".repeat(64)
        )));
        let windows = &scripts.windows.body;
        assert!(windows.contains("$ReleaseVersion = '1.0.0-rc.1'\n"));
        assert!(windows.contains(&format!(
            "    '{}  paapeos-agent-1.0.0-rc.1-x86_64-pc-windows-msvc.zip'\n",
            "c".repeat(64)
        )));
        // The packages are not the agent's archive, and stay out.
        assert!(!unix.contains('~') && !windows.contains('~'));
        // Were a `~` ever written, it would be between single quotes,
        // where neither shell expands it.
        assert_eq!(sh_quote("~rc.1"), "'~rc.1'");
        assert_eq!(ps_quote("~rc.1"), "'~rc.1'");
    }

    /// The script as a server serves it, run under a `uname` that says
    /// Android, with a `curl` that hands it a made-up release.
    #[cfg(unix)]
    #[test]
    fn on_android_the_script_asks_for_no_root_and_keeps_the_agent() {
        use std::os::unix::fs::PermissionsExt;
        use std::path::Path;
        use std::process::Command;

        fn program(path: &Path, text: &str) {
            std::fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let root = std::env::temp_dir().join(format!("paapeos-android-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (bin, prefix) = (root.join("bin"), root.join("usr"));
        let name = "paapeos-agent-1.2.3-aarch64-linux-android";
        for dir in [&bin, &prefix.join("bin"), &root.join(name)] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let calls = root.join("calls");
        program(
            &root.join(name).join("paapeos-agent"),
            &format!(
                "echo \"$0 $*\" >>{}",
                sh_quote(&calls.display().to_string())
            ),
        );
        let archive = root.join(format!("{name}.tar.gz"));
        assert!(Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&root)
            .arg(name)
            .status()
            .unwrap()
            .success());
        program(
            &bin.join("uname"),
            "case $1 in -o) echo Android ;; -s) echo Linux ;; -m) echo aarch64 ;; esac",
        );
        // `curl --proto P -fsSL -o FILE URL`
        program(
            &bin.join("curl"),
            &format!("cp {} \"$5\"", sh_quote(&archive.display().to_string())),
        );
        program(&bin.join("sudo"), "exit 9");
        let sha256 = Sha256::digest(std::fs::read(&archive).unwrap())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let scripts = Scripts::new(CheckedRelease {
            version: "1.2.3".into(),
            source: "https://mirror.example.org/paapeos".into(),
            signer: String::new(),
            sums: vec![FileSum {
                name: format!("{name}.tar.gz"),
                sha256,
            }],
        });
        let script = root.join("install.sh");
        std::fs::write(&script, &scripts.unix.body).unwrap();
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let run = |args: &[&str]| {
            let output = Command::new("sh")
                .arg(&script)
                .args(args)
                .env("PATH", &path)
                .env("PREFIX", &prefix)
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{args:?}: {said}");
            String::from_utf8(output.stdout).unwrap()
        };
        let kept = prefix.join("bin/paapeos-agent");

        // The help is the script's first comment, whole, and none of its code.
        let help = run(&["--help"]);
        assert!(help.starts_with("Installs the paapeOS agent"), "{help}");
        assert!(help.ends_with("paapeos-agent itself.\n"), "{help}");

        run(&["--url", "https://paapeos.example.org"]);
        assert!(kept.exists(), "the boot script names this file");
        assert_eq!(
            std::fs::read_to_string(&calls).unwrap(),
            format!(
                "{} install --url https://paapeos.example.org\n",
                kept.display()
            )
        );
        run(&["--uninstall"]);
        assert!(!kept.exists());
        assert!(std::fs::read_to_string(&calls)
            .unwrap()
            .ends_with("uninstall --purge\n"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn quotes_hold_whatever_they_carry() {
        assert_eq!(sh_quote("it's"), "'it'\\''s'");
        assert_eq!(ps_quote("it's"), "'it''s'");
        assert_eq!(ps_quote("it\u{2019}s"), "'it\u{2019}\u{2019}s'");
    }

    #[test]
    fn the_lines_check_the_script_and_keep_the_token_out_of_arguments() {
        let scripts = Scripts::new(release());
        let token = "paapeos_enrol_0123";
        let server = "https://paapeos.example.org/";
        let linux = line(System::Linux, server, &scripts, Action::Install { token });
        assert_eq!(
            linux,
            format!(
                " f=$(mktemp) && curl --proto '=https' -fsSL -o \"$f\" 'https://paapeos.example.org/install' && echo '{}  '\"$f\" | sha256sum -c && PAAPEOS_ENROLMENT_TOKEN='{token}' sh \"$f\" --url 'https://paapeos.example.org'; rm -f \"$f\"",
                scripts.unix.sha256
            )
        );
        let mac = line(
            System::MacOs,
            "http://192.0.2.10:8080",
            &scripts,
            Action::Uninstall,
        );
        assert!(mac.contains("| shasum -a 256 -c && sh \"$f\" --uninstall;"));
        assert!(!mac.contains("--proto") && !mac.contains("TOKEN"));
        let windows = line(System::Windows, server, &scripts, Action::Install { token });
        assert!(windows.contains(&format!("-ne '{}'", scripts.windows.sha256)));
        assert!(windows.contains(&format!(
            "$env:PAAPEOS_ENROLMENT_TOKEN = '{token}'; powershell"
        )));
        assert!(windows.contains("-File $f -Url 'https://paapeos.example.org' }"));
        // Saved, checked and run where only administrators write, and
        // removed with the token whatever happens.
        assert!(windows.contains("$d = Join-Path $env:ProgramFiles ("));
        assert!(windows.contains("$f = Join-Path $d 'install.ps1'"));
        assert!(!windows.contains("TEMP"));
        assert!(windows.contains("$ErrorActionPreference = 'Stop'"));
        assert!(windows.ends_with(
            "finally { Remove-Item Env:\\PAAPEOS_ENROLMENT_TOKEN -ErrorAction SilentlyContinue; Remove-Item -Recurse -Force $d -ErrorAction SilentlyContinue } }"
        ));
        // The token is never an argument of a program.
        for text in [&linux, &windows] {
            assert_eq!(text.matches(token).count(), 1);
            assert!(!text.contains(&format!("--token {token}")));
        }
    }

    struct Counting(AtomicUsize, Result<CheckedRelease, ReleaseError>);

    #[paapeos_core::async_trait]
    impl Releases for Counting {
        async fn checked(&self, version: &str) -> Result<CheckedRelease, ReleaseError> {
            assert_eq!(version, "1.2.3");
            self.0.fetch_add(1, Ordering::SeqCst);
            self.1.clone()
        }
    }

    #[tokio::test]
    async fn a_release_is_read_once() {
        let releases = Arc::new(Counting(AtomicUsize::new(0), Ok(release())));
        let installers = Installers::new(releases.clone(), "1.2.3");
        let first = installers.scripts().await.unwrap();
        let second = installers.scripts().await.unwrap();
        assert_eq!(first, second);
        assert_eq!(releases.0.load(Ordering::SeqCst), 1);

        let refused = Arc::new(Counting(
            AtomicUsize::new(0),
            Err(ReleaseError::NotTrusted("signed by someone else".into())),
        ));
        let installers = Installers::new(refused.clone(), "1.2.3");
        assert!(installers.scripts().await.is_err());
        assert!(installers.scripts().await.is_err());
        assert_eq!(refused.0.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn the_checked_version_is_read_in_the_background() {
        let releases = Arc::new(Counting(AtomicUsize::new(0), Ok(release())));
        let installers = Arc::new(Installers::new(releases.clone(), "1.2.3"));
        assert_eq!(installers.checked_version(), None, "not read yet");
        tokio::time::timeout(Duration::from_secs(10), async {
            while installers.checked_version().is_none() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the release is read without anybody asking for a script");
        assert_eq!(installers.checked_version(), Some("1.2.3"));
        assert_eq!(releases.0.load(Ordering::SeqCst), 1);
    }
}
