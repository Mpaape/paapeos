//! The second factor of users: a code of an authenticator app, asked after
//! the right password (ADR 90).
//!
//! What is kept of one stands in the state store under the name of its user
//! and their generation, as their password does (ADR 89): the key, which has
//! to be readable to make the code again, the step of the last code, and the
//! recovery codes as hashes. Whether somebody has one is read from there at
//! every sign-in and never assumed: a store that cannot say lets nobody in.
//!
//! The codes are those of RFC 6238 as every such app makes them: SHA-1, six
//! digits, thirty seconds, one step either way. Each is good once.

mod offered;
mod typed;
mod waiting;

pub use waiting::{Answer, SignIn, SIGN_IN_FOR, SIGN_IN_TRIES};

use crate::device_login::{format_user_code, normalize_user_code, user_code};
use crate::passwords::Holder;
use paapeos_core::model::{time, AuditEvent, AuditOutcome};
use paapeos_core::ports::{AuditLog, ProviderError, StateStore};
use paapeos_core::session::{same_secret, SecretDigest};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex, PoisonError};
use totp_rs::{Builder, Secret, Totp};
use typed::Typed;
use waiting::Waits;

/// For how many seconds a password that was typed lets its user turn a
/// second factor on.
pub const PROVED_FOR: u64 = 5 * 60;
/// For how many seconds a key that was shown stays the one that is shown
/// again, once the password was typed again: it is in the app by then.
const KEY_FOR: u64 = 30 * 60;
/// How many recovery codes there are.
pub const RECOVERY_CODES: usize = 10;
/// The audit name of one that was turned on.
pub const ON_ACTION: &str = "second_factor.on";
/// The audit name of one that was turned off.
pub const OFF_ACTION: &str = "second_factor.off";
/// The audit name of a recovery code that was used.
pub const RECOVERY_ACTION: &str = "second_factor.recovery_used";
/// The audit name of one taken back with the approval of the device it was
/// turned on from.
pub const TAKEN_BACK_ACTION: &str = "second_factor.taken_back";
/// The name an authenticator app shows above the code.
const ISSUER: &str = "paapeOS";
/// The digits of a code.
const DIGITS: usize = 6;
/// The bytes of a key: as many as SHA-1 gives (RFC 4226).
const KEY_BYTES: usize = 20;
/// The most keys that wait for their first code at once.
const SETUPS: usize = 64;
/// Where they are kept.
const PREFIX: &str = "second-factor/";

/// Why a second factor was not turned on, off or looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecondFactorError {
    /// The password was not typed in the last five minutes.
    NotProved,
    /// The code is not the one of the key.
    Wrong,
    /// There is one already.
    AlreadyOn,
    /// The store or the audit log failed, or there is no randomness.
    Unavailable(String),
}

impl std::fmt::Display for SecondFactorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SecondFactorError::NotProved => {
                f.write_str("the password was not typed in the last five minutes")
            }
            SecondFactorError::Wrong => f.write_str("the code is not right"),
            SecondFactorError::AlreadyOn => f.write_str("there is a second factor already"),
            SecondFactorError::Unavailable(why) => {
                write!(f, "the second factor is not available now: {why}")
            }
        }
    }
}

impl From<ProviderError> for SecondFactorError {
    fn from(error: ProviderError) -> SecondFactorError {
        SecondFactorError::Unavailable(error.to_string())
    }
}

/// What is kept of one. It has no `Debug`: it holds the key.
#[derive(Clone, Serialize, Deserialize)]
struct Kept {
    /// The key, in base32.
    key: String,
    generation: u64,
    /// When it was turned on, in unix seconds.
    set_at: u64,
    /// The step of the last code that was good: that one and those before it
    /// are not any more.
    last_step: u64,
    /// The recovery codes nobody used yet, as hashes.
    recovery: Vec<SecretDigest>,
    /// The approval that the session it was turned on from came of
    /// ([`paapeos_core::session::SessionRecord::came_of`]). Undoing that one
    /// takes it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    came_of: Option<String>,
}

