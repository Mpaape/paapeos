//! The program's options and configuration: the command line, then the
//! environment, then the configuration file of the `paapeos` command
//! (`config.toml` under `paapeos/` in the user's configuration directory),
//! read and written as that command does.
//!
//! The program writes only `url` and `ca_cert` in that file: which server,
//! and the house's own certificate authority once a person compared it. What it
//! keeps of its own (the window's place) goes in `desktop.toml` beside it,
//! so the command never meets a key it does not know.

use clap::{Parser, Subcommand};
pub use paapeos_cli::config::UserConfig;
use paapeos_cli::config::{
    default_path, in_clear, keep_authority, remember_server, system_language, update_file,
    with_scheme, ConfigError,
};
use paapeos_cli::trust::store::Authority;
use paapeos_client::{ClientConfig, Url};
use paapeos_core::presentation::i18n::{I18n, Lang};
use std::path::PathBuf;
use std::time::Duration;

/// The command line of `paapeos-desktop`.
#[derive(Debug, Clone, Parser)]
#[command(
    name = "paapeos-desktop",
    version,
    about = "paapeOS in a window of its own: the visual shell, signed in by device approval."
)]
pub struct Options {
    /// What to do; without one, open paapeOS.
    #[command(subcommand)]
    pub command: Option<Command>,
    /// The server's address, such as `https://paapeos.homelab.example`
    /// [default: `url` in the configuration file, else asked on the first run].
    #[arg(long, global = true, env = "PAAPEOS_URL", value_name = "URL")]
    pub url: Option<String>,
    /// An extra certificate authority (PEM) to trust, such as an internal CA.
    #[arg(long, global = true, env = "PAAPEOS_CA_CERT", value_name = "PATH")]
    pub ca_cert: Option<PathBuf>,
    /// The configuration file [default: the `paapeos` command's, config.toml
    /// in the user's configuration directory, under paapeos/].
    #[arg(long, global = true, env = "PAAPEOS_CONFIG", value_name = "PATH")]
    pub config: Option<PathBuf>,
    /// Where the web views keep their data [default: `paapeos-desktop`
    /// in the user's local data directory].
    #[arg(long, global = true, env = "PAAPEOS_DESKTOP_DATA", value_name = "PATH")]
    pub data_dir: Option<PathBuf>,
    /// Open in full screen, whatever was remembered.
    #[arg(long)]
    pub fullscreen: bool,
}

/// What `paapeos-desktop` can do besides opening paapeOS.
#[derive(Debug, Clone, PartialEq, Eq, Subcommand)]
pub enum Command {
    /// Add paapeOS to this system's menu (for the person running it).
    Install,
    /// Remove what `install` added.
    Uninstall,
    /// Forget this device's credential for the server.
    SignOut,
    /// Write the program's icon as a Windows icon file, for the installer.
    #[command(hide = true)]
    Icon {
        /// Where to write it.
        file: PathBuf,
    },
}

/// What the program runs with.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The configuration file.
    pub path: PathBuf,
    /// The server's address, if any was given.
    pub url: Option<String>,
    /// An extra certificate authority (PEM).
    pub ca_cert: Option<PathBuf>,
    /// Time limit for each request.
    pub timeout: Duration,
    /// Where the web views keep their data, when not the default.
    pub data_dir: Option<PathBuf>,
    /// The language the file asks for, when it does.
    pub lang: Option<Lang>,
}

impl Settings {
    /// Combines the command line and the environment with the file.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] when the file exists but cannot be read, or the
    /// system has no configuration directory and no `--config` was given.
    pub fn resolve(options: &Options) -> Result<Settings, ConfigError> {
        let path = options
            .config
            .clone()
            .or_else(default_path)
            .ok_or(ConfigError::NoDirectory)?;
        let file = UserConfig::load(&path)?;
        Ok(Settings::combine(options, file, path))
    }

    /// The pure part of [`Settings::resolve`].
    #[must_use]
    pub fn combine(options: &Options, file: UserConfig, path: PathBuf) -> Settings {
        Settings {
            url: options.url.clone().or(file.url),
            ca_cert: options.ca_cert.clone().or(file.ca_cert),
            timeout: Duration::from_secs(file.timeout_seconds.unwrap_or(10).max(1)),
            data_dir: options.data_dir.clone(),
            lang: file.lang.as_deref().and_then(Lang::parse),
            path,
        }
    }

    /// The folder the web views keep their data under: `--data-dir` as it
    /// is, else `paapeos-desktop` in the user's local data directory;
    /// `None` when the system names none.
    #[must_use]
    pub fn profiles(&self) -> Option<PathBuf> {
        match &self.data_dir {
            Some(dir) => Some(dir.clone()),
            None => crate::profile::root(crate::profile::local_data_dir()),
        }
    }

