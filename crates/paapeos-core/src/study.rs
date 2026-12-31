//! Study: decks of cards and spaced repetition, per person, kept in
//! paapeOS's own database with no outside service (ADR 26).
//!
//! # The algorithm: SM-2
//!
//! Reviews are scheduled with SM-2, the algorithm Piotr Woźniak published
//! in 1987 for the second version of his program, unchanged but for integer
//! arithmetic (the ease is kept in thousandths) and four answers instead of six grades:
//!
//! | Answer | Quality `q` |
//! |---|---|
//! | [`Grade::Again`]: not remembered | 1 |
//! | [`Grade::Hard`]: remembered with serious difficulty | 3 |
//! | [`Grade::Good`]: remembered after some hesitation | 4 |
//! | [`Grade::Easy`]: remembered at once | 5 |
//!
//! A new card has repetition `n = 0`, interval `I = 0` and ease
//! `EF = 2.5`. After an answer of quality `q`:
//!
//! - if `q < 3`, the card starts again: `n = 0`, `I = 1` day, `EF` is
//!   kept, and it counts as a lapse;
//! - otherwise `n` grows by one and `I(1) = 1`, `I(2) = 6`,
//!   `I(n) = ceil(I(n-1) × EF)` for `n > 2`, and then
//!   `EF' = EF + (0.1 − (5 − q) × (0.08 + (5 − q) × 0.02))`, never below
//!   1.3.
//!
//! The card is due `I` days after the answer. [`review`] is that function,
//! pure, and the use case only stores what it returns.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::study::{review, Grade, Schedule, DAY};
//!
//! let new = Schedule::new(0);
//! let first = review(&new, Grade::Good, 0);
//! assert_eq!((first.repetitions, first.interval_days, first.due), (1, 1, DAY));
//! let second = review(&first, Grade::Good, DAY);
//! assert_eq!(second.interval_days, 6);
//! let third = review(&second, Grade::Good, 7 * DAY);
//! assert_eq!(third.interval_days, 15); // ceil(6 × 2.5)
//! let lapse = review(&third, Grade::Again, 22 * DAY);
//! assert_eq!((lapse.repetitions, lapse.interval_days, lapse.lapses), (0, 1, 1));
//! ```

use crate::ports::ProviderResult;
use serde::{Deserialize, Serialize};

/// A day, in seconds.
pub const DAY: u64 = 86_400;
/// The ease of a new card, in thousandths (2.5).
pub const START_EASE: u32 = 2500;
/// The lowest ease, in thousandths (1.3).
pub const MIN_EASE: u32 = 1300;
/// The longest interval, in days (about a hundred years).
pub const MAX_INTERVAL: u32 = 36_500;
/// The most decks a person keeps.
pub const MAX_DECKS: usize = 100;
/// The most cards in one deck.
pub const MAX_CARDS: usize = 10_000;
/// The longest deck name, in characters.
pub const NAME_MAX: usize = 100;
/// The longest side of a card, in characters.
pub const SIDE_MAX: usize = 2000;
/// How many due cards one session hands out at most.
pub const SESSION: usize = 50;

/// A deck's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeckId(pub u64);

/// A card's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CardId(pub u64);

/// How well a card was remembered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grade {
    /// Not remembered (quality 1).
    Again,
    /// Remembered with serious difficulty (quality 3).
    Hard,
    /// Remembered after some hesitation (quality 4).
    Good,
    /// Remembered at once (quality 5).
    Easy,
}

impl Grade {
    /// Its SM-2 quality, from 0 to 5.
    #[must_use]
    pub fn quality(self) -> u32 {
        match self {
            Grade::Again => 1,
            Grade::Hard => 3,
            Grade::Good => 4,
            Grade::Easy => 5,
        }
    }
}

/// Where a card stands in its repetitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    /// Correct answers in a row since the last lapse.
    pub repetitions: u32,
    /// Days from the last answer to the next review.
    pub interval_days: u32,
    /// The ease, in thousandths.
    pub ease: u32,
    /// When it is next due, in seconds since 1970.
    pub due: u64,
    /// When it was last answered.
    pub last: Option<u64>,
    /// How many times it was forgotten.
    pub lapses: u32,
}

impl Schedule {
    /// A new card, due at `now`.
    #[must_use]
    pub fn new(now: u64) -> Schedule {
        Schedule {
            repetitions: 0,
            interval_days: 0,
            ease: START_EASE,
            due: now,
            last: None,
            lapses: 0,
        }
    }
}

