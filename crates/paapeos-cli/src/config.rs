//! The user's configuration file and how it combines with the command line.
//!
//! The file is `config.toml` under `paapeos/` in the user's configuration
//! directory: `~/.config/paapeos/` on Linux (or `$XDG_CONFIG_HOME`),
//! `~/Library/Application Support/paapeos/` on macOS and
//! `%APPDATA%\paapeos\` on Windows.
//!
//! ```toml
//! url = "https://paapeos.homelab.example"
//! # One of these three; the first one set wins.
//! token = "paapeos_..."
//! token_file = "/run/secrets/paapeos-token"
//! token_cmd = "pass show homelab/paapeos"
//! ca_cert = "/etc/ssl/homelab-ca.pem"
//! timeout_seconds = 10
//! lang = "pt"
//! color = true
//! refresh_seconds = 15
//! mouse = false
//! theme = "tokyo-night"
//! motion = true
//!
//! [shell]                 # see `paapeos shell`
//! prompt = "paapeos"
//! ```

use crate::args::Global;
use paapeos_client::Url;
use paapeos_core::presentation::i18n::Lang;
use serde::{Deserialize, Serialize};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What went wrong reading the configuration or the token.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigError {
    /// The file exists but cannot be read or parsed.
    #[error("configuration file {path}: {message}")]
    File {
        /// The file.
        path: PathBuf,
        /// What is wrong.
        message: String,
    },
    /// The token file or command did not give a token.
    #[error("token: {0}")]
    Token(String),
    /// No configuration directory on this system, and no `--config`.
    #[error("no configuration directory: pass --config")]
    NoDirectory,
}

/// The keys of the configuration file. Every key is optional.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserConfig {
    /// The server's address.
    pub url: Option<String>,
    /// An API token.
    pub token: Option<String>,
    /// A file whose first line is the token.
    pub token_file: Option<PathBuf>,
    /// A command that prints the token.
    pub token_cmd: Option<String>,
    /// An extra certificate authority (PEM).
    pub ca_cert: Option<PathBuf>,
    /// Time limit for each request.
    pub timeout_seconds: Option<u64>,
    /// en, es or pt.
    pub lang: Option<String>,
    /// `false` turns colours off.
    pub color: Option<bool>,
    /// Seconds between refreshes in the terminal interface.
    pub refresh_seconds: Option<u64>,
    /// Whether the terminal interface uses the mouse.
    pub mouse: Option<bool>,
    /// The colour theme, as `paapeos theme` lists it.
    pub theme: Option<String>,
    /// `false` stops what moves in the terminal interface: a meter then
    /// goes to its new value at once.
    pub motion: Option<bool>,
    /// What `paapeos shell` sets up.
    #[serde(default, skip_serializing_if = "is_default")]
    pub shell: crate::shell::ShellConfig,
}

fn is_default(config: &crate::shell::ShellConfig) -> bool {
    *config == crate::shell::ShellConfig::default()
}

/// The default configuration file, if the system has a configuration directory.
#[must_use]
pub fn default_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("paapeos").join("config.toml"))
}

/// Where reports of failures wait on this system (ADR 60): `paapeos` in the
/// user's state directory, or in the local data directory of a system that
/// has none.
#[must_use]
pub fn default_state_dir() -> Option<PathBuf> {
    dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .map(|dir| dir.join("paapeos"))
}

/// The configuration file to use: `--config`, else the default.
///
/// # Errors
///
/// [`ConfigError::NoDirectory`] when there is neither.
pub fn path_of(global: &Global) -> Result<PathBuf, ConfigError> {
    global
        .config
        .clone()
        .or_else(default_path)
        .ok_or(ConfigError::NoDirectory)
}

impl UserConfig {
    /// Where the file says its server's credential is.
    #[must_use]
    pub fn token_source(&self) -> Option<TokenSource> {
        let literal = self.token.clone().map(TokenSource::Literal);
        literal
            .or_else(|| self.token_file.clone().map(TokenSource::File))
            .or_else(|| self.token_cmd.clone().map(TokenSource::Command))
    }

    /// Reads the file; a file that does not exist is an empty configuration.
    ///
    /// # Errors
    ///
    /// [`ConfigError::File`] when it exists but cannot be read or parsed.
    pub fn load(path: &Path) -> Result<UserConfig, ConfigError> {
        let config = UserConfig::parse(path)?;
        if config.token.is_some() {
            warn_if_others_can_read(path);
        }
        Ok(config)
    }

