//! The `paapeos` command: a command line and a terminal interface for a
//! paapeOS server.
//!
//! Everything goes through [`paapeos_client`], so the command line shows what
//! the JSON API serves and nothing else. Module commands draw the same
//! screens as the web interface (`/api/v1/ui/{module}`) with [`render`];
//! `--json` prints the server's JSON as it came, which is the contract for
//! scripts and agents.
//!
//! See `docs/cli.md` for every command, `docs/TUI_DESIGN.md` for the
//! terminal interface and `docs/CLI_TUI_PARITY.md` for how each route of
//! the server is reached from here.

pub mod args;
pub mod commands;
pub mod config;
pub mod parity;
pub mod render;
pub mod text;
pub mod tui;

use paapeos_client::ClientError;
use paapeos_core::presentation::i18n::{I18n, Lang};
use std::sync::Arc;

/// Interface text in one language, from `locales/`.
#[derive(Debug, Clone)]
pub struct Texts {
    i18n: Arc<I18n>,
    /// The language.
    pub lang: Lang,
}

impl Texts {
    /// The texts of one language.
    ///
    /// # Panics
    ///
    /// Never in a build that passed its tests: the locale files are compiled
    /// in, and a test loads them.
    #[must_use]
    pub fn new(lang: Lang) -> Texts {
        Texts {
            i18n: Arc::new(I18n::load().expect("the built-in locale files are valid")),
            lang,
        }
    }

    /// One text.
    #[must_use]
    pub fn t(&self, key: &str) -> String {
        self.i18n.t(self.lang, key).to_string()
    }

    /// One text with its `{placeholders}` filled in.
    #[must_use]
    pub fn fill(&self, key: &str, values: &[(&str, &str)]) -> String {
        let mut text = self.t(key);
        for (name, value) in values {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }
}

/// Why a command did not finish.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CliError {
    /// The server or the connection to it.
    #[error(transparent)]
    Client(#[from] ClientError),
    /// The configuration file or the token.
    #[error(transparent)]
    Config(#[from] config::ConfigError),
    /// Something the command line cannot do as asked.
    #[error("{0}")]
    Usage(String),
    /// Writing the output or reading the terminal.
    #[error("{0}")]
    Io(String),
    /// The person said no.
    #[error("{0}")]
    Cancelled(String),
    /// The server recorded the action as refused or failed.
    #[error("{0}")]
    NotDone(String),
    /// Whoever read the output stopped reading (`paapeos status | head`).
    /// Not a failure: the command exits with 0.
    #[error("the output was closed")]
    OutputClosed,
}

impl CliError {
    /// The exit code: 1 any error, 2 usage, 3 not signed in or not allowed,
    /// 4 not found, 5 server unreachable or too slow, 6 action refused or
    /// failed, 130 cancelled.
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        match self {
            CliError::Usage(_) => 2,
            CliError::Client(ClientError::Unauthorized(_) | ClientError::Forbidden(_)) => 3,
            CliError::Client(ClientError::NotFound(_)) => 4,
            CliError::Client(ClientError::Unreachable(_) | ClientError::Timeout(_)) => 5,
            CliError::NotDone(_) => 6,
            CliError::Cancelled(_) => 130,
            CliError::OutputClosed => 0,
            _ => 1,
        }
    }

    /// A short name for `--json` output.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            CliError::Client(error) => error.kind(),
            CliError::Config(_) => "config",
            CliError::Usage(_) => "usage",
            CliError::Io(_) => "io",
            CliError::Cancelled(_) => "cancelled",
            CliError::NotDone(_) => "not_done",
            CliError::OutputClosed => "output_closed",
        }
    }
}

impl From<std::io::Error> for CliError {
    fn from(error: std::io::Error) -> Self {
        if error.kind() == std::io::ErrorKind::BrokenPipe {
            CliError::OutputClosed
        } else {
            CliError::Io(error.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_fill_their_placeholders() {
        let texts = Texts::new(Lang::En);
        assert_eq!(
            texts.fill("tui.updated", &[("seconds", "5")]),
            "updated 5s ago"
        );
        assert_eq!(Texts::new(Lang::Pt).t("tui.key.quit"), "sair");
    }

    #[test]
    fn errors_map_to_exit_codes() {
        let unauthorized = CliError::Client(ClientError::Unauthorized("x".into()));
        assert_eq!(unauthorized.exit_code(), 3);
        assert_eq!(unauthorized.kind(), "unauthorized");
        assert_eq!(CliError::NotDone("x".into()).exit_code(), 6);
        assert_eq!(CliError::Usage("x".into()).exit_code(), 2);
    }
}
