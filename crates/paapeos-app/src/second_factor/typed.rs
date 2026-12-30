//! The passwords that were typed a moment ago, each in its own session: who
//! signed in with theirs is not asked for it again to turn the second factor
//! on (ADR 90).
//!
//! In memory, for as long as the proof lasts, and noted only where somebody
//! typed: a browser opened again with a button, a device that another one let
//! in and the identity provider leave nothing here. After a restart the
//! password is asked again.

use super::{SecondFactors, PROVED_FOR};
use crate::passwords::Holder;
use std::sync::PoisonError;

/// The most that are known at once.
const MOST: usize = 1024;

/// One password that was right.
pub(super) struct Typed {
    session: String,
    name: String,
    generation: u64,
    at: u64,
}

impl SecondFactors {
    /// The password of `who` was typed at `at` to open `session`, or chosen
    /// in it.
    pub fn note_typed(&self, who: Holder<'_>, session: &str, at: u64) {
        let mut typed = self.typed.lock().unwrap_or_else(PoisonError::into_inner);
        typed.retain(|one| at < one.at.saturating_add(PROVED_FOR) && one.session != session);
        if typed.len() >= MOST {
            typed.remove(0);
        }
        typed.push(Typed {
            session: session.to_string(),
            name: who.name.to_string(),
            generation: who.generation,
            at,
        });
    }

    /// When the password of `who` was typed in `session`, while that is less
    /// than [`PROVED_FOR`] seconds before `now`.
    #[must_use]
    pub fn typed_at(&self, who: Holder<'_>, session: &str, now: u64) -> Option<u64> {
        let typed = self.typed.lock().unwrap_or_else(PoisonError::into_inner);
        typed
            .iter()
            .find(|one| {
                one.session == session && one.name == who.name && one.generation == who.generation
            })
            .map(|one| one.at)
            .filter(|at| now < at.saturating_add(PROVED_FOR))
    }

    /// Forgets what `session` proved: the password that was typed in it, and
    /// the key it was shown on that proof. It was signed out and is about to
    /// be opened again with a button, by whoever holds that browser now.
    pub fn forget_proved(&self, session: &str) {
        let mut typed = self.typed.lock().unwrap_or_else(PoisonError::into_inner);
        typed.retain(|one| one.session != session);
        drop(typed);
        let mut setups = self.setups.lock().unwrap_or_else(PoisonError::into_inner);
        setups.retain(|one| one.session != session);
    }
}
