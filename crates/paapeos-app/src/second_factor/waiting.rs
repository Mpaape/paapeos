//! The sign-ins whose password was right and that wait for a code: no
//! session exists before it is right (ADR 90).

use super::{digest, SecondFactorError, SecondFactors, With};
use crate::passwords::{Checked, Holder};
use paapeos_core::session::{SecretDigest, SessionKind};
use std::collections::VecDeque;
use std::sync::PoisonError;

/// Seconds a sign-in waits for its code.
pub const SIGN_IN_FOR: u64 = paapeos_core::session::CODE_WAITS_FOR;
/// The codes that are looked at for one sign-in.
pub const SIGN_IN_TRIES: u32 = 5;
/// For how many seconds more it is known that one ended, so that whoever
/// comes back to it is told, and goes on to the page they asked for.
const KNOWN_FOR: u64 = 15 * 60;
/// The most that wait at once.
const WAITING: usize = 256;
/// The most of them for one user.
const WAITING_PER_USER: usize = 16;

/// A sign-in whose password was right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignIn {
    /// The user, by the name everything records.
    pub name: String,
    /// Which user of that name they are.
    pub generation: u64,
    /// The password that was right: it must still be theirs when the session
    /// is opened ([`crate::passwords::Passwords::still`]).
    pub password: Checked,
    /// The name as it was typed.
    pub typed: String,
    /// What will hold the session.
    pub kind: SessionKind,
    /// The browser or the program, by its rough name.
    pub device: String,
    /// Whether the session outlives the browser.
    pub remember: bool,
    /// The page it goes on to.
    pub next: String,
}

impl SignIn {
    fn holder(&self) -> Holder<'_> {
        Holder {
            name: &self.name,
            generation: self.generation,
        }
    }
}

struct Waiting {
    ticket: SecretDigest,
    made: u64,
    tries: u32,
    sign_in: SignIn,
}

/// Those that wait, the oldest first.
#[derive(Default)]
pub(super) struct Waits(VecDeque<Waiting>);

/// What became of a code that was typed for a sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// It is right: the session may be opened, once.
    Right(Box<SignIn>, With),
    /// It is not, and another one may be typed.
    Wrong(Box<SignIn>),
    /// The sign-in is over: too many codes, too late, or none that is known.
    Over(Option<Box<SignIn>>),
}

impl SecondFactors {
    /// Has `sign_in` wait for its code from `now` on. The ticket that names
    /// it, for whoever typed the password alone.
    ///
    /// # Errors
    ///
    /// When there is no randomness.
    pub fn wait(&self, sign_in: SignIn, now: u64) -> Result<String, SecondFactorError> {
        let ticket = crate::forward_auth::random()
            .ok_or_else(|| SecondFactorError::Unavailable("no randomness".into()))?;
        let mut waits = self.waits.lock().unwrap_or_else(PoisonError::into_inner);
        let waits = &mut waits.0;
        waits.retain(|one| now < one.made.saturating_add(SIGN_IN_FOR + KNOWN_FOR));
        let of_user = |one: &Waiting| one.sign_in.name == sign_in.name;
        if waits.iter().filter(|one| of_user(one)).count() >= WAITING_PER_USER {
            if let Some(oldest) = waits.iter().position(of_user) {
                waits.remove(oldest);
            }
        }
        if waits.len() >= WAITING {
            waits.pop_front();
        }
        waits.push_back(Waiting {
            ticket: digest(&ticket),
            made: now,
            tries: 0,
            sign_in,
        });
        Ok(ticket)
    }

    /// The sign-in that `ticket` names, and whether a code may still be typed
    /// for it at `now`. Only a `kind` of the same is found: the ticket of a
    /// browser opens no program.
    #[must_use]
    pub fn waiting(&self, ticket: &str, kind: SessionKind, now: u64) -> Option<(SignIn, bool)> {
        let ticket = digest(ticket);
        let waits = self.waits.lock().unwrap_or_else(PoisonError::into_inner);
        waits
            .0
            .iter()
            .find(|one| one.sign_in.kind == kind && one.ticket.matches(&ticket))
            .map(|one| (one.sign_in.clone(), one.is_open(now)))
    }

    /// Looks at the code `typed` for the sign-in that `ticket` names. Each is
    /// counted before it is looked at, so that many at once are counted too;
    /// the fifth wrong one ends the sign-in, and so does the right one.
    ///
    /// # Errors
    ///
    /// When the store fails: the sign-in waits on, with that try spent.
    pub async fn answer(
        &self,
        ticket: &str,
        kind: SessionKind,
        typed: &str,
        now: u64,
    ) -> Result<Answer, SecondFactorError> {
        let ticket = digest(ticket);
        let (sign_in, last) = {
            let mut waits = self.waits.lock().unwrap_or_else(PoisonError::into_inner);
            let found = waits
                .0
                .iter_mut()
                .find(|one| one.sign_in.kind == kind && one.ticket.matches(&ticket));
            let Some(one) = found else {
                return Ok(Answer::Over(None));
            };
            if !one.is_open(now) {
                let sign_in = Box::new(one.sign_in.clone());
                return Ok(Answer::Over(Some(sign_in)));
            }
            one.tries += 1;
            (Box::new(one.sign_in.clone()), one.tries >= SIGN_IN_TRIES)
        };
        let checked = self.check(sign_in.holder(), typed, now).await?;
        let Some(with) = checked else {
            // Turned off meanwhile, no code is ever right: they sign in again,
            // with the password alone.
            let off = self.standing(sign_in.holder()).await?.is_none();
            return Ok(if last || off {
                Answer::Over(Some(sign_in))
            } else {
                Answer::Wrong(sign_in)
            });
        };
        let mut waits = self.waits.lock().unwrap_or_else(PoisonError::into_inner);
        let before = waits.0.len();
        waits.0.retain(|one| !one.ticket.matches(&ticket));
        // Two right codes at once open one session.
        Ok(if waits.0.len() < before {
            Answer::Right(sign_in, with)
        } else {
            Answer::Over(Some(sign_in))
        })
    }
}

impl Waiting {
    fn is_open(&self, now: u64) -> bool {
        self.tries < SIGN_IN_TRIES && now < self.made.saturating_add(SIGN_IN_FOR)
    }
}
