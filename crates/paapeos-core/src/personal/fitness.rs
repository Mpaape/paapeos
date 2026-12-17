//! Health and fitness: body weight over time and the workouts done, read
//! from a training log. Sensitive (ADR 25).

use crate::personal::money::Decimal;
use serde::{Deserialize, Serialize};

/// The unit a weight is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WeightUnit {
    /// Kilograms.
    Kg,
    /// Pounds.
    Lb,
    /// A unit this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl WeightUnit {
    /// How it is written after a number: `kg`, `lb`.
    #[must_use]
    pub fn symbol(self) -> &'static str {
        match self {
            WeightUnit::Kg => "kg",
            WeightUnit::Lb => "lb",
            WeightUnit::Unknown => "",
        }
    }
}

/// One weighing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Weighing {
    /// The day, `YYYY-MM-DD`.
    pub date: String,
    /// The weight, exactly as recorded.
    pub weight: Decimal,
}

/// How a workout felt, as the person recorded it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Impression {
    /// Went badly.
    Bad,
    /// Neither good nor bad.
    Neutral,
    /// Went well.
    Good,
    /// Nothing recorded, or a value this build does not know.
    #[serde(other)]
    Unknown,
}

impl Impression {
    /// Its name in the JSON API and in translations (`fitness.impression.<slug>`).
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Impression::Bad => "bad",
            Impression::Neutral => "neutral",
            Impression::Good => "good",
            Impression::Unknown => "unknown",
        }
    }
}

/// One workout done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workout {
    /// The day it started, `YYYY-MM-DD`.
    pub date: String,
    /// How it felt.
    pub impression: Impression,
}

/// Body weight and workouts, newest first. Free-text notes are never read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fitness {
    /// The unit every weight is in.
    pub unit: WeightUnit,
    /// The newest weighings, newest first.
    pub weighings: Vec<Weighing>,
    /// The newest workouts, newest first.
    pub workouts: Vec<Workout>,
}

impl Fitness {
    /// The newest weight, and how it changed since the oldest weighing
    /// listed; `None` without weighings.
    #[must_use]
    pub fn latest(&self) -> Option<(&Weighing, Option<Decimal>)> {
        let newest = self.weighings.first()?;
        let change = self
            .weighings
            .last()
            .filter(|_| self.weighings.len() > 1)
            .and_then(|oldest| newest.weight.checked_sub(oldest.weight));
        Some((newest, change))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weighing(date: &str, weight: &str) -> Weighing {
        Weighing {
            date: date.into(),
            weight: weight.parse().unwrap(),
        }
    }

    #[test]
    fn the_change_is_exact_and_needs_two_weighings() {
        let fitness = Fitness {
            unit: WeightUnit::Kg,
            weighings: vec![
                weighing("2026-12-15", "80.1"),
                weighing("2026-12-01", "80.3"),
            ],
            workouts: Vec::new(),
        };
        let (newest, change) = fitness.latest().unwrap();
        assert_eq!(newest.date, "2026-12-15");
        assert_eq!(change.unwrap().to_string(), "-0.2");
        let one = Fitness {
            weighings: vec![weighing("2026-12-15", "80.1")],
            ..fitness.clone()
        };
        assert_eq!(one.latest().unwrap().1, None);
        let none = Fitness {
            weighings: Vec::new(),
            ..fitness
        };
        assert!(none.latest().is_none());
    }
}
