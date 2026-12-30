//! Signing in, with a name and a password (ADR 89) or by device approval
//! (ADR 12): then the program asks for a code, shows it with its QR code, and
//! a person approves it from a device where they are signed in. Either way
//! the program gets a credential of its own, kept in the vault.
//!
//! [`start`] decides what the program does when it opens: the server needs
//! no sign-in, the vault already holds a credential the server accepts, or
//! it must sign in. A credential the server no longer accepts is forgotten
//! there.

use crate::links::{entrance, DeclaredApp};
use crate::vault::{Keeper, Kept};
use paapeos_client::approval;
pub use paapeos_client::approval::SignInError;
use paapeos_client::{Client, ClientConfig, ClientError, PasswordAnswer, Url};
use paapeos_core::contract::feature;
use paapeos_core::model::time::now_unix;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::session::{
    ApplicationSignIn, CodeSignIn, DeviceAuthorization, PasswordRefusal, PasswordRefusalBody,
    PasswordSignIn, CODE_WAITS_FOR,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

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
    /// Nothing the server accepts: sign in.
    SignIn {
        /// With a name and a password; by approval where the server takes
        /// none ([`takes_password`]).
        password: bool,
    },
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

impl From<DeviceAuthorization> for Pending {
    fn from(asked: DeviceAuthorization) -> Pending {
        Pending {
            verification: asked.verification(),
            user_code: asked.user_code,
            verification_uri: asked.verification_uri,
            verification_uri_complete: asked.verification_uri_complete,
            qr_svg: asked.qr_svg,
            expires_in: asked.expires_in,
            interval: asked.interval.max(1),
            device_code: asked.device_code,
        }
    }
}

/// A request as a vault keeps it.
#[derive(Serialize, Deserialize)]
struct Stored {
    /// When it expires, in seconds since 1970.
    until: u64,
    asked: DeviceAuthorization,
}

impl Pending {
    /// This request as text without a space, for the vault of a device that
    /// ends applications by itself: the next start goes on with it
    /// ([`Pending::restore`]). It holds the secret that collects the
    /// credential. `now` is in seconds since 1970.
    #[must_use]
    pub fn stored(&self, now: u64) -> String {
        let stored = Stored {
            until: now.saturating_add(self.expires_in),
            asked: DeviceAuthorization {
                device_code: self.device_code.clone(),
                user_code: self.user_code.clone(),
                verification_code: self.verification.as_ref().map(|code| code.replace(' ', "")),
                verification_uri: self.verification_uri.clone(),
                verification_uri_complete: self.verification_uri_complete.clone(),
                expires_in: self.expires_in,
                interval: self.interval,
                qr_svg: None,
            },
        };
        serde_json::to_string(&stored).unwrap_or_default()
    }

    /// The request that `text` holds, with the time it has left at `now`.
    /// `None` when that is over, and for any other text.
    #[must_use]
    pub fn restore(text: &str, now: u64) -> Option<Pending> {
        let Stored { until, asked } = serde_json::from_str(text).ok()?;
        let left = until.checked_sub(now).filter(|left| *left > 0)?;
        // A clock that was set back gives no more time than there was.
        let expires_in = left.min(asked.expires_in);
        Some(Pending {
            expires_in,
            ..asked.into()
        })
    }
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
    let client = Client::new(config.clone())?;
    match client.whoami().await {
        Ok(me) if me.mode == "open" => Ok(Start::Open),
        Ok(_) | Err(ClientError::Unauthorized(_)) => Ok(Start::SignIn {
            password: takes_password(&client).await?,
        }),
        Err(error) => Err(error),
    }
}

/// Whether the server of `client` takes a name and a password: it says so
/// while some user of it has one (ADR 89). An older server does not, nor one
/// this program does not fit.
///
/// # Errors
///
/// The [`ClientError`] of a server that did not answer.
pub async fn takes_password(client: &Client) -> Result<bool, ClientError> {
    match client.require(feature::PASSWORD).await {
        Ok(_) => Ok(true),
        Err(error) if error.failure().is_some_and(|(kind, _)| kind.recovers()) => Err(error),
        Err(_) => Ok(false),
    }
}

/// What the server says of a name and a password it did not take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// They are not those of a user. Which of the two is wrong is not said.
    Wrong,
    /// Too many attempts.
    TooMany {
        /// Seconds until the next one.
        wait: u64,
    },
    /// They were right, and the sign-in ended before its code was: they are
    /// typed again (ADR 90).
    Over,
}

/// How long to wait, as a page says it.
fn minutes(wait: u64) -> String {
    format!("{} min", wait.div_ceil(60).max(1))
}

