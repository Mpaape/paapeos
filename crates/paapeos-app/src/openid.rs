//! Signing people in to the applications of `[openid_provider]` (OpenID
//! Connect, ADR 85): the codes a browser carries to one, what the application
//! gets for a code, and the keys that sign it.
//!
//! The messages, the keys and the signatures are those of the crate
//! `openidconnect`; what is here is what it leaves to a server: that a code
//! is good for a minute and once, for one application, one address and one
//! browser, that keys are replaced, and that every entry is recorded.
//!
//! Nothing here says who somebody is. A code and an access token keep the id
//! of the session of whoever signed in, and whoever answers for one asks
//! first whether that session lives and its user is granted the application
//! now: signing out, **Revoke**, or a rule that changed ends both.

mod kept;
mod keys;
mod told;

pub use told::{Person, METHOD_CODE};

use crate::forward_auth::challenge_of;
use crate::sso::{place_name, Recording, Refusals};
use kept::{digest, within, Kept};
use keys::Keys;
use paapeos_core::model::{time, AuditEvent, AuditOutcome};
use paapeos_core::openid::{Client, OpenIdProvider, Scopes};
use paapeos_core::ports::{AuditLog, ProviderError, ProviderResult, StateStore};
use paapeos_core::session::SecretDigest;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

/// Seconds a code waits to be spent.
pub const CODE_FOR: u64 = 60;
/// Seconds an access token reads who somebody is.
pub const TOKEN_FOR: u64 = 3600;
/// The most codes, and the most tokens, that are kept at once.
pub const KEPT: usize = 4096;
/// The most of each that one session has.
pub const KEPT_PER_SESSION: usize = 64;
/// The shortest secret an application may have.
pub const SECRET_MIN: usize = 32;
/// The most sessions whose last code of an authenticator app is remembered.
const PROVED: usize = 4096;
/// The audit name of somebody who entered an application.
pub const ENTER_ACTION: &str = "openid.enter";
/// The audit name of an entry that was refused.
pub const REFUSED_ACTION: &str = "openid.refused";

/// Where the parts of the provider are, below the server's address.
pub mod paths {
    /// What an application reads first.
    pub const DISCOVERY: &str = "/.well-known/openid-configuration";
    /// The public keys.
    pub const KEYS: &str = "/openid/keys";
    /// Where an application sends a browser.
    pub const AUTHORIZE: &str = "/openid/authorize";
    /// Where a code of an authenticator app is typed for an application.
    pub const CONFIRM: &str = "/openid/confirm";
    /// Where an application changes a code for tokens.
    pub const TOKEN: &str = "/openid/token";
    /// Where it reads who somebody is.
    pub const USERINFO: &str = "/openid/userinfo";
    /// Where it sends a browser to sign out.
    pub const SIGN_OUT: &str = "/openid/sign-out";
}

/// What a person who signed in gives an application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    /// The session of who signed in.
    pub session: String,
    /// The id of the application.
    pub client: String,
    /// Where the code goes.
    pub redirect_uri: String,
    /// The SHA-256 of the secret that comes with the code.
    pub challenge: String,
    /// What the ID token repeats.
    pub nonce: Option<String>,
    /// What the application is told.
    pub scopes: Scopes,
    /// When they last proved who they are, in unix seconds.
    pub proved_at: u64,
    /// Whether that was with a code of an authenticator app.
    pub with_code: bool,
    /// The address of the browser.
    pub place: String,
}

/// A code that was changed for its [`Grant`]. It has no `Debug`: it is not to
/// be written down.
pub struct Redeemed {
    /// What it was for.
    pub grant: Grant,
    code: SecretDigest,
}

