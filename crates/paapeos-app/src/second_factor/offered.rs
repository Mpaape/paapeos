//! Whether a user was asked already, right after signing in, to turn the
//! second factor on (ADR 90). Each user is asked once, whatever the device:
//! what they answered is kept with their generation, so that somebody added
//! again under a freed name is asked too.

use super::{SecondFactorError, SecondFactors};
use crate::passwords::Holder;
use serde::{Deserialize, Serialize};

/// Where it is kept.
const PREFIX: &str = "second-factor-offer/";

#[derive(Serialize, Deserialize)]
struct Answered {
    generation: u64,
    /// When, in unix seconds.
    at: u64,
}

impl SecondFactors {
    /// Whether `who` answered the offer before.
    ///
    /// # Errors
    ///
    /// When the store cannot say.
    pub async fn was_offered(&self, who: Holder<'_>) -> Result<bool, SecondFactorError> {
        let kept = self.state.get(&format!("{PREFIX}{}", who.name)).await?;
        // One that cannot be read is no answer: the worst is to be asked twice.
        let answered = kept.and_then(|bytes| serde_json::from_slice::<Answered>(&bytes).ok());
        Ok(answered.is_some_and(|one| one.generation == who.generation))
    }

    /// `who` answered the offer at `now`, with a yes or with a no.
    ///
    /// # Errors
    ///
    /// When that cannot be kept: they are asked once more, another day.
    pub async fn answered_offer(&self, who: Holder<'_>, now: u64) -> Result<(), SecondFactorError> {
        let answered = Answered {
            generation: who.generation,
            at: now,
        };
        let bytes = serde_json::to_vec(&answered)
            .map_err(|_| SecondFactorError::Unavailable("it cannot be written".into()))?;
        let key = format!("{PREFIX}{}", who.name);
        Ok(self.state.put(&key, bytes).await?)
    }
}