    /// [`UserConfig::load`], without the warning about who can read it.
    fn parse(path: &Path) -> Result<UserConfig, ConfigError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(UserConfig::default())
            }
            Err(error) => {
                return Err(ConfigError::File {
                    path: path.to_path_buf(),
                    message: error.to_string(),
                })
            }
        };
        toml::from_str(&text).map_err(|error| ConfigError::File {
            path: path.to_path_buf(),
            message: error.message().to_string(),
        })
    }
}

#[cfg(unix)]
fn warn_if_others_can_read(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(metadata) = std::fs::metadata(path) {
        if metadata.permissions().mode() & 0o077 != 0 {
            eprintln!(
                "warning: {} holds a token and others can read it; run chmod 600 on it",
                path.display()
            );
        }
    }
}

#[cfg(not(unix))]
fn warn_if_others_can_read(_path: &Path) {}

/// Where the token comes from, before it is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenSource {
    /// The token itself.
    Literal(String),
    /// A file whose first line is the token.
    File(PathBuf),
    /// A command that prints it.
    Command(String),
}

impl TokenSource {
    /// Reads the token.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Token`] when the file cannot be read, the command
    /// fails, or either gives nothing.
    pub fn read(&self) -> Result<String, ConfigError> {
        let token = match self {
            TokenSource::Literal(token) => token.clone(),
            TokenSource::File(path) => std::fs::read_to_string(path)
                .map_err(|error| {
                    ConfigError::Token(format!("cannot read {}: {error}", path.display()))
                })?
                .lines()
                .next()
                .unwrap_or_default()
                .to_string(),
            TokenSource::Command(command) => run_token_command(command)?,
        };
        let token = token.trim().to_string();
        if token.is_empty() {
            return Err(ConfigError::Token("the token is empty".into()));
        }
        Ok(token)
    }
}

