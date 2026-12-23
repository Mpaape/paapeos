//! What a person at a terminal is told when a command does not get through:
//! what happened, in their language, and the command that repairs it. The
//! server's and the libraries' own words are for programs (`--json`) and
//! come second here.

use crate::config::Settings;
use crate::{CliError, Texts};
use paapeos_client::{Client, ClientError, Trouble};

/// What to say about `error`, met at `url` by somebody who had a credential
/// (`signed`) or none: `None` when its own words are as good.
#[must_use]
pub fn sentence(texts: &Texts, url: &str, signed: bool, error: &ClientError) -> Option<String> {
    let about = |key: &str| texts.fill(key, &[("url", url)]);
    match error {
        ClientError::Unauthorized(_) => Some(about(if signed {
            "cli.connect.no_longer"
        } else {
            "cli.connect.not_signed_in"
        })),
        ClientError::Incompatible { server, .. } => Some(texts.fill(
            "connect.too_old",
            &[("own", env!("CARGO_PKG_VERSION")), ("server", server)],
        )),
        _ => {
            let trouble = error.trouble()?;
            let said = about(trouble.key());
            Some(match trouble {
                Trouble::UnknownAuthority => {
                    format!("{said}\n{}", about("cli.connect.know_authority"))
                }
                _ => said,
            })
        }
    }
}

/// [`sentence`], and what only asking the server again tells: who may not do
/// this, or that the two speak different versions. The technical reason goes
/// on a line of its own.
pub(crate) async fn error(settings: &Settings, texts: &Texts, error: &CliError) -> Option<String> {
    let CliError::Client(error) = error else {
        return None;
    };
    let url = settings.url.as_deref()?;
    let asked = || crate::commands::client(settings, texts).ok();
    let said = match error {
        ClientError::Forbidden(_) => forbidden(texts, &asked()?).await?,
        ClientError::Decode { .. } => match asked()?.compatibility().await {
            Err(old @ ClientError::Incompatible { .. }) => sentence(texts, url, true, &old)?,
            // The server is what it should be: what did not fit is the reason.
            Ok(_) => return None,
            Err(_) => sentence(texts, url, true, error)?,
        },
        _ => sentence(texts, url, settings.token.is_some(), error)?,
    };
    // Who is not signed in needs no reason: the sentence is all of it.
    Some(match error {
        ClientError::Unauthorized(_) => said,
        _ => format!("{said}\n  ({error})"),
    })
}

async fn forbidden(texts: &Texts, client: &Client) -> Option<String> {
    let me = client.whoami().await.ok()?;
    let role = me.role?;
    let mut said = texts.fill(
        "cli.connect.may_not",
        &[("name", me.name.as_deref()?), ("role", &role)],
    );
    if role == "member" {
        said.push('\n');
        said.push_str(&texts.t("cli.connect.members"));
    }
    Some(said)
}