/// How the second factor of somebody stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Standing {
    /// When it was turned on, in unix seconds.
    pub since: u64,
    /// The recovery codes nobody used yet.
    pub recovery_left: usize,
}

/// What a right code was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum With {
    /// The one that the authenticator app shows.
    App,
    /// A recovery code.
    Recovery {
        /// How many are left.
        left: usize,
    },
}

/// A key that waits for the first code made from it: shown to whoever turns
/// a second factor on, and to nobody else.
#[derive(Clone, PartialEq, Eq)]
pub struct Offer {
    /// The key as a person types it: base32, in groups of four.
    pub key: String,
    /// The same with everything an app needs, as an `otpauth://` address.
    pub address: String,
}

impl std::fmt::Debug for Offer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Offer(<redacted>)")
    }
}

/// A second factor that was just turned on.
#[derive(Clone, PartialEq, Eq)]
pub struct TurnedOn {
    /// The recovery codes, to be shown this once.
    pub codes: Vec<String>,
    /// Which one it is.
    key: String,
}

impl std::fmt::Debug for TurnedOn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TurnedOn(<redacted>)")
    }
}

/// A key that was not turned on yet.
struct Setup {
    /// The session it was shown to.
    session: String,
    name: String,
    generation: u64,
    key: Secret,
    made: u64,
    /// When the password was typed last.
    proved: u64,
}

impl Setup {
    fn is_of(&self, who: Holder<'_>, session: &str) -> bool {
        self.session == session && self.name == who.name && self.generation == who.generation
    }
}

/// The second factors of the users of this server.
pub struct SecondFactors {
    state: Arc<dyn StateStore>,
    audit: Arc<dyn AuditLog>,
    /// Held from the reading of what is kept to its writing, so that a code
    /// sent twice at once is good once.
    alone: tokio::sync::Mutex<()>,
    setups: Mutex<Vec<Setup>>,
    /// The passwords typed a moment ago, by their sessions.
    typed: Mutex<Vec<Typed>>,
    /// The sign-ins whose password was right and that wait for a code.
    waits: Mutex<Waits>,
}

fn digest(text: &str) -> SecretDigest {
    SecretDigest(Sha256::digest(text).into())
}

fn random<const N: usize>() -> Result<[u8; N], SecondFactorError> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes)
        .map_err(|_| SecondFactorError::Unavailable("no randomness".into()))?;
    Ok(bytes)
}

/// The codes of `key`, for the app of `account`.
fn totp(key: Secret, account: &str) -> Result<Totp, SecondFactorError> {
    // SHA-1, six digits, thirty seconds and one step either way are what the
    // crate begins with; an app that reads anything else ignores it.
    Builder::new()
        .with_secret(key)
        .with_issuer(Some(ISSUER))
        // The address parts the two names with it.
        .with_account_name(account.replace(':', " "))
        .build()
        .map_err(|error| SecondFactorError::Unavailable(error.to_string()))
}

/// `text` without what a person or a keyboard puts between its groups.
fn bare(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect()
}

/// Recovery codes, each once: eight consonants in two groups.
fn recovery_codes() -> Result<Vec<String>, SecondFactorError> {
    let mut codes: Vec<String> = Vec::with_capacity(RECOVERY_CODES);
    while codes.len() < RECOVERY_CODES {
        if let Some(code) = user_code(&random::<32>()?) {
            if !codes.contains(&code) {
                codes.push(code);
            }
        }
    }
    Ok(codes)
}

impl SecondFactors {
    /// Second factors kept in `state`; what is done to one is recorded in
    /// `audit`.
    #[must_use]
    pub fn new(state: Arc<dyn StateStore>, audit: Arc<dyn AuditLog>) -> SecondFactors {
        SecondFactors {
            state,
            audit,
            alone: tokio::sync::Mutex::default(),
            setups: Mutex::default(),
            typed: Mutex::default(),
            waits: Mutex::default(),
        }
    }