/// The schedule after answering `grade` at `now` (SM-2, see the module).
#[must_use]
pub fn review(schedule: &Schedule, grade: Grade, now: u64) -> Schedule {
    let q = grade.quality();
    let mut next = *schedule;
    next.last = Some(now);
    if q < 3 {
        next.repetitions = 0;
        next.interval_days = 1;
        next.lapses = next.lapses.saturating_add(1);
    } else {
        next.repetitions = next.repetitions.saturating_add(1);
        next.interval_days = match next.repetitions {
            1 => 1,
            2 => 6,
            _ => {
                // ceil(I × EF / 1000), in integers.
                let product = u64::from(schedule.interval_days.max(1)) * u64::from(schedule.ease);
                let days = product.div_ceil(1000);
                u32::try_from(days).unwrap_or(MAX_INTERVAL)
            }
        }
        .min(MAX_INTERVAL);
        // EF' = EF + 0.1 - (5-q)(0.08 + (5-q)0.02), in thousandths.
        let miss = 5 - q;
        let change = 100_i64 - i64::from(miss * (80 + miss * 20));
        let ease = (i64::from(schedule.ease) + change).max(i64::from(MIN_EASE));
        next.ease = u32::try_from(ease).unwrap_or(START_EASE);
    }
    next.due = now.saturating_add(u64::from(next.interval_days) * DAY);
    next
}

/// One deck of a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deck {
    /// Its id.
    pub id: DeckId,
    /// The person it belongs to.
    pub owner: String,
    /// Its name.
    pub name: String,
    /// When it was made, in seconds since 1970.
    pub created: u64,
}

/// One card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    /// Its id.
    pub id: CardId,
    /// Its deck.
    pub deck: DeckId,
    /// What is asked.
    pub front: String,
    /// The answer.
    pub back: String,
    /// Where it stands.
    pub schedule: Schedule,
}

/// A deck with its counts, in `GET /api/v1/study`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckSummary {
    /// The deck.
    pub deck: Deck,
    /// Its cards.
    pub cards: u64,
    /// Of those, the ones due now.
    pub due: u64,
    /// Of those, the ones never answered.
    pub new: u64,
    /// When the next card is due, when none is now.
    pub next_due: Option<u64>,
    /// Of those, the ones answered since the day began ([`done_today`]).
    #[serde(default)]
    pub done: u64,
}

/// How many of `cards` were answered since the day of `now` began, in UTC, and
/// are not due again yet: what was done of the reviews of the day. The server
/// does not know where its reader is, so the day is its own.
///
/// # Examples
///
/// ```
/// use paapeos_core::study::{done_today, review, Card, CardId, DeckId, Grade, Schedule, DAY};
///
/// let noon = 10 * DAY + DAY / 2;
/// let card = |schedule| Card {
///     id: CardId(1),
///     deck: DeckId(1),
///     front: "la llave".into(),
///     back: "the key".into(),
///     schedule,
/// };
/// let new = card(Schedule::new(noon));
/// let answered = card(review(&new.schedule, Grade::Good, noon));
/// let yesterday = card(review(&new.schedule, Grade::Good, noon - DAY));
/// assert_eq!(done_today(&[new, answered, yesterday], noon + 60), 1);
/// ```
#[must_use]
pub fn done_today(cards: &[Card], now: u64) -> u64 {
    let today = now - now % DAY;
    let done = |card: &&Card| {
        let answered = card.schedule.last.is_some_and(|last| last >= today);
        answered && card.schedule.due > now
    };
    cards.iter().filter(done).count() as u64
}

/// `GET /api/v1/study`: the caller's decks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudyView {
    /// Who they belong to; `None` for a caller with no name, who has none.
    pub person: Option<String>,
    /// The decks, by name.
    pub decks: Vec<DeckSummary>,
    /// When it was read, in seconds since 1970.
    pub now: u64,
}

/// `POST /api/v1/study/decks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewDeck {
    /// The deck's name.
    pub name: String,
}

/// `POST /api/v1/study/decks/{id}/cards`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewCard {
    /// What is asked.
    pub front: String,
    /// The answer.
    pub back: String,
}

/// `PUT /api/v1/study/cards/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateCard {
    /// What is asked.
    pub front: String,
    /// The answer.
    pub back: String,
}

/// `POST /api/v1/study/cards/{id}/review`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewRequest {
    /// How well it was remembered.
    pub grade: Grade,
}

/// Why the study use cases refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StudyRefusalKind {
    /// The caller has no name, so no decks.
    Anonymous,
    /// No deck or card of the caller has that id.
    NotFound,
    /// A name or a side breaks a rule.
    Invalid,
    /// Too many decks or cards.
    Full,
    /// The store could not be read or written.
    Unavailable,
    /// A kind this build does not know.
    #[serde(other)]
    Unknown,
}

/// A refusal: `{"error": true, "kind", "message"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudyRefusal {
    /// Always `true`.
    pub error: bool,
    /// Why.
    pub kind: StudyRefusalKind,
    /// A sentence for people.
    pub message: String,
}

