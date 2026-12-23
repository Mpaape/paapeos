//! What a command that did not get through to the server says besides its
//! failure ([`crate::failure`]): which server it asked, what is wrong with
//! the way there, and the command that repairs it.

use crate::config::Settings;
use crate::{CliError, Texts};
use paapeos_client::{Client, ClientError, Trouble};

/// What happened and what to do, for this server and this command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explained {
    /// What happened, in one line.
    pub line: String,
    /// What to run or do about it, when `line` does not say it.
    pub todo: Option<String>,
}

/// What to say about `error`, met at `url` by somebody who had a credential
/// (`signed`) or none: `None` when the failure says as much without knowing
/// the server.
#[must_use]
pub fn explained(texts: &Texts, url: &str, signed: bool, error: &ClientError) -> Option<Explained> {
    let about = |key: &str| texts.fill(key, &[("url", url)]);
    let (line, todo) = match error {
        ClientError::Unauthorized(_) => (
            about(if signed {
                "cli.connect.no_longer"
            } else {
                "cli.connect.not_signed_in"
            }),
            Some(about("cli.connect.login")),
        ),
        ClientError::Incompatible { server, .. } => (
            texts.fill(
                "connect.too_old",
                &[("own", env!("CARGO_PKG_VERSION")), ("server", server)],
            ),
            Some(texts.t("cli.connect.update")),
        ),
        _ => match error.trouble()? {
            trouble @ Trouble::UnknownAuthority => (
                about(trouble.key()),
                Some(about("cli.connect.know_authority")),
            ),
            // The failure's own words say it.
            Trouble::Away | Trouble::Restarting | Trouble::Elsewhere => return None,
            trouble => (about(trouble.key()), None),
        },
    };
    Some(Explained { line, todo })
}

/// [`explained`], and what only asking the server again tells: who may not do
/// this, that the two do not speak the same version, or that something else
/// answers at the address.
pub(crate) async fn error(
    settings: &Settings,
    texts: &Texts,
    error: &CliError,
) -> Option<Explained> {
    let CliError::Client(error) = error else {
        return None;
    };
    let url = settings.url.as_deref()?;
    let asked = || crate::commands::client(settings, texts).ok();
    match error {
        ClientError::Forbidden(_) => forbidden(texts, &asked()?).await,
        ClientError::Decode { .. } => match asked()?.compatibility().await {
            Err(old @ ClientError::Incompatible { .. }) => explained(texts, url, true, &old),
            Err(ClientError::Decode { .. }) => Some(Explained {
                line: texts.fill(Trouble::Elsewhere.key(), &[("url", url)]),
                todo: None,
            }),
            _ => None,
        },
        _ => explained(texts, url, settings.token.is_some(), error),
    }
}

async fn forbidden(texts: &Texts, client: &Client) -> Option<Explained> {
    let me = client.whoami().await.ok()?;
    let role = me.role?;
    Some(Explained {
        line: texts.fill(
            "cli.connect.may_not",
            &[("name", me.name.as_deref()?), ("role", &role)],
        ),
        todo: (role == "member").then(|| texts.t("cli.connect.members")),
    })
}