/// Why an application is refused, as the protocol names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenError {
    /// It is not one of ours, or its secret is not right.
    Client,
    /// The code is not good: the reason is for the audit log alone.
    Grant(&'static str),
    /// Something of the request is missing.
    Request(&'static str),
    /// It wants another kind of grant.
    Kind,
    /// The server cannot now.
    Unavailable(String),
}

impl TokenError {
    /// The error as the protocol names it.
    #[must_use]
    pub fn slug(&self) -> &'static str {
        match self {
            TokenError::Client => "invalid_client",
            TokenError::Grant(_) => "invalid_grant",
            TokenError::Request(_) => "invalid_request",
            TokenError::Kind => "unsupported_grant_type",
            TokenError::Unavailable(_) => "temporarily_unavailable",
        }
    }

    /// What is wrong, for whoever reads the application's log.
    #[must_use]
    pub fn why(&self) -> &str {
        match self {
            TokenError::Client => "the application or its secret is not known here",
            // Which of them it was is told to nobody who may be guessing.
            TokenError::Grant(_) => {
                "the code is not known, was used, is older than a minute, or is another application's"
            }
            TokenError::Request(why) => why,
            TokenError::Kind => "only authorization_code is answered",
            TokenError::Unavailable(_) => "try again later",
        }
    }
}

impl From<ProviderError> for TokenError {
    fn from(error: ProviderError) -> TokenError {
        TokenError::Unavailable(error.to_string())
    }
}

/// Whether `secret` may be the one of the application `id`: long, and of
/// characters that no way of sending it changes.
///
/// # Errors
///
/// A sentence naming the application; never the secret.
pub fn good_secret(id: &str, secret: &str) -> Result<(), String> {
    let plain = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_' | b'~');
    if secret.len() >= SECRET_MIN && secret.bytes().all(plain) {
        return Ok(());
    }
    Err(format!(
        "openid_provider.clients.{id}.secret_file: the secret must have at least {SECRET_MIN} characters, only letters, digits and - . _ ~ (openssl rand -hex 32 makes one)"
    ))
}

struct Code {
    grant: Grant,
    spent: bool,
    /// It came a second time: somebody holds a copy, and nothing that came
    /// of it is good any more.
    copied: bool,
}

struct Access {
    grant: Grant,
    /// The code it was given for.
    code: SecretDigest,
}

#[derive(Default)]
struct Given {
    codes: Kept<Code>,
    access: Kept<Access>,
}

/// The provider: its applications, their secrets as digests, and what was
/// given and not yet used.
pub struct OpenId {
    issuer: String,
    clients: OpenIdProvider,
    secrets: BTreeMap<String, SecretDigest>,
    keys: Keys,
    audit: Arc<dyn AuditLog>,
    given: Mutex<Given>,
    /// When a code of an authenticator app was last right in a session. In
    /// memory: after a restart it is asked again.
    proved: Mutex<HashMap<String, u64>>,
    refusals: Mutex<Refusals>,
}

impl OpenId {
    /// The provider that applications know as `issuer`, the public address of
    /// this server. `secrets` has the secret of each of `clients`. The keys
    /// are kept in `state`; who enters is recorded in `audit`.
    ///
    /// # Errors
    ///
    /// A sentence naming the application whose secret is missing, short or
    /// holds what one of the ways to send it would change.
    pub fn new(
        issuer: &str,
        clients: OpenIdProvider,
        secrets: &BTreeMap<String, String>,
        state: Arc<dyn StateStore>,
        audit: Arc<dyn AuditLog>,
    ) -> Result<OpenId, String> {
        let mut digests = BTreeMap::new();
        for id in clients.clients.keys() {
            let secret = secrets.get(id).map_or("", |secret| secret.trim());
            good_secret(id, secret)?;
            digests.insert(id.clone(), digest(secret));
        }
        Ok(OpenId {
            issuer: issuer.trim().trim_end_matches('/').to_string(),
            clients,
            secrets: digests,
            keys: Keys::new(state),
            audit,
            given: Mutex::default(),
            proved: Mutex::default(),
            refusals: Mutex::default(),
        })
    }

    /// The name the applications know this server by.
    #[must_use]
    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    /// The applications.
    #[must_use]
    pub fn clients(&self) -> &OpenIdProvider {
        &self.clients
    }

    /// The application `id`.
    #[must_use]
    pub fn client(&self, id: &str) -> Option<&Client> {
        self.clients.clients.get(id)
    }

