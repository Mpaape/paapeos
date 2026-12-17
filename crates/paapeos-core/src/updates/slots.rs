//! When updates may run: the quiet nights and the monthly window, in UTC.

use super::settings::{minutes, Nights, Weekday, Window};
use crate::model::time::{civil_from_days, days_from_civil};

const DAY: u64 = 86_400;

/// A span of time, `[start, end)` in unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    /// When it starts.
    pub start: u64,
    /// When it ends.
    pub end: u64,
}

impl Slot {
    /// Whether `now` is inside it.
    #[must_use]
    pub fn holds(&self, now: u64) -> bool {
        self.start <= now && now < self.end
    }
}

/// The day of the week of a day since 1970 (which began on a Thursday).
#[must_use]
pub fn weekday(days: u64) -> Weekday {
    Weekday::from_index(days + 3)
}

/// The quiet night that holds `now`, or the next one.
///
/// # Examples
///
/// ```
/// use paapeos_core::updates::settings::Nights;
/// use paapeos_core::updates::slots::night;
///
/// let nights = Nights::default(); // 02:00 to 05:00
/// let noon = 86_400 * 10 + 12 * 3600;
/// let slot = night(&nights, noon);
/// assert_eq!(slot.start, 86_400 * 11 + 2 * 3600);
/// assert_eq!(slot.end, 86_400 * 11 + 5 * 3600);
/// assert!(night(&nights, slot.start + 60).holds(slot.start + 60));
/// ```
#[must_use]
pub fn night(nights: &Nights, now: u64) -> Slot {
    let start = minutes(&nights.start).unwrap_or(120) * 60;
    let end = minutes(&nights.end).unwrap_or(300) * 60;
    let length = if end > start {
        end - start
    } else {
        DAY - start + end
    };
    let today = now / DAY * DAY;
    // The night that began yesterday may still hold now.
    for base in [today.saturating_sub(DAY), today, today + DAY] {
        let slot = Slot {
            start: base + start,
            end: base + start + length,
        };
        if now < slot.end {
            return slot;
        }
    }
    Slot {
        start: today + 2 * DAY + start,
        end: today + 2 * DAY + start + length,
    }
}

/// The day (since 1970) of the window in `year`/`month`.
fn window_day(window: &Window, year: u64, month: u64) -> u64 {
    let first = days_from_civil(year, month, 1);
    let offset = (window.weekday.index() + 7 - weekday(first).index()) % 7;
    let first_match = first + offset;
    if window.week >= 5 {
        let (next_year, next_month) = if month == 12 {
            (year + 1, 1)
        } else {
            (year, month + 1)
        };
        let next_first = days_from_civil(next_year, next_month, 1);
        let mut day = first_match;
        while day + 7 < next_first {
            day += 7;
        }
        day
    } else {
        first_match + 7 * (u64::from(window.week) - 1)
    }
}

/// The monthly window that holds `now`, or the next one.
///
/// # Examples
///
/// ```
/// use paapeos_core::updates::settings::Window;
/// use paapeos_core::updates::slots::window;
/// use paapeos_core::model::time::rfc3339;
///
/// // 2026-12-17 is a Thursday; the first Sunday of January 2027 is the 3rd.
/// let now = paapeos_core::model::time::unix("2026-12-17T10:00:00Z").unwrap();
/// let slot = window(&Window::default(), now);
/// assert_eq!(rfc3339(slot.start), "2027-01-03T03:00:00Z");
/// assert_eq!(slot.end - slot.start, 3 * 3600);
/// ```
#[must_use]
pub fn window(window: &Window, now: u64) -> Slot {
    let start_minutes = minutes(&window.start).unwrap_or(180) * 60;
    let length = u64::from(window.hours.clamp(1, 24)) * 3600;
    let (mut year, mut month, _) = civil_from_days(now / DAY);
    // This month's window, then the next ones; one of the first two holds.
    for _ in 0..3 {
        let start = window_day(window, year, month) * DAY + start_minutes;
        let slot = Slot {
            start,
            end: start + length,
        };
        if now < slot.end {
            return slot;
        }
        if month == 12 {
            year += 1;
            month = 1;
        } else {
            month += 1;
        }
    }
    let start = window_day(window, year, month) * DAY + start_minutes;
    Slot {
        start,
        end: start + length,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::time::{rfc3339, unix};

    fn at(text: &str) -> u64 {
        unix(text).unwrap()
    }

    #[test]
    fn the_first_sunday_of_each_month() {
        let w = Window::default();
        assert_eq!(
            rfc3339(window(&w, at("2027-01-03T04:00:00Z")).start),
            "2027-01-03T03:00:00Z",
            "inside the window, it is the one that holds now"
        );
        assert_eq!(
            rfc3339(window(&w, at("2027-01-03T06:00:00Z")).start),
            "2027-02-07T03:00:00Z"
        );
        assert_eq!(
            rfc3339(window(&w, at("2027-12-10T00:00:00Z")).start),
            "2028-01-02T03:00:00Z",
            "across the year"
        );
    }

    #[test]
    fn the_last_and_the_third_weekday() {
        let last = Window {
            week: 5,
            weekday: Weekday::Fri,
            start: "22:30".into(),
            hours: 2,
        };
        // The last Friday of December 2026 is the 25th.
        assert_eq!(
            rfc3339(window(&last, at("2026-12-17T00:00:00Z")).start),
            "2026-12-25T22:30:00Z"
        );
        let third = Window {
            week: 3,
            weekday: Weekday::Wed,
            ..Window::default()
        };
        // The third Wednesday of January 2027 is the 20th.
        assert_eq!(
            rfc3339(window(&third, at("2026-12-31T00:00:00Z")).start),
            "2027-01-20T03:00:00Z"
        );
    }

    #[test]
    fn nights_across_midnight() {
        let nights = Nights {
            start: "23:00".into(),
            end: "04:00".into(),
        };
        let slot = night(&nights, at("2027-01-05T01:00:00Z"));
        assert_eq!(rfc3339(slot.start), "2027-01-04T23:00:00Z");
        assert_eq!(rfc3339(slot.end), "2027-01-05T04:00:00Z");
        assert!(slot.holds(at("2027-01-05T01:00:00Z")));
        let next = night(&nights, at("2027-01-05T05:00:00Z"));
        assert_eq!(rfc3339(next.start), "2027-01-05T23:00:00Z");
    }

    #[test]
    fn weekdays_from_the_epoch() {
        assert_eq!(weekday(0), Weekday::Thu);
        assert_eq!(weekday(at("2026-12-20T00:00:00Z") / DAY), Weekday::Sun);
    }
}
