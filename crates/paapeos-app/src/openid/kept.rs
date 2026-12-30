//! Secrets that were given out, kept as digests in memory with what each is
//! for: codes and access tokens.

use super::{KEPT, KEPT_PER_SESSION, TOKEN_FOR};
use paapeos_core::session::SecretDigest;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;

/// What a secret is known by here.
pub(super) fn digest(text: &str) -> SecretDigest {
    SecretDigest(Sha256::digest(text).into())
}

struct One<T> {
    secret: SecretDigest,
    made: u64,
    session: String,
    what: T,
}

/// Whether what was made at `made` is at most `lasts` seconds old at `now`.
/// What a clock that was ahead made counts as if it were as old: it does not
/// last until that time comes.
pub(super) fn within(made: u64, now: u64, lasts: u64) -> bool {
    now.abs_diff(made) <= lasts
}

/// The oldest first. Each is kept for [`TOKEN_FOR`] seconds, a spent code
/// too: only so is a copy of it known for one.
pub(super) struct Kept<T>(VecDeque<One<T>>);

impl<T> Default for Kept<T> {
    fn default() -> Kept<T> {
        Kept(VecDeque::new())
    }
}

impl<T> Kept<T> {
    /// Keeps `what`, given in `session` at `now`, under a new secret. The
    /// oldest of the session gives way, and then the oldest of all.
    pub(super) fn keep(&mut self, session: &str, what: T, now: u64) -> Option<String> {
        let secret = crate::forward_auth::random()?;
        self.0.retain(|one| within(one.made, now, TOKEN_FOR));
        let of_session = |one: &One<T>| one.session == session;
        if self.0.iter().filter(|one| of_session(one)).count() >= KEPT_PER_SESSION {
            if let Some(oldest) = self.0.iter().position(of_session) {
                self.0.remove(oldest);
            }
        }
        if self.0.len() >= KEPT {
            self.0.pop_front();
        }
        self.0.push_back(One {
            secret: digest(&secret),
            made: now,
            session: session.to_string(),
            what,
        });
        Some(secret)
    }

    /// What is kept under `secret`, and when it was given.
    pub(super) fn find(&mut self, secret: &SecretDigest, now: u64) -> Option<(u64, &mut T)> {
        self.0
            .iter_mut()
            .find(|one| one.secret.matches(secret))
            .filter(|one| within(one.made, now, TOKEN_FOR))
            .map(|one| (one.made, &mut one.what))
    }

    pub(super) fn forget(&mut self, which: impl Fn(&T) -> bool) {
        self.0.retain(|one| !which(&one.what));
    }
}