impl Refused {
    /// It in a sentence, for the page that asks for them.
    #[must_use]
    pub fn text(self, i18n: &I18n, lang: Lang) -> String {
        match self {
            Refused::Wrong => i18n.t(lang, "auth.wrong_password").to_string(),
            Refused::TooMany { wait } => i18n
                .t(lang, "auth.too_many_attempts")
                .replace("{wait}", &minutes(wait)),
            Refused::Over => i18n.t(lang, "second.over").to_string(),
        }
    }
}

/// A sign-in whose name and password were right, and whose user has a second
/// factor: a code is asked too (ADR 90). `Debug` does not show its ticket.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsksCode {
    /// The name that was typed.
    pub name: String,
    /// What names the sign-in to the server.
    ticket: String,
    /// When it is over, in seconds since 1970.
    until: u64,
}

impl AsksCode {
    /// The sign-in of `name` that the server calls `ticket`, begun at `now`,
    /// in seconds since 1970.
    #[must_use]
    pub fn new(name: impl Into<String>, ticket: impl Into<String>, now: u64) -> AsksCode {
        AsksCode {
            name: name.into(),
            ticket: ticket.into(),
            until: now.saturating_add(CODE_WAITS_FOR),
        }
    }

    /// It as text, for the vault of a device that ends applications by
    /// itself: whoever leaves for the authenticator app on the same telephone
    /// comes back to the page of the code ([`AsksCode::restore`]). The ticket
    /// opens nothing without a code.
    #[must_use]
    pub fn stored(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// The sign-in that `text` holds, while it is not over at `now`.
    #[must_use]
    pub fn restore(text: &str, now: u64) -> Option<AsksCode> {
        let kept: AsksCode = serde_json::from_str(text).ok()?;
        // A clock that was set back gives no more time than there was.
        (now < kept.until && kept.until <= now.saturating_add(CODE_WAITS_FOR)).then_some(kept)
    }
}

impl std::fmt::Debug for AsksCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AsksCode")
            .field("name", &self.name)
            .field("until", &self.until)
            .finish_non_exhaustive()
    }
}

/// A code as it was typed. `Debug` does not show it.
#[derive(Clone, PartialEq, Eq)]
pub struct TypedCode(pub String);

impl std::fmt::Debug for TypedCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TypedCode(<redacted>)")
    }
}

/// What the server says of a code it did not take: another one may be typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeRefused {
    /// It is not right, or was used before.
    Wrong,
    /// Too many attempts.
    TooMany {
        /// Seconds until the next one.
        wait: u64,
    },
}

impl CodeRefused {
    /// It in a sentence, for the page of an app's code or of a `recovery`
    /// code.
    #[must_use]
    pub fn text(self, recovery: bool, i18n: &I18n, lang: Lang) -> String {
        match self {
            CodeRefused::Wrong if recovery => i18n.t(lang, "second.wrong_recovery").to_string(),
            CodeRefused::Wrong => i18n.t(lang, "second.wrong").to_string(),
            CodeRefused::TooMany { wait } => Refused::TooMany { wait }.text(i18n, lang),
        }
    }
}

