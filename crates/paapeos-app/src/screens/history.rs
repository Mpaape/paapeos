//! What the figures read of the numbers kept over time (ADR 88): the last day
//! by quarter of an hour, the last month by day, the value a day before, and
//! when a store would be full.
//!
//! The round that reads the overview records them ([`Service::sample_health`]),
//! each under the source that said it, so that a reader gets those of the
//! sources they see. On a new server, or one that keeps no history, there is
//! nothing to give, and a figure leaves the mark out.

use crate::Service;
use paapeos_core::ports::{Measure, MeasureKey, Resolution};

/// The id under which the health of a check is kept in the health history.
pub(crate) fn check_history_id(group: &str, name: &str) -> String {
    ["check", group, name].join("\u{1f}")
}

/// What a measure is of, named as the screens name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing<'a> {
    /// A machine, by its name: processor, memory and its root filesystem.
    Machine(&'a str),
    /// A pool of a machine: the space used.
    Pool {
        /// The machine's name.
        machine: &'a str,
        /// The pool's name.
        name: &'a str,
    },
    /// A disk of a machine: its temperature.
    Disk {
        /// The machine's name.
        machine: &'a str,
        /// The disk's device name.
        device: &'a str,
    },
    /// A check: how long it took to get its answer.
    Check {
        /// The check's group.
        group: &'a str,
        /// The check's name.
        name: &'a str,
    },
}

impl Thing<'_> {
    /// The series of `measure` of this thing as `source` reports it.
    pub(crate) fn key(self, source: &str, measure: Measure) -> MeasureKey {
        // A separator no name has.
        let thing = match self {
            Thing::Machine(name) => ["machine", source, name].join("\u{1f}"),
            Thing::Pool { machine, name } => ["pool", source, machine, name].join("\u{1f}"),
            Thing::Disk { machine, device } => ["disk", source, machine, device].join("\u{1f}"),
            Thing::Check { group, name } => ["check", source, group, name].join("\u{1f}"),
        };
        MeasureKey { thing, measure }
    }
}

/// The numbers kept, as one reader of a [`Service`] may see them.
#[derive(Clone, Copy)]
pub struct History<'a> {
    service: &'a Service,
    now: u64,
}

impl Service {
    /// What is kept of the numbers over time, up to `now` unix seconds.
    #[must_use]
    pub fn measures_at(&self, now: u64) -> History<'_> {
        History { service: self, now }
    }
}

impl History<'_> {
    /// The last day: 96 quarters of an hour, oldest first, each the mean of
    /// its readings or `None` without one. `None` when the day has none.
    pub async fn day(&self, thing: Thing<'_>, measure: Measure) -> Option<Vec<Option<f32>>> {
        self.series(thing, measure, Resolution::Quarter).await
    }

    /// The last month: 32 days from midnight UTC, the last one today, so the
    /// one 30 days ago is the second. `None` when the month has no reading.
    pub async fn month(&self, thing: Thing<'_>, measure: Measure) -> Option<Vec<Option<f32>>> {
        self.series(thing, measure, Resolution::Day).await
    }

    /// The value a day before: the oldest quarter of an hour of the day.
    pub async fn before(&self, thing: Thing<'_>, measure: Measure) -> Option<f32> {
        self.day(thing, measure).await?.first().copied().flatten()
    }

    async fn series(
        &self,
        thing: Thing<'_>,
        measure: Measure,
        resolution: Resolution,
    ) -> Option<Vec<Option<f32>>> {
        let service = self.service;
        let store = service
            .measures
            .as_ref()
            .filter(|_| service.retention.is_some())?;
        let providers = &service.providers;
        let sources: Vec<&str> = match thing {
            Thing::Check { .. } => providers.checks.iter().map(|one| &*one.source).collect(),
            _ => providers.machines.iter().map(|one| &*one.source).collect(),
        };
        for source in sources {
            let key = thing.key(source, measure);
            match store.recent(&key, resolution, self.now).await {
                Ok(slots) if slots.iter().any(Option::is_some) => return Some(slots),
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "the numbers kept cannot be read"),
            }
        }
        None
    }
}

/// How many of the last days say how fast a store fills.
const TREND_DAYS: usize = 7;

/// The days until a percentage reaches 100, at the slope of the last 7 days
/// of a [`History::month`]; `None` when it is flat or falling, or when fewer
/// than two of those days are known.
#[must_use]
pub fn full_in(month: &[Option<f32>]) -> Option<u32> {
    let recent = &month[month.len().saturating_sub(TREND_DAYS)..];
    let known: Vec<(f64, f64)> = (0u32..)
        .zip(recent)
        .filter_map(|(day, value)| value.map(|value| (f64::from(day), f64::from(value))))
        .collect();
    let &(_, latest) = known.last()?;
    let count = f64::from(u32::try_from(known.len()).ok()?);
    let mean_day = known.iter().map(|(day, _)| day).sum::<f64>() / count;
    let mean_value = known.iter().map(|(_, value)| value).sum::<f64>() / count;
    let spread: f64 = known.iter().map(|(day, _)| (day - mean_day).powi(2)).sum();
    let together: f64 = known
        .iter()
        .map(|(day, value)| (day - mean_day) * (value - mean_value))
        .sum();
    // One day alone has no spread and no slope. Under a thousandth of a
    // point a day is the noise of a flat series, not a store filling.
    let slope = together / spread;
    if !slope.is_finite() || slope < 0.001 {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "between 0 and 100 000"
    )]
    let days = ((100.0 - latest).clamp(0.0, 100.0) / slope).ceil() as u32;
    Some(days)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_in_is_none_when_it_does_not_rise() {
        let month = |last: &[Option<f32>]| {
            let mut month = vec![None; 32 - last.len()];
            month.extend_from_slice(last);
            month
        };
        let known = |values: &[f32]| month(&values.iter().copied().map(Some).collect::<Vec<_>>());
        assert_eq!(full_in(&month(&[])), None);
        assert_eq!(full_in(&known(&[50.0])), None, "one day has no slope");
        assert_eq!(full_in(&known(&[50.0; 7])), None, "flat");
        assert_eq!(full_in(&known(&[70.0, 65.0, 60.0])), None, "falling");
        // Two points a day, 40 to go.
        assert_eq!(full_in(&known(&[54.0, 56.0, 58.0, 60.0])), Some(20));
        // A day without a reading keeps its place.
        let gap = month(&[Some(54.0), None, Some(58.0), Some(60.0)]);
        assert_eq!(full_in(&gap), Some(20));
        // Only the last 7 days count: a fall before them does not.
        let mut recovered = vec![90.0, 90.0];
        recovered.extend([10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0]);
        assert_eq!(full_in(&known(&recovered)), Some(3));
        assert_eq!(full_in(&known(&[99.0, 100.0])), Some(0));
    }
}