/// Runs a command through the system shell and returns its first line.
fn run_token_command(command: &str) -> Result<String, ConfigError> {
    #[cfg(windows)]
    let mut process = {
        let mut process = std::process::Command::new("cmd");
        process.args(["/C", command]);
        process
    };
    #[cfg(not(windows))]
    let mut process = {
        let mut process = std::process::Command::new("sh");
        process.args(["-c", command]);
        process
    };
    let output = process
        .stdin(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|error| ConfigError::Token(format!("cannot run the token command: {error}")))?;
    if !output.status.success() {
        return Err(ConfigError::Token(format!(
            "the token command failed ({})",
            output.status
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or_default()
        .to_string())
}

/// Everything a command needs, from the command line, the environment and
/// the file, in that order.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The configuration file.
    pub path: PathBuf,
    /// What the file holds.
    pub file: UserConfig,
    /// The server's address, if any was given.
    pub url: Option<String>,
    /// Where the token comes from, if anywhere.
    pub token: Option<TokenSource>,
    /// An extra CA file.
    pub ca_cert: Option<PathBuf>,
    /// Time limit for each request.
    pub timeout: Duration,
    /// The language of text and screens.
    pub lang: Lang,
    /// Whether to colour the output.
    pub color: bool,
    /// Whether the output is a terminal that can hold a drawing: a pipe
    /// never gets one.
    pub terminal: bool,
    /// Whether to print JSON.
    pub json: bool,
    /// Where reports of failures wait.
    pub state_dir: Option<PathBuf>,
}

impl Settings {
    /// Combines the command line with the configuration file.
    ///
    /// # Errors
    ///
    /// Any [`ConfigError`] reading the file.
    pub fn resolve(global: &Global) -> Result<Settings, ConfigError> {
        let path = path_of(global)?;
        let file = UserConfig::load(&path)?;
        let env = Environment::current();
        Ok(Settings::combine(global, file, path, &env))
    }

    /// The settings to say why a command failed with: a file that cannot be
    /// read counts as empty, and what [`Settings::resolve`] warned about is
    /// not said again.
    #[must_use]
    pub fn for_an_error(global: &Global) -> Settings {
        let path = path_of(global).unwrap_or_default();
        let file = UserConfig::parse(&path).unwrap_or_default();
        Settings::combine(global, file, path, &Environment::current())
    }

    /// The pure part of [`Settings::resolve`].
    #[must_use]
    pub fn combine(
        global: &Global,
        file: UserConfig,
        path: PathBuf,
        env: &Environment,
    ) -> Settings {
        let url = global
            .url
            .as_deref()
            .or(file.url.as_deref())
            .map(with_scheme);
        // The credential the file keeps is for the server it names: a
        // mistyped address, or one left in the environment, never gets it.
        let theirs = match (&url, &file.url) {
            (Some(url), Some(own)) => same_server(url, &with_scheme(own)),
            _ => true,
        };
        let token = global
            .token
            .clone()
            .map(TokenSource::Literal)
            .or_else(|| global.token_file.clone().map(TokenSource::File))
            .or_else(|| global.token_cmd.clone().map(TokenSource::Command))
            .or_else(|| file.token_source().filter(|_| theirs));
        let lang = global
            .lang
            .or_else(|| file.lang.as_deref().and_then(Lang::parse))
            .or_else(|| env.lang.as_deref().and_then(Lang::parse))
            .unwrap_or(Lang::En);
        let color = !global.no_color
            && !env.no_color
            && !env.dumb_terminal
            && env.stdout_is_terminal
            && file.color.unwrap_or(true);
        Settings {
            url,
            ca_cert: global.ca_cert.clone().or_else(|| file.ca_cert.clone()),
            timeout: Duration::from_secs(
                global.timeout.or(file.timeout_seconds).unwrap_or(10).max(1),
            ),
            token,
            lang,
            color,
            terminal: env.stdout_is_terminal && !env.dumb_terminal,
            json: global.json,
            state_dir: global.state_dir.clone().or_else(default_state_dir),
            path,
            file,
        }
    }
}

/// `address` with `https://` when it has no scheme, as a person types it.
#[must_use]
pub fn with_scheme(address: &str) -> String {
    let address = address.trim();
    if address.is_empty() || address.contains("://") {
        address.to_string()
    } else {
        format!("https://{address}")
    }
}

/// Whether two addresses are of one server: the same scheme, host and port.
#[must_use]
pub fn same_server(one: &str, other: &str) -> bool {
    match (Url::parse(one), Url::parse(other)) {
        (Ok(one), Ok(other)) => one.origin() == other.origin(),
        _ => false,
    }
}

/// Whether what is sent to `url` crosses a network where others can read it:
/// plain `http` to another machine.
#[must_use]
pub fn in_clear(url: &Url) -> bool {
    let here = url.host_str().is_some_and(|host| {
        host.eq_ignore_ascii_case("localhost")
            || host
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|address| address.is_loopback())
    });
    url.scheme() == "http" && !here
}

/// Keeps `pem`, an authority a person compared, beside the configuration
/// file at `path`, under `name`. Returns where.
///
/// # Errors
///
/// [`ConfigError::File`] when it cannot be written.
pub fn keep_authority(path: &Path, name: &str, pem: &str) -> Result<PathBuf, ConfigError> {
    let kept = path.with_file_name(name);
    let fail = |error: std::io::Error| ConfigError::File {
        path: kept.clone(),
        message: error.to_string(),
    };
    if let Some(dir) = kept.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        create_private_dir(dir).map_err(fail)?;
    }
    write_private(&kept, pem.as_bytes()).map_err(fail)?;
    Ok(kept)
}

/// Writes into the configuration file what reaches the server a sign-in
/// spoke to: its address and, when one was given, the certificate authority
/// it answers with, so that the next command needs neither. The authority's
/// path is made absolute: the next command may run in another directory.
pub fn remember_server(table: &mut toml::Table, url: &str, ca_cert: Option<&Path>) {
    table.insert("url".into(), url.into());
    if let Some(path) = ca_cert {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        table.insert("ca_cert".into(), path.display().to_string().into());
    }
}

/// The language this system is set to, for a person: the terminal's
/// (`LC_ALL`, `LC_MESSAGES` or `LANG`, the first one set), else the system's
/// own, which Windows and programs opened from a menu have alone.
#[must_use]
pub fn system_language() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        .or_else(sys_locale::get_locale)
}

/// What the environment says about the terminal and the language.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Environment {
    /// `NO_COLOR` is set and not empty (<https://no-color.org>).
    pub no_color: bool,
    /// `TERM` is `dumb`.
    pub dumb_terminal: bool,
    /// Standard output is a terminal.
    pub stdout_is_terminal: bool,
    /// The person's language ([`system_language`]).
    pub lang: Option<String>,
}