    async fn kept(&self, who: Holder<'_>) -> Result<Option<Kept>, SecondFactorError> {
        let kept = self.kept_under(who.name).await?;
        Ok(kept.filter(|kept| kept.generation == who.generation))
    }

    async fn kept_under(&self, name: &str) -> Result<Option<Kept>, SecondFactorError> {
        let Some(bytes) = self.state.get(&format!("{PREFIX}{name}")).await? else {
            return Ok(None);
        };
        // The error names no value: the key is one.
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| SecondFactorError::Unavailable("what is kept cannot be read".into()))
    }

    async fn keep(&self, name: &str, kept: &Kept) -> Result<(), SecondFactorError> {
        let bytes = serde_json::to_vec(kept)
            .map_err(|_| SecondFactorError::Unavailable("it cannot be written".into()))?;
        Ok(self.state.put(&format!("{PREFIX}{name}"), bytes).await?)
    }

    async fn forget(&self, name: &str) -> Result<(), SecondFactorError> {
        Ok(self.state.delete(&format!("{PREFIX}{name}")).await?)
    }

    /// How the one of `who` stands; `None` when they have none.
    ///
    /// # Errors
    ///
    /// When the store cannot be read: then nobody knows, and nobody who may
    /// have one is let in without it.
    pub async fn standing(&self, who: Holder<'_>) -> Result<Option<Standing>, SecondFactorError> {
        Ok(self.kept(who).await?.map(|kept| Standing {
            since: kept.set_at,
            recovery_left: kept.recovery.len(),
        }))
    }

    /// Shows a key to `who`, whose password was typed in `session` at
    /// `typed`, for [`SecondFactors::offer`]. The one that was shown there a
    /// moment ago stays: it may be in the app already. What the password opens
    /// lasts from the moment it was typed, not from `now`.
    ///
    /// # Errors
    ///
    /// [`SecondFactorError::NotProved`] when that was too long ago,
    /// [`SecondFactorError::AlreadyOn`], and when there is no randomness.
    pub async fn begin(
        &self,
        who: Holder<'_>,
        session: &str,
        typed: u64,
        now: u64,
    ) -> Result<(), SecondFactorError> {
        if now >= typed.saturating_add(PROVED_FOR) {
            return Err(SecondFactorError::NotProved);
        }
        if self.standing(who).await?.is_some() {
            return Err(SecondFactorError::AlreadyOn);
        }
        let key = Secret::from(random::<KEY_BYTES>()?.to_vec());
        let mut setups = self.setups.lock().unwrap_or_else(PoisonError::into_inner);
        setups.retain(|one| now < one.made.saturating_add(KEY_FOR));
        if let Some(one) = setups.iter_mut().find(|one| one.is_of(who, session)) {
            one.proved = one.proved.max(typed);
            return Ok(());
        }
        if setups.len() >= SETUPS {
            setups.remove(0);
        }
        setups.push(Setup {
            session: session.to_string(),
            name: who.name.to_string(),
            generation: who.generation,
            key,
            made: now,
            proved: typed,
        });
        Ok(())
    }

    /// The key that waits for `who` in `session`, while their password was
    /// typed there in the last five minutes.
    fn waiting_key(&self, who: Holder<'_>, session: &str, now: u64) -> Option<Secret> {
        let setups = self.setups.lock().unwrap_or_else(PoisonError::into_inner);
        setups
            .iter()
            .find(|one| one.is_of(who, session) && now < one.proved.saturating_add(PROVED_FOR))
            .map(|one| one.key.clone())
    }

    /// Whether `session` was shown a key for `who`, and the password was typed
    /// there too long ago to go on with it.
    #[must_use]
    pub fn ran_late(&self, who: Holder<'_>, session: &str, now: u64) -> bool {
        let setups = self.setups.lock().unwrap_or_else(PoisonError::into_inner);
        setups.iter().any(|one| {
            one.is_of(who, session)
                && now >= one.proved.saturating_add(PROVED_FOR)
                && now < one.made.saturating_add(KEY_FOR)
        })
    }

    /// The key that `session` is shown for `who`, whom an app calls
    /// `account`; `None` when the password has to be typed first.
    ///
    /// # Errors
    ///
    /// When no address can be made of it.
    pub fn offer(
        &self,
        who: Holder<'_>,
        session: &str,
        account: &str,
        now: u64,
    ) -> Result<Option<Offer>, SecondFactorError> {
        let Some(key) = self.waiting_key(who, session, now) else {
            return Ok(None);
        };
        let letters: Vec<char> = key.to_base32().chars().collect();
        let groups: Vec<String> = letters
            .chunks(4)
            .map(|four| four.iter().collect())
            .collect();
        let address = totp(key, account)?
            .to_url()
            .map_err(|error| SecondFactorError::Unavailable(error.to_string()))?;
        Ok(Some(Offer {
            key: groups.join(" "),
            address,
        }))
    }

    /// Turns the second factor of `who` on with the first `code` made from
    /// the key that `session` was shown. `came_of` is the approval that this
    /// session came of.
    ///
    /// # Errors
    ///
    /// [`SecondFactorError`]; nothing is on then.
    pub async fn turn_on(
        &self,
        who: Holder<'_>,
        session: &str,
        code: &str,
        came_of: Option<&str>,
        now: u64,
    ) -> Result<TurnedOn, SecondFactorError> {
        let _alone = self.alone.lock().await;
        let before = self.kept_under(who.name).await?;
        if before
            .as_ref()
            .is_some_and(|kept| kept.generation == who.generation)
        {
            return Err(SecondFactorError::AlreadyOn);
        }
        let key = self
            .waiting_key(who, session, now)
            .ok_or(SecondFactorError::NotProved)?;
        let encoded = key.to_base32();
        let step = totp(key, who.name)?
            .check(&bare(code), now)
            .ok_or(SecondFactorError::Wrong)?;
        let codes = recovery_codes()?;
        let kept = Kept {
            key: encoded.clone(),
            generation: who.generation,
            set_at: now,
            last_step: step,
            recovery: codes.iter().map(|code| digest(code)).collect(),
            came_of: came_of.map(str::to_string),
        };
        self.keep(who.name, &kept).await?;
        if let Err(error) = self.record(who.name, ON_ACTION, who.name, now).await {
            self.put_back(who.name, before.as_ref()).await?;
            return Err(error.into());
        }
        let mut setups = self.setups.lock().unwrap_or_else(PoisonError::into_inner);
        setups.retain(|one| one.name != who.name);
        Ok(TurnedOn {
            codes: codes.iter().map(|code| format_user_code(code)).collect(),
            key: encoded,
        })
    }

    async fn put_back(&self, name: &str, before: Option<&Kept>) -> Result<(), SecondFactorError> {
        match before {
            Some(before) => self.keep(name, before).await,
            None => self.forget(name).await,
        }
    }

    /// Whether `typed` is a code of `who` now, of their app or a recovery
    /// code. It is good once: that is kept before this says so.
    ///
    /// # Errors
    ///
    /// When that cannot be kept or recorded: then it was not good.
    pub async fn check(
        &self,
        who: Holder<'_>,
        typed: &str,
        now: u64,
    ) -> Result<Option<With>, SecondFactorError> {
        let _alone = self.alone.lock().await;
        let Some(before) = self.kept(who).await? else {
            return Ok(None);
        };
        let mut kept = before.clone();
        let typed = bare(typed);
        if typed.len() == DIGITS && typed.bytes().all(|byte| byte.is_ascii_digit()) {
            let key = Secret::try_from_base32(&kept.key)
                .map_err(|_| SecondFactorError::Unavailable("what is kept is no key".into()))?;
            let step = totp(key, who.name)?.check(&typed, now);
            let Some(step) = step.filter(|step| *step > kept.last_step) else {
                return Ok(None);
            };
            kept.last_step = step;
            self.keep(who.name, &kept).await?;
            return Ok(Some(With::App));
        }
        let Some(code) = normalize_user_code(&typed).map(|code| digest(&code)) else {
            return Ok(None);
        };
        let Some(at) = kept.recovery.iter().position(|one| one.matches(&code)) else {
            return Ok(None);
        };
        kept.recovery.remove(at);
        self.keep(who.name, &kept).await?;
        let recorded = self.record(who.name, RECOVERY_ACTION, who.name, now).await;
        if let Err(error) = recorded {
            self.keep(who.name, &before).await?;
            return Err(error.into());
        }
        Ok(Some(With::Recovery {
            left: kept.recovery.len(),
        }))
    }

    /// Turns the one of `who` off, by the word of `by`, who proved that they
    /// may. Whether there was one.
    ///
    /// # Errors
    ///
    /// When that cannot be kept or recorded: then it goes on.
    pub async fn turn_off(
        &self,
        by: &str,
        who: Holder<'_>,
        now: u64,
    ) -> Result<bool, SecondFactorError> {
        let _alone = self.alone.lock().await;
        // Read as text would be: the server's command also turns off one that
        // can no longer be read, or its user would never come in.
        let key = format!("{PREFIX}{}", who.name);
        let Some(before) = self.state.get(&key).await? else {
            return Ok(false);
        };
        let of_another = serde_json::from_slice::<Kept>(&before)
            .is_ok_and(|kept| kept.generation != who.generation);
        self.state.delete(&key).await?;
        if of_another {
            return Ok(false);
        }
        if let Err(error) = self.record(by, OFF_ACTION, who.name, now).await {
            self.state.put(&key, before).await?;
            return Err(error.into());
        }
        Ok(true)
    }

    /// Takes the one of `name` back when it is still the one that was just
    /// `turned_on`: the session it was turned on from ended meanwhile.
    ///
    /// # Errors
    ///
    /// When the store or the audit log fails.
    pub async fn withdraw(
        &self,
        name: &str,
        turned_on: &TurnedOn,
        now: u64,
    ) -> Result<(), SecondFactorError> {
        let _alone = self.alone.lock().await;
        let kept = self.kept_under(name).await?;
        if kept.is_some_and(|kept| same_secret(kept.key.as_bytes(), turned_on.key.as_bytes())) {
            self.forget(name).await?;
            self.record("server", TAKEN_BACK_ACTION, name, now).await?;
        }
        Ok(())
    }

    /// Takes the one of `name` back, by the word of `by`, when it came of the
    /// `approval` that is undone. Whether there was one to take, and whether
    /// that could be recorded; it is gone in either case.
    ///
    /// # Errors
    ///
    /// When the store fails: nothing is taken then.
    pub async fn take_back(
        &self,
        by: &str,
        name: &str,
        approval: &str,
        now: u64,
    ) -> Result<(bool, Result<(), SecondFactorError>), SecondFactorError> {
        let _alone = self.alone.lock().await;
        let came_of = self.kept_under(name).await?.and_then(|kept| kept.came_of);
        if came_of.as_deref() != Some(approval) {
            return Ok((false, Ok(())));
        }
        self.forget(name).await?;
        let recorded = self.record(by, TAKEN_BACK_ACTION, name, now).await;
        Ok((true, recorded.map_err(SecondFactorError::from)))
    }

    async fn record(
        &self,
        by: &str,
        action: &str,
        name: &str,
        now: u64,
    ) -> Result<(), ProviderError> {
        self.audit
            .record(AuditEvent {
                id: String::new(),
                via: None,
                reason: None,
                at: time::rfc3339(now),
                actor: by.to_string(),
                action: action.to_string(),
                target: format!("second factor of \"{name}\""),
                outcome: AuditOutcome::Succeeded,
                operation: None,
            })
            .await
    }
}

#[cfg(test)]
mod tests;