impl StudyRefusal {
    /// A refusal of `kind`.
    #[must_use]
    pub fn new(kind: StudyRefusalKind, message: impl Into<String>) -> StudyRefusal {
        StudyRefusal {
            error: true,
            kind,
            message: message.into(),
        }
    }
}

/// `text` trimmed, when it has from 1 to `max` characters and no control
/// character but new lines and tabs.
///
/// # Errors
///
/// A sentence that names `what` and the rule.
pub fn clean_text(text: &str, max: usize, what: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > max {
        return Err(format!("{what} has from 1 to {max} characters"));
    }
    if text
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(format!("{what} has no control characters"));
    }
    Ok(text.to_string())
}

/// Where decks and cards are kept. Every call names the person they
/// belong to and touches nothing of anyone else's.
#[crate::async_trait]
pub trait StudyStore: Send + Sync {
    /// `owner`'s decks.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`](crate::ports::ProviderError) when the store
    /// cannot be read.
    async fn decks(&self, owner: &str) -> ProviderResult<Vec<Deck>>;

    /// Makes a deck for `owner`.
    ///
    /// # Errors
    ///
    /// As [`decks`](Self::decks).
    async fn create_deck(&self, owner: &str, name: &str, now: u64) -> ProviderResult<Deck>;

    /// Removes `owner`'s deck and its cards; `false` when there was none.
    ///
    /// # Errors
    ///
    /// As [`decks`](Self::decks).
    async fn delete_deck(&self, owner: &str, deck: DeckId) -> ProviderResult<bool>;

    /// The cards of `owner`'s deck, by id; `None` when there is no such deck.
    ///
    /// # Errors
    ///
    /// As [`decks`](Self::decks).
    async fn cards(&self, owner: &str, deck: DeckId) -> ProviderResult<Option<Vec<Card>>>;

    /// Adds a card to `owner`'s deck; `None` when there is no such deck.
    ///
    /// # Errors
    ///
    /// As [`decks`](Self::decks).
    async fn add_card(
        &self,
        owner: &str,
        deck: DeckId,
        front: &str,
        back: &str,
        now: u64,
    ) -> ProviderResult<Option<Card>>;

    /// One of `owner`'s cards.
    ///
    /// # Errors
    ///
    /// As [`decks`](Self::decks).
    async fn card(&self, owner: &str, card: CardId) -> ProviderResult<Option<Card>>;

    /// Changes what one of `owner`'s cards asks and answers, keeping its
    /// schedule; `None` when it is not `owner`'s.
    ///
    /// # Errors
    ///
    /// As [`decks`](Self::decks).
    async fn update_card(
        &self,
        owner: &str,
        card: CardId,
        front: &str,
        back: &str,
    ) -> ProviderResult<Option<Card>>;

    /// Writes a card's schedule back; `false` when it is not `owner`'s.
    ///
    /// # Errors
    ///
    /// As [`decks`](Self::decks).
    async fn reschedule(
        &self,
        owner: &str,
        card: CardId,
        schedule: Schedule,
    ) -> ProviderResult<bool>;

    /// Removes one of `owner`'s cards; `false` when there was none.
    ///
    /// # Errors
    ///
    /// As [`decks`](Self::decks).
    async fn delete_card(&self, owner: &str, card: CardId) -> ProviderResult<bool>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_follows_sm2_and_never_falls_below_its_floor() {
        let mut schedule = Schedule::new(0);
        schedule = review(&schedule, Grade::Easy, 0);
        assert_eq!(schedule.ease, 2600);
        schedule = review(&schedule, Grade::Good, DAY);
        assert_eq!(schedule.ease, 2600);
        schedule = review(&schedule, Grade::Hard, 7 * DAY);
        assert_eq!(schedule.ease, 2460);
        for day in 0..20 {
            schedule = review(&schedule, Grade::Hard, day * DAY);
        }
        assert_eq!(schedule.ease, MIN_EASE);
        // A lapse keeps the ease.
        let lapsed = review(&schedule, Grade::Again, 30 * DAY);
        assert_eq!(lapsed.ease, MIN_EASE);
        assert_eq!(lapsed.due, 31 * DAY);
    }

    #[test]
    fn intervals_are_bounded() {
        let mut schedule = Schedule::new(0);
        schedule.repetitions = 10;
        schedule.interval_days = MAX_INTERVAL;
        let next = review(&schedule, Grade::Easy, 0);
        assert_eq!(next.interval_days, MAX_INTERVAL);
    }

    #[test]
    fn texts_are_checked() {
        assert_eq!(clean_text(" a ", 5, "x"), Ok("a".into()));
        assert!(clean_text("", 5, "x").is_err());
        assert!(clean_text("abcdef", 5, "x").is_err());
        assert!(clean_text("a\u{0}", 5, "x").is_err());
    }
}