impl Environment {
    /// The environment of this process.
    #[must_use]
    pub fn current() -> Environment {
        let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
        Environment {
            no_color: set("NO_COLOR"),
            dumb_terminal: std::env::var("TERM").is_ok_and(|term| term == "dumb"),
            stdout_is_terminal: std::io::stdout().is_terminal(),
            lang: system_language(),
        }
    }
}

/// Writes the configuration file, readable only by its owner on Unix, and
/// keeps every key it does not change.
///
/// # Errors
///
/// [`ConfigError::File`] when the directory or the file cannot be written.
pub fn update_file(path: &Path, change: impl FnOnce(&mut toml::Table)) -> Result<(), ConfigError> {
    let fail = |message: String| ConfigError::File {
        path: path.to_path_buf(),
        message,
    };
    let mut table: toml::Table = match std::fs::read_to_string(path) {
        Ok(text) => text
            .parse()
            .map_err(|e: toml::de::Error| fail(e.message().to_string()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => toml::Table::new(),
        Err(error) => return Err(fail(error.to_string())),
    };
    change(&mut table);
    let text = toml::to_string(&table).map_err(|e| fail(e.to_string()))?;
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        create_private_dir(dir).map_err(|e| fail(e.to_string()))?;
    }
    let temporary = path.with_extension("toml.new");
    write_private(&temporary, text.as_bytes()).map_err(|e| fail(e.to_string()))?;
    std::fs::rename(&temporary, path).map_err(|e| fail(e.to_string()))
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    if dir.is_dir() {
        return Ok(());
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    // A file that already existed keeps its mode with `open`: set it again.
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::Cli;
    use clap::Parser;

    fn global(args: &[&str]) -> Global {
        Cli::try_parse_from(
            ["paapeos"]
                .into_iter()
                .chain(args.iter().copied())
                .chain(["version"]),
        )
        .unwrap()
        .global
    }

    fn terminal() -> Environment {
        Environment {
            stdout_is_terminal: true,
            ..Environment::default()
        }
    }

    #[test]
    fn the_command_line_wins_over_the_file() {
        let file = UserConfig {
            url: Some("https://file.example".into()),
            token_cmd: Some("echo from-file".into()),
            lang: Some("es".into()),
            timeout_seconds: Some(3),
            ..UserConfig::default()
        };
        let settings = Settings::combine(
            &global(&["--url", "https://flag.example", "--token-file", "/t"]),
            file.clone(),
            PathBuf::from("c.toml"),
            &terminal(),
        );
        assert_eq!(settings.url.as_deref(), Some("https://flag.example"));
        assert_eq!(settings.token, Some(TokenSource::File("/t".into())));
        assert_eq!(settings.lang, Lang::Es);
        assert_eq!(settings.timeout, Duration::from_secs(3));

        let settings = Settings::combine(&global(&[]), file, PathBuf::from("c.toml"), &terminal());
        assert_eq!(settings.url.as_deref(), Some("https://file.example"));
        assert_eq!(
            settings.token,
            Some(TokenSource::Command("echo from-file".into()))
        );
    }

    #[test]
    fn colour_needs_a_terminal_and_no_reason_to_stay_plain() {
        let none = UserConfig::default();
        let path = PathBuf::from("c.toml");
        assert!(Settings::combine(&global(&[]), none.clone(), path.clone(), &terminal()).color);
        assert!(
            !Settings::combine(
                &global(&["--no-color"]),
                none.clone(),
                path.clone(),
                &terminal()
            )
            .color
        );
        let no_color = Environment {
            no_color: true,
            ..terminal()
        };
        assert!(!Settings::combine(&global(&[]), none.clone(), path.clone(), &no_color).color);
        let dumb = Environment {
            dumb_terminal: true,
            ..terminal()
        };
        assert!(!Settings::combine(&global(&[]), none.clone(), path.clone(), &dumb).color);
        let pipe = Environment::default();
        assert!(!Settings::combine(&global(&[]), none, path, &pipe).color);
    }

    #[test]
    fn the_language_falls_back_to_the_environment_then_english() {
        let env = Environment {
            lang: Some("pt_BR.UTF-8".into()),
            ..Environment::default()
        };
        let path = PathBuf::from("c.toml");
        assert_eq!(
            Settings::combine(&global(&[]), UserConfig::default(), path.clone(), &env).lang,
            Lang::Pt
        );
        assert_eq!(
            Settings::combine(
                &global(&[]),
                UserConfig::default(),
                path,
                &Environment::default()
            )
            .lang,
            Lang::En
        );
    }

    #[test]
    fn the_files_credential_goes_to_its_own_server_only() {
        let file = UserConfig {
            url: Some("https://paapeos.homelab.example".into()),
            token: Some("paapeos_kept".into()),
            ..UserConfig::default()
        };
        let with = |args: &[&str]| {
            let path = PathBuf::from("c.toml");
            Settings::combine(&global(args), file.clone(), path, &terminal())
        };
        let kept = Some(TokenSource::Literal("paapeos_kept".into()));
        assert_eq!(with(&[]).token, kept);
        for own in [
            "https://paapeos.homelab.example/",
            "https://PAAPEOS.homelab.example:443",
            "paapeos.homelab.example",
        ] {
            assert_eq!(with(&["--url", own]).token, kept, "{own}");
        }
        for other in [
            "http://paapeos.homelab.example",
            "https://paapeos.homelab.example:8443",
            "https://paapeos.homelab.exampel",
            "http://127.0.0.1:8080",
        ] {
            let settings = with(&["--url", other]);
            assert_eq!(settings.token, None, "{other}");
            assert_eq!(settings.url.as_deref(), Some(other));
        }
        // One given for this command goes where the command says.
        let given = with(&["--url", "http://127.0.0.1:8080", "--token", "paapeos_given"]);
        assert_eq!(
            given.token,
            Some(TokenSource::Literal("paapeos_given".into()))
        );
    }

    #[test]
    fn plain_http_to_another_machine_is_in_clear() {
        let clear = |url: &str| in_clear(&Url::parse(url).unwrap());
        assert!(clear("http://192.0.2.10:8080") && clear("http://paapeos.homelab.example"));
        assert!(!clear("https://192.0.2.10") && !clear("http://localhost:8080"));
        assert!(!clear("http://127.0.0.1:8080") && !clear("http://[::1]:8080"));
    }

    fn scratch(files: &tempfile::TempDir, name: &str) -> PathBuf {
        let dir = files
            .path()
            .join(format!("paapeos-cli-test-{}-{name}", std::process::id()));
        dir
    }

    #[test]
    fn the_file_is_written_privately_and_keeps_other_keys() {
        let files = tempfile::TempDir::with_prefix("paapeos-cli-").unwrap();
        let dir = scratch(&files, "write");
        let path = dir.join("paapeos").join("config.toml");
        update_file(&path, |table| {
            table.insert("lang".into(), "pt".into());
        })
        .unwrap();
        update_file(&path, |table| {
            table.insert("token".into(), "secret".into());
        })
        .unwrap();
        let config = UserConfig::load(&path).unwrap();
        assert_eq!(config.lang.as_deref(), Some("pt"));
        assert_eq!(config.token.as_deref(), Some("secret"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_missing_file_is_empty_and_a_bad_one_is_named() {
        let files = tempfile::TempDir::with_prefix("paapeos-cli-").unwrap();
        let dir = scratch(&files, "bad");
        assert_eq!(
            UserConfig::load(&dir.join("none.toml")).unwrap(),
            UserConfig::default()
        );
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("bad.toml");
        std::fs::write(&bad, "colour = true\n").unwrap();
        let error = UserConfig::load(&bad).unwrap_err().to_string();
        assert!(error.contains("bad.toml"), "{error}");
    }

    #[test]
    fn a_token_is_read_from_a_file_or_a_command() {
        let files = tempfile::TempDir::with_prefix("paapeos-cli-").unwrap();
        let dir = scratch(&files, "token");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("token");
        std::fs::write(&file, "  from-file \nsecond line\n").unwrap();
        assert_eq!(TokenSource::File(file).read().unwrap(), "from-file");
        assert_eq!(
            TokenSource::Command("echo from-command".into())
                .read()
                .unwrap(),
            "from-command"
        );
        assert!(TokenSource::Command("exit 3".into()).read().is_err());
        assert!(TokenSource::Literal("  ".into()).read().is_err());
    }
}