    /// What an application reads first: where everything is, and what is
    /// answered.
    ///
    /// # Errors
    ///
    /// When the server's own address is no address.
    pub fn discovery(&self) -> ProviderResult<serde_json::Value> {
        told::discovery(&self.issuer)
    }

    /// The public keys, for whoever checks an ID token at `now`.
    ///
    /// # Errors
    ///
    /// When the keys can neither be read nor made.
    pub async fn keys(&self, now: u64) -> ProviderResult<serde_json::Value> {
        told::public(&self.keys.at(now).await?)
    }

    /// A code of an authenticator app was right in `session` at `now`.
    pub fn proved(&self, session: &str, now: u64) {
        let mut proved = self.proved.lock().unwrap_or_else(PoisonError::into_inner);
        if proved.len() >= PROVED && !proved.contains_key(session) {
            let oldest = proved.iter().min_by_key(|(_, at)| **at);
            if let Some(oldest) = oldest.map(|(session, _)| session.clone()) {
                proved.remove(&oldest);
            }
        }
        proved.insert(session.to_string(), now);
    }

    /// When that last was, in unix seconds.
    #[must_use]
    pub fn proved_at(&self, session: &str) -> Option<u64> {
        let proved = self.proved.lock().unwrap_or_else(PoisonError::into_inner);
        proved.get(session).copied()
    }

    /// Forgets what was proved and given in `session`, which was signed out
    /// and is about to be opened again: its browser did that with a button,
    /// and nobody typed anything.
    pub fn forget(&self, session: &str) {
        let mut proved = self.proved.lock().unwrap_or_else(PoisonError::into_inner);
        proved.remove(session);
        drop(proved);
        let mut given = self.given();
        given.codes.forget(|code| code.grant.session == session);
        given
            .access
            .forget(|access| access.grant.session == session);
    }

    /// A code for `grant`, made at `now`; `None` when the system has no
    /// randomness to give.
    #[must_use]
    pub fn code(&self, grant: Grant, now: u64) -> Option<String> {
        let session = grant.session.clone();
        let code = Code {
            grant,
            spent: false,
            copied: false,
        };
        self.given().codes.keep(&session, code, now)
    }

    fn given(&self) -> std::sync::MutexGuard<'_, Given> {
        self.given.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `secret` is the one of the application `id`.
    fn knows(&self, id: &str, secret: &str) -> bool {
        // As long for an application that is not there.
        let presented = digest(secret);
        let known = self.secrets.get(id);
        let same = known.unwrap_or(&SecretDigest([0; 32])).matches(&presented);
        same && known.is_some()
    }

    /// Changes `code`, which the application `id` presents with its `secret`,
    /// the address it was sent to and the `verifier` of its challenge, for
    /// what it was given for. Whatever comes of it, the code is spent.
    ///
    /// # Errors
    ///
    /// [`TokenError::Client`] and [`TokenError::Grant`].
    pub fn redeem(
        &self,
        (id, secret): (&str, &str),
        code: &str,
        redirect_uri: &str,
        verifier: &str,
        now: u64,
    ) -> Result<Redeemed, TokenError> {
        if !self.knows(id, secret) {
            return Err(TokenError::Client);
        }
        let presented = digest(code);
        let mut given = self.given();
        let Some((made, kept)) = given.codes.find(&presented, now) else {
            return Err(TokenError::Grant("a code that is not known"));
        };
        if kept.spent {
            kept.copied = true;
            given
                .access
                .forget(|access| access.code.matches(&presented));
            return Err(TokenError::Grant("a code that was used before"));
        }
        kept.spent = true;
        let grant = kept.grant.clone();
        if !within(made, now, CODE_FOR) {
            return Err(TokenError::Grant("a code older than a minute"));
        }
        if grant.client != id {
            return Err(TokenError::Grant("a code of another application"));
        }
        if grant.redirect_uri != redirect_uri {
            return Err(TokenError::Grant("a code sent to another address"));
        }
        let ours = digest(&grant.challenge);
        if !(43..=128).contains(&verifier.len()) || !digest(&challenge_of(verifier)).matches(&ours)
        {
            return Err(TokenError::Grant("a code of another browser"));
        }
        Ok(Redeemed {
            grant,
            code: presented,
        })
    }

