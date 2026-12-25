//! Signing in by device approval (ADR 12): the program asks for a code,
//! shows it with its QR code, a person approves it from a device where
//! they are signed in, and the program collects a credential of its own,
//! kept in the vault.
//!
//! [`start`] decides what the program does when it opens: the server needs
//! no sign-in, the vault already holds a credential the server accepts, or
//! it must sign in. A credential the server no longer accepts is forgotten
//! there.

use crate::vault::{Keeper, Kept};
use paapeos_client::approval;
pub use paapeos_client::approval::SignInError;
use paapeos_client::{Client, ClientConfig, ClientError};
use paapeos_core::presentation::i18n::{I18n, Lang};

/// The device's credential: shown by `Debug` as `<redacted>`, so it never
/// lands in a log or a panic message by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Credential(String);

impl Credential {
    /// Wraps a credential.
    #[must_use]
    pub fn new(credential: impl Into<String>) -> Credential {
        Credential(credential.into())
    }

    /// The credential itself, to send or keep.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Credential(<redacted>)")
    }
}

/// What the program does when it opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// The server needs no sign-in (open mode): open the shell as it is.
    Open,
    /// The vault holds a credential the server accepts.
    SignedIn {
        /// The credential, sent as a bearer token.
        credential: Credential,
        /// Who the server says it is, such as `owner/desktop`.
        name: String,
    },
    /// Nothing the server accepts: sign in by approval.
    SignIn,
}

/// A request waiting for a person's approval.
#[derive(Clone, PartialEq, Eq)]
pub struct Pending {
    /// The code a person compares and approves, such as `BCDF-GHJK`.
    pub user_code: String,
    /// Where a signed-in person approves it.
    pub verification_uri: String,
    /// The same address with the code in it, for a link or a QR code.
    pub verification_uri_complete: String,
    /// The QR code of `verification_uri_complete`, an SVG image drawn by
    /// the server, when it drew one.
    pub qr_svg: Option<String>,
    /// The digits whoever approves compares with this device's, as a person
    /// reads them (`47`, `482 913`); none from a server older than they are.
    pub verification: Option<String>,
    /// Seconds until the request expires.
    pub expires_in: u64,
    pub(crate) interval: u64,
    pub(crate) device_code: String,
}

impl std::fmt::Debug for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pending")
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

/// How the approval screen names this device: the program and its system,
/// such as `paapeOS desktop · linux`.
#[must_use]
pub fn device_name() -> String {
    format!("paapeOS desktop · {}", std::env::consts::OS)
}

/// What the program does when it opens, for the server `config` names.
///
/// # Errors
///
/// Any [`ClientError`] but [`ClientError::Unauthorized`]: the server could
/// not be asked. A credential kept in the vault is then kept, since the
/// server did not say it was revoked.
pub async fn start(config: &ClientConfig, keeper: &Keeper) -> Result<Start, ClientError> {
    let server = config.base().as_str();
    if let Some(credential) = keeper.load(server) {
        let client = Client::new(config.clone().with_token(credential.clone()))?;
        match client.whoami().await {
            Ok(me) if me.signed_in => {
                return Ok(Start::SignedIn {
                    credential: Credential::new(credential),
                    name: me.name.unwrap_or_default(),
                })
            }
            Ok(_) | Err(ClientError::Unauthorized(_)) => keeper.forget(server),
            Err(error) => return Err(error),
        }
    }
    match Client::new(config.clone())?.whoami().await {
        Ok(me) if me.mode == "open" => Ok(Start::Open),
        Ok(_) | Err(ClientError::Unauthorized(_)) => Ok(Start::SignIn),
        Err(error) => Err(error),
    }
}

/// How this device stands with the server after a request of the open shell
/// was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// As before: a single refusal may be a route the device may not call.
    /// Also when the server could not say.
    Same,
    /// The server no longer accepts the credential.
    Revoked,
    /// The server let everybody in, and now asks for a sign-in.
    AsksNow,
}

/// After a request was refused: asks the server how a device stands whose
/// shell was opened with `credential`, or with none on a server that let
/// everybody in. Such a server refuses actions too, so it is asked who this
/// is, without a credential, before anything is said.
///
/// # Errors
///
/// Any [`ClientError`] but [`ClientError::Unauthorized`]: the server could
/// not say.
pub async fn standing(
    config: &ClientConfig,
    credential: Option<&str>,
) -> Result<Standing, ClientError> {
    let config = match credential {
        Some(credential) => config.clone().with_token(credential.to_string()),
        None => config.clone(),
    };
    match (Client::new(config)?.whoami().await, credential) {
        (Ok(me), Some(_)) if me.signed_in => Ok(Standing::Same),
        (Ok(me), None) if me.mode == "open" => Ok(Standing::Same),
        (Ok(_) | Err(ClientError::Unauthorized(_)), Some(_)) => Ok(Standing::Revoked),
        (Ok(_) | Err(ClientError::Unauthorized(_)), None) => Ok(Standing::AsksNow),
        (Err(error), _) => Err(error),
    }
}