/// Why a code brought no credential.
#[derive(Debug, thiserror::Error)]
pub enum CodeError {
    /// The server did not take it: it is asked for again.
    #[error("the server did not take the code")]
    Refused(CodeRefused),
    /// The sign-in is over: the name and the password are asked for again.
    #[error("the sign-in is over")]
    Over,
    /// The server could not be asked, or cannot sign anybody in now.
    #[error(transparent)]
    Client(#[from] ClientError),
}

/// Why a name and a password brought no credential.
#[derive(Debug, thiserror::Error)]
pub enum PasswordError {
    /// The server did not take them: they are asked for again.
    #[error("the server did not take the name and the password")]
    Refused(Refused),
    /// They are right, and a code is asked too: [`with_code`] sends it.
    #[error("the server asks for a code of the authenticator app")]
    AsksCode(AsksCode),
    /// No user of the server has a password any more.
    #[error("no user of this server has a password")]
    NotOffered,
    /// The server could not be asked, or cannot sign anybody in now.
    #[error(transparent)]
    Client(#[from] ClientError),
}

/// How long the answer to a password may take. The server checks two at a
/// time, and has others wait ten seconds for their turn before it tells them
/// to come back.
const PASSWORD_TIMEOUT: Duration = Duration::from_secs(20);

/// Signs in to the server `config` names with the name and the password in
/// `ask`, which is dropped once it was sent, and returns the credential of
/// this device.
///
/// # Errors
///
/// [`PasswordError`]; none of them says what was typed.
pub async fn with_password(
    config: &ClientConfig,
    ask: PasswordSignIn,
) -> Result<Credential, PasswordError> {
    let client = Client::new(config.clone().with_timeout(PASSWORD_TIMEOUT))?;
    let answer = client.sign_in_with_password(&ask).await;
    let name = ask.name.clone();
    drop(ask);
    let refusal = match answer? {
        PasswordAnswer::SignedIn(credential) => {
            return Ok(Credential::new(credential.access_token));
        }
        PasswordAnswer::Refused(refusal) => refusal,
    };
    Err(match (refusal.error, refusal.ticket.as_deref()) {
        (PasswordRefusal::SecondFactor, Some(ticket)) => {
            PasswordError::AsksCode(AsksCode::new(name, ticket, now_unix()))
        }
        (PasswordRefusal::WrongPassword, _) => PasswordError::Refused(Refused::Wrong),
        (PasswordRefusal::TooManyAttempts, _) => PasswordError::Refused(Refused::TooMany {
            wait: refusal.retry_after.unwrap_or(60),
        }),
        (PasswordRefusal::NotOffered, _) => PasswordError::NotOffered,
        _ => unanswered("/api/v1/session/password", refusal).into(),
    })
}

/// Signs in with the `code` typed for the sign-in `asks`, as
/// [`with_password`] does where no code is asked.
///
/// # Errors
///
/// [`CodeError`]; none of them says what was typed.
pub async fn with_code(
    config: &ClientConfig,
    asks: &AsksCode,
    code: TypedCode,
) -> Result<Credential, CodeError> {
    let client = Client::new(config.clone().with_timeout(PASSWORD_TIMEOUT))?;
    let ask = CodeSignIn {
        ticket: asks.ticket.clone(),
        code: code.0,
    };
    let refusal = match client.sign_in_with_code(&ask).await? {
        PasswordAnswer::SignedIn(credential) => {
            return Ok(Credential::new(credential.access_token));
        }
        PasswordAnswer::Refused(refusal) => refusal,
    };
    Err(match refusal.error {
        PasswordRefusal::WrongCode => CodeError::Refused(CodeRefused::Wrong),
        PasswordRefusal::TooManyAttempts => CodeError::Refused(CodeRefused::TooMany {
            wait: refusal.retry_after.unwrap_or(60),
        }),
        PasswordRefusal::SignInOver => CodeError::Over,
        _ => unanswered("/api/v1/session/code", refusal).into(),
    })
}

/// A refusal that says nothing of what was typed: the server cannot sign
/// anybody in now, or says something this program does not know.
fn unanswered(path: &str, refusal: PasswordRefusalBody) -> ClientError {
    let message = refusal.error_description;
    match refusal.error {
        PasswordRefusal::Unavailable => ClientError::Status {
            status: 503,
            message,
        },
        _ => ClientError::Decode {
            path: path.to_string(),
            message,
        },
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

/// Where the window of `app` goes on to, when the application sent it to sign
/// in with `asked` (ADR 85): the server that `config` names is asked with the
/// credential it carries, and only an address of the application itself is
/// taken from it. `None` when it lets nobody in.
pub async fn enter(
    config: ClientConfig,
    app: &DeclaredApp,
    asked: &ApplicationSignIn,
) -> Option<Url> {
    let client = Client::new(config).ok()?;
    let answer = client.enter_application(asked).await.ok()?;
    entrance(app, &answer.enter)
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
    approval::ask_as(client, device_name, person)
        .await
        .map(Pending::from)
}

/// Has a wait for approval ask the server at once: a person who comes back to
/// the application may have approved the request meanwhile, and a phone pauses
/// an application that was left, its wait with it.
#[derive(Debug, Clone, Default)]
pub struct Wake(Arc<Notify>);

impl Wake {
    /// Asks now, or as soon as the question under way has its answer.
    pub fn now(&self) {
        self.0.notify_one();
    }

    /// Waits for `duration`, or until [`Wake::now`].
    async fn within(&self, duration: Duration) {
        let _ = tokio::time::timeout(duration, self.0.notified()).await;
    }
}

/// Waits for a person to approve `pending`, asking the server every interval
/// and whenever `wake` says so, and returns the credential.
///
/// # Errors
///
/// [`SignInError::Denied`], [`SignInError::Expired`], or
/// [`SignInError::Refused`] with the server's reason.
pub async fn wait(
    client: &Client,
    pending: &Pending,
    wake: &Wake,
) -> Result<Credential, SignInError> {
    approval::wait(
        client,
        &pending.device_code,
        pending.interval,
        pending.expires_in,
        |duration| wake.within(duration),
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