    /// The answer to an application for a code it changed at `now`: who
    /// `person` is, signed, and a token to read it again. The entry is
    /// recorded first.
    ///
    /// # Errors
    ///
    /// [`TokenError::Unavailable`] when it can be neither recorded nor
    /// signed, and [`TokenError::Grant`] when the code came again meanwhile.
    pub async fn enter(
        &self,
        redeemed: Redeemed,
        person: &Person<'_>,
        now: u64,
    ) -> Result<serde_json::Value, TokenError> {
        let Redeemed { grant, code } = redeemed;
        let keys = self.keys.at(now).await?;
        self.record(
            person.name,
            ENTER_ACTION,
            self.target(&grant.client, &grant.place),
            AuditOutcome::Succeeded,
            now,
        )
        .await?;
        let access = {
            let mut given = self.given();
            // While this was being recorded it came a second time, or its
            // session was signed out.
            let stands = given.codes.find(&code, now);
            if !stands.is_some_and(|(_, it)| !it.copied) {
                return Err(TokenError::Grant(
                    "a code that was used before, or a session that ended",
                ));
            }
            let kept = Access {
                grant: grant.clone(),
                code,
            };
            given.access.keep(&grant.session, kept, now)
        };
        let access = access.ok_or_else(|| TokenError::Unavailable("no randomness".into()))?;
        Ok(told::tokens(
            &self.issuer,
            &grant,
            person,
            &keys,
            access,
            now,
        )?)
    }

    /// What the access token `token` was given for, while it is good at `now`.
    /// Whether the session behind it lives is not asked here.
    #[must_use]
    pub fn reads(&self, token: &str, now: u64) -> Option<Grant> {
        let mut given = self.given();
        let (made, access) = given.access.find(&digest(token), now)?;
        within(made, now, TOKEN_FOR).then(|| access.grant.clone())
    }

    /// Who `person` is, for the application of `grant`.
    ///
    /// # Errors
    ///
    /// When it cannot be written.
    pub fn who(&self, grant: &Grant, person: &Person<'_>) -> ProviderResult<serde_json::Value> {
        told::who(grant.scopes, person)
    }

    fn target(&self, client: &str, place: &str) -> String {
        let name = self
            .client(client)
            .map_or(client, |known| known.shown(client));
        format!("{name} ({client}) from {}", place_name(place))
    }

    /// Records that `actor` was refused the application `client` from `place`,
    /// within the limits of refusals ([`crate::sso`]): anybody may be refused.
    pub async fn refused(&self, actor: &str, client: &str, place: &str, why: &str, now: u64) {
        let place = place_name(place);
        let admitted = {
            let mut refusals = self.refusals.lock().unwrap_or_else(PoisonError::into_inner);
            refusals.admit(&place, now)
        };
        let why = match admitted {
            Recording::Refusal => why.to_string(),
            Recording::Limit(limit) => limit,
            Recording::Nothing => return,
        };
        // A name that nobody declared is whatever somebody sent.
        let client = self
            .client(client)
            .map_or("an unknown application", |_| client);
        let target = self.target(client, &place);
        let outcome = AuditOutcome::Refused(why);
        let recorded = self.record(actor, REFUSED_ACTION, target, outcome, now);
        if let Err(error) = recorded.await {
            tracing::warn!("a refused entry could not be recorded: {error}");
        }
    }

    async fn record(
        &self,
        actor: &str,
        action: &str,
        target: String,
        outcome: AuditOutcome,
        now: u64,
    ) -> ProviderResult<()> {
        self.audit
            .record(AuditEvent {
                id: String::new(),
                via: None,
                reason: None,
                at: time::rfc3339(now),
                actor: actor.to_string(),
                action: action.to_string(),
                target,
                outcome,
                operation: None,
            })
            .await
    }
}

#[cfg(test)]
mod tests;