/// [`standing`], forgetting a credential the server no longer accepts. Only
/// that one: when the person signed in again while the server was asked,
/// the newer one stays, and nothing was revoked.
///
/// # Errors
///
/// Those of [`standing`]; the credential is kept.
pub async fn confirm_revoked(
    config: &ClientConfig,
    credential: Option<&Credential>,
    keeper: &Keeper,
) -> Result<Standing, ClientError> {
    let standing = standing(config, credential.map(Credential::expose)).await?;
    let server = config.base().as_str();
    if let (Standing::Revoked, Some(asked)) = (standing, credential) {
        match keeper.load(server) {
            Some(kept) if kept != asked.expose() => return Ok(Standing::Same),
            Some(_) => keeper.forget(server),
            None => {}
        }
    }
    Ok(standing)
}

/// What the server was told about a device that signed out. It forgets its
/// credential in any case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignedOut {
    /// The server no longer accepts the credential.
    Ended,
    /// The server lists no session of this device to end.
    Unlisted,
    /// The server could not be told, for this reason.
    Untold(String),
}

impl SignedOut {
    /// What a person still has to do, in `lang`, if anything.
    #[must_use]
    pub fn text(&self, i18n: &I18n, lang: Lang) -> Option<String> {
        match self {
            SignedOut::Ended => None,
            SignedOut::Unlisted => Some(i18n.t(lang, "desktop.signout.unlisted").to_string()),
            SignedOut::Untold(reason) => Some(
                i18n.t(lang, "desktop.signout.untold")
                    .replace("{reason}", reason),
            ),
        }
    }
}

/// Ends, on the server `config` names, the session of the device whose
/// credential it carries.
pub async fn end_session(config: ClientConfig) -> SignedOut {
    let ended = async {
        let client = Client::new(config)?;
        let paapeos_core::Section::Ready(sessions) = client.sessions().await?.sessions else {
            return Ok(false);
        };
        match sessions.iter().find(|session| session.current) {
            Some(own) => client.revoke_session(&own.id).await.map(|_| true),
            None => Ok(false),
        }
    };
    match ended.await {
        // Refused already: it was revoked, or has expired.
        Ok(true) | Err(ClientError::Unauthorized(_)) => SignedOut::Ended,
        Ok(false) => SignedOut::Unlisted,
        Err(error) => SignedOut::Untold(error.to_string()),
    }
}

/// Signs this device out of the server `config` names: ends its session there
/// when the server can be told, and forgets its credential here in any case.
/// `None` when there was no credential.
pub async fn sign_out(config: &ClientConfig, keeper: &Keeper) -> Option<SignedOut> {
    let server = config.base().as_str();
    let credential = keeper.load(server)?;
    let told = end_session(config.clone().with_token(credential)).await;
    keeper.forget(server);
    Some(told)
}

/// Asks the server for a code, as `device_name`.
///
/// # Errors
///
/// [`ClientError`] when the server cannot be asked or refuses (too many
/// requests, device sign-in not available).
pub async fn ask(client: &Client, device_name: &str) -> Result<Pending, ClientError> {
    ask_as(client, device_name, "").await
}

/// [`ask`] for the person who calls themselves `person`; nobody's name when
/// it is empty.
///
/// # Errors
///
/// As [`ask`].
pub async fn ask_as(
    client: &Client,
    device_name: &str,
    person: &str,
) -> Result<Pending, ClientError> {
    let asked = approval::ask_as(client, device_name, person).await?;
    Ok(Pending {
        verification: asked.verification(),
        user_code: asked.user_code,
        verification_uri: asked.verification_uri,
        verification_uri_complete: asked.verification_uri_complete,
        qr_svg: asked.qr_svg,
        expires_in: asked.expires_in,
        interval: asked.interval.max(1),
        device_code: asked.device_code,
    })
}

/// Waits for a person to approve `pending`, asking the server every
/// interval, and returns the credential.
///
/// # Errors
///
/// [`SignInError::Denied`], [`SignInError::Expired`], or
/// [`SignInError::Refused`] with the server's reason.
pub async fn wait(client: &Client, pending: &Pending) -> Result<Credential, SignInError> {
    approval::wait(
        client,
        &pending.device_code,
        pending.interval,
        pending.expires_in,
        tokio::time::sleep,
    )
    .await
    .map(|credential| Credential::new(credential.access_token))
}

/// Keeps the credential collected for the server `config` names.
#[must_use]
pub fn finish(config: &ClientConfig, keeper: &Keeper, credential: &Credential) -> Kept {
    keeper.store(config.base().as_str(), credential.expose())
}

#[cfg(test)]
mod tests;