    /// Where the window's place is kept: `desktop.toml` beside the
    /// configuration file.
    #[must_use]
    pub fn window_file(&self) -> PathBuf {
        self.path.with_file_name("desktop.toml")
    }

    /// The language to speak: the file's, as the command does, else the one
    /// this system is set to.
    #[must_use]
    pub fn language(&self) -> Lang {
        self.lang
            .or_else(|| system_language().as_deref().and_then(Lang::parse))
            .unwrap_or(Lang::En)
    }

    /// Writes `url` in the configuration file, with the certificate
    /// authority it was reached with when there is one, keeping every other
    /// key: the next opening, from the menu, needs no option.
    ///
    /// # Errors
    ///
    /// [`ConfigError::File`] when the file cannot be written.
    pub fn remember_url(&self, url: &str) -> Result<(), ConfigError> {
        update_file(&self.path, |table| {
            remember_server(table, url, self.ca_cert.as_deref());
        })
    }

    /// Trusts `authority`, whose fingerprint a person compared, for the
    /// server at `url`, now and at the next opening.
    ///
    /// # Errors
    ///
    /// [`ConfigError::File`] when it cannot be kept.
    pub fn trust(&mut self, url: &str, authority: &Authority) -> Result<(), ConfigError> {
        let kept = keep_authority(&self.path, &authority.file_name(), &authority.pem)?;
        self.ca_cert = Some(kept);
        self.remember_url(url)
    }

    /// How to reach the server at `url`, trusting the extra certificate
    /// authority when one is set.
    ///
    /// # Errors
    ///
    /// [`ConfigError::File`] naming the certificate authority when it
    /// cannot be read; [`ConfigError::Token`] is never returned. An address
    /// that is not `https`, or `http` on this machine, is
    /// [`ConfigError::File`] naming the configuration file. An address on
    /// this machine is reached directly, never through a proxy.
    pub fn client_config(&self, url: &str) -> Result<ClientConfig, ConfigError> {
        let mut config = ClientConfig::new(url)
            .map_err(|error| ConfigError::File {
                path: self.path.clone(),
                message: error.to_string(),
            })?
            .with_timeout(self.timeout);
        check_transport(config.base()).map_err(|refused| ConfigError::File {
            path: self.path.clone(),
            message: format!("{}: {refused}", config.base()),
        })?;
        if is_loopback(config.base()) {
            config = config.system_proxy(false);
        }
        if let Some(ca) = &self.ca_cert {
            let pem = std::fs::read(ca).map_err(|error| ConfigError::File {
                path: ca.clone(),
                message: format!("cannot read the certificate authority: {error}"),
            })?;
            config = config.extra_ca_pem(pem);
        }
        Ok(config)
    }
}

/// Why an address is not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    /// It is not the address of a server.
    #[error("not the address of a server")]
    Address,
    /// Plain `http` to another machine: the device's credential, the device
    /// code and the shell would cross the network in clear.
    #[error("plain http: the device's credential would cross the network in clear; give the server's https:// address")]
    Insecure,
}

impl Refused {
    /// What to say of `typed`, refused for this.
    #[must_use]
    pub fn text(self, i18n: &I18n, lang: Lang, typed: &str) -> String {
        match self {
            Refused::Address => i18n
                .t(lang, "connect.address")
                .replace("{url}", typed.trim()),
            Refused::Insecure => i18n.t(lang, "android.refused.https").to_string(),
        }
    }
}

/// The server's address as a person typed it on the first run: `https://`
/// when no scheme is given, and checked as the client checks it.
///
/// # Errors
///
/// [`Refused`] when it is not an `https` address with a host (or `http` on
/// this machine), or carries a user name or password.
///
/// # Examples
///
/// ```
/// use paapeos_desktop::config::typed_address;
///
/// assert_eq!(
///     typed_address("paapeos.homelab.example").as_deref(),
///     Ok("https://paapeos.homelab.example/"),
/// );
/// ```
pub fn typed_address(text: &str) -> Result<String, Refused> {
    let config = ClientConfig::new(&with_scheme(text)).map_err(|_| Refused::Address)?;
    check_transport(config.base())?;
    Ok(config.base().to_string())
}

/// Whether `url` names this machine: `localhost`, `127.0.0.0/8` or `::1`.
#[must_use]
pub fn is_loopback(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    match bare.parse::<std::net::IpAddr>() {
        Ok(address) => address.is_loopback(),
        Err(_) => host.eq_ignore_ascii_case("localhost"),
    }
}

/// Refuses plain `http` to another machine.
///
/// # Errors
///
/// [`Refused::Insecure`].
pub fn check_transport(url: &Url) -> Result<(), Refused> {
    if in_clear(url) {
        return Err(Refused::Insecure);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
