#![doc = include_str!("../README.md")]

pub mod actions;
pub mod app_dev;
pub mod app_index;
pub mod apps;
pub mod args;
pub mod commands;
pub mod comms;
pub mod config;
pub mod explain;
pub mod failure;
pub mod files;
pub mod files_write;
pub mod games;
pub mod home;
pub mod messages;
pub mod network;
pub mod packages;
pub mod parity;
pub mod people;
pub mod pool;
pub mod projects;
mod qr;
pub mod render;
pub mod security;
pub mod settings;
pub mod shell;
pub mod studio;
pub mod study;
pub mod text;
pub mod themes;
pub mod trust;
pub mod tui;
pub mod tv;
pub mod updates;
pub mod workload;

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

    /// The language the texts are in.
    #[must_use]
    pub fn lang(&self) -> Lang {
        self.lang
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

    /// The text for `count` things: `key.one` or `key.other`, with
    /// `{count}` filled in.
    #[must_use]
    pub fn count(&self, key: &str, count: u64) -> String {
        self.i18n.count(self.lang, key, count)
    }

    /// One line of what needs a person, in words, as every front end says it.
    #[must_use]
    pub fn attention_line(&self, line: &paapeos_core::attention::Line<'_>) -> String {
        line.text(&self.i18n, self.lang)
    }

    /// Why a reach cannot be applied, and what to do next.
    pub(crate) fn refusal(&self, refusal: &paapeos_core::exposure::enforce::Refusal) -> String {
        refusal.sentence(&self.i18n, self.lang)
    }

    /// Whether this language has its own text for `key`, without falling
    /// back to English.
    #[must_use]
    pub fn has(&self, key: &str) -> bool {
        self.i18n.has(self.lang, key)
    }
}

/// What to tell when this command is older than `server`, with how to update.
pub(crate) fn outdated_notice(texts: &Texts, server: &str) -> Option<String> {
    let own = env!("CARGO_PKG_VERSION");
    let own: paapeos_core::apps::Version = own.parse().ok()?;
    let theirs: paapeos_core::apps::Version = server.parse().ok()?;
    (own < theirs).then(|| {
        texts.fill(
            "cli.connect.older",
            &[("own", env!("CARGO_PKG_VERSION")), ("server", server)],
        )
    })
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
    /// The token given to sign in with is none the server knows.
    #[error("{0}")]
    NotRecognised(String),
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
    /// failed, 130 cancelled. A refusal of the machine pool is 3 when its
    /// policy does not allow the caller or the request, 4 when what it
    /// names does not exist, 6 otherwise (the pool is off, a state that
    /// does not allow it...).
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        use paapeos_core::api::pool::PoolRefusalKind;
        match self {
            CliError::Usage(_) => 2,
            CliError::NotRecognised(_) => 3,
            CliError::Client(ClientError::Device { status: 403, .. }) => 3,
            CliError::Client(ClientError::Device { status: 404, .. }) => 4,
            CliError::Client(ClientError::Unauthorized(_) | ClientError::Forbidden(_)) => 3,
            CliError::Client(ClientError::NotFound(_)) => 4,
            CliError::Client(ClientError::Action { body, .. }) => {
                use paapeos_core::api::actions::ErrorKind;
                match body.kind {
                    ErrorKind::Unauthorized | ErrorKind::Forbidden | ErrorKind::NotGranted => 3,
                    ErrorKind::NotFound | ErrorKind::UnknownAction => 4,
                    ErrorKind::Unavailable => 1,
                    _ => 6,
                }
            }
            CliError::Client(error) => match error.refusal() {
                Some(PoolRefusalKind::Policy | PoolRefusalKind::Enrolment) => 3,
                Some(PoolRefusalKind::NotFound) => 4,
                Some(_) => 6,
                None => match error {
                    ClientError::Unreachable(_) | ClientError::Timeout(_) => 5,
                    _ => 1,
                },
            },
            CliError::NotDone(_) => 6,
            CliError::Cancelled(_) => 130,
            CliError::OutputClosed => 0,
            _ => 1,
        }
    }

    /// The action catalog's error envelope, when the server sent one.
    #[must_use]
    pub fn envelope(&self) -> Option<&paapeos_core::api::actions::ErrorBody> {
        match self {
            CliError::Client(error) => error.envelope(),
            _ => None,
        }
    }

    /// A short name for `--json` output.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            CliError::Client(error) => error.kind(),
            CliError::Config(_) => "config",
            CliError::Usage(_) => "usage",
            CliError::NotRecognised(_) => "unauthorized",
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
    fn an_older_command_says_how_to_update() {
        let texts = Texts::new(Lang::En);
        let notice = outdated_notice(&texts, "9.0.0").unwrap();
        assert!(notice.contains("older than the server"), "{notice}");
        assert!(notice.contains("apt upgrade paapeos"), "{notice}");
        assert!(outdated_notice(&texts, "0.0.1").is_none());
    }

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
    fn an_envelope_gives_its_exit_code() {
        use paapeos_core::api::actions::{ErrorBody, ErrorKind};
        let error = |kind| {
            CliError::Client(ClientError::Action {
                status: 400,
                body: Box::new(ErrorBody::new(kind, "m")),
            })
        };
        assert_eq!(error(ErrorKind::Forbidden).exit_code(), 3);
        assert_eq!(error(ErrorKind::UnknownAction).exit_code(), 4);
        assert_eq!(error(ErrorKind::TooMany).exit_code(), 6);
        assert!(error(ErrorKind::TooMany).envelope().is_some());
    }

    #[test]
    fn errors_map_to_exit_codes() {
        let unauthorized = CliError::Client(ClientError::Unauthorized("x".into()));
        assert_eq!(unauthorized.exit_code(), 3);
        assert_eq!(unauthorized.kind(), "unauthorized");
        assert_eq!(CliError::NotDone("x".into()).exit_code(), 6);
        assert_eq!(CliError::Usage("x".into()).exit_code(), 2);
        let unreachable = CliError::Client(ClientError::Unreachable("x".into()));
        assert_eq!(unreachable.exit_code(), 5);
    }

    #[test]
    fn a_refusal_of_the_pool_says_whether_it_is_allowed_missing_or_refused() {
        use paapeos_core::api::pool::{PoolRefusal, PoolRefusalKind};
        let refused = |status: u16, kind: PoolRefusalKind| {
            CliError::Client(ClientError::Refused {
                status,
                refusal: PoolRefusal {
                    kind,
                    message: "why".into(),
                },
            })
            .exit_code()
        };
        assert_eq!(refused(403, PoolRefusalKind::Policy), 3);
        assert_eq!(refused(403, PoolRefusalKind::Enrolment), 3);
        assert_eq!(refused(404, PoolRefusalKind::NotFound), 4);
        assert_eq!(
            refused(404, PoolRefusalKind::Disabled),
            6,
            "the pool is off"
        );
        assert_eq!(refused(409, PoolRefusalKind::State), 6);
        assert_eq!(refused(400, PoolRefusalKind::Invalid), 6);
    }
}
