//! An app's events, paged by cursor the way the core asks for them.

use crate::protocol::{AppEvent, EventsAnswer};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// The most events the core reads in one call.
pub const EVENTS_PER_PAGE: usize = 100;

/// The events of an app, in memory, the newest `capacity` kept. Each has the
/// number after the one before, and the cursor is the number of the last
/// event sent, as text.
///
/// The core keeps the cursor it was given and asks with it next, so an
/// event is sent once. A log begins to count at the time it is made, in
/// microseconds, so that a program that starts again goes on from higher
/// numbers and what happens then is after the cursor the core kept. A cursor
/// this log cannot read, or one that is ahead of it, starts from the oldest
/// event kept: an event may then be sent twice, never lost.
///
/// # Examples
///
/// ```
/// use paapeos_app_sdk::EventLog;
///
/// let log = EventLog::new(1000);
/// log.push("added", "docs", "A bookmark was added: Docs.", None);
/// let first = log.page("");
/// assert_eq!(first.events.len(), 1);
/// assert!(log.page(&first.next).events.is_empty());
/// ```
#[derive(Debug)]
pub struct EventLog {
    capacity: usize,
    inner: Mutex<Inner>,
}

#[derive(Debug)]
struct Inner {
    /// The number of the newest event; before any, where the count begins.
    last: u64,
    events: VecDeque<(u64, AppEvent)>,
}

impl EventLog {
    /// An empty log that keeps the newest `capacity` events (at least one).
    #[must_use]
    pub fn new(capacity: usize) -> EventLog {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_micros());
        EventLog::counting_from(capacity, u64::try_from(now).unwrap_or(0))
    }

    fn counting_from(capacity: usize, last: u64) -> EventLog {
        EventLog {
            capacity: capacity.max(1),
            inner: Mutex::new(Inner {
                last,
                events: VecDeque::new(),
            }),
        }
    }

    /// Appends an event, and returns its number.
    pub fn push(&self, id: &str, key: &str, text: &str, url: Option<&str>) -> u64 {
        self.append(AppEvent {
            id: id.to_string(),
            key: key.to_string(),
            text: text.to_string(),
            url: url.map(ToString::to_string),
            resolved: false,
        })
    }

    /// Appends an event that ends earlier ones with the same key.
    pub fn resolve(&self, id: &str, key: &str, text: &str) -> u64 {
        self.append(AppEvent {
            id: id.to_string(),
            key: key.to_string(),
            text: text.to_string(),
            url: None,
            resolved: true,
        })
    }

    /// Appends any event, and returns its number.
    pub fn append(&self, event: AppEvent) -> u64 {
        let mut inner = self.lock();
        inner.last += 1;
        let number = inner.last;
        inner.events.push_back((number, event));
        while inner.events.len() > self.capacity {
            inner.events.pop_front();
        }
        number
    }

    /// The events after `after`, oldest first, at most
    /// [`EVENTS_PER_PAGE`], and the cursor to ask with next. With nothing
    /// new, the cursor is `after` itself (or the newest number, for a
    /// cursor this log cannot read).
    #[must_use]
    pub fn page(&self, after: &str) -> EventsAnswer {
        let inner = self.lock();
        let from = match after.trim().parse::<u64>() {
            Ok(number) if number <= inner.last => number,
            _ if after.trim().is_empty() => 0,
            // Unreadable, or ahead of this log: from the oldest kept.
            _ => 0,
        };
        let events: Vec<(u64, AppEvent)> = inner
            .events
            .iter()
            .filter(|(number, _)| *number > from)
            .take(EVENTS_PER_PAGE)
            .cloned()
            .collect();
        let next = events
            .last()
            .map_or(from, |(number, _)| *number)
            .to_string();
        EventsAnswer {
            events: events.into_iter().map(|(_, event)| event).collect(),
            next,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Default for EventLog {
    fn default() -> EventLog {
        EventLog::new(1000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_event_is_sent_once_in_order() {
        let log = EventLog::counting_from(10, 0);
        for n in 1..=3 {
            log.push("added", &n.to_string(), "added", None);
        }
        let first = log.page("");
        assert_eq!(first.events.len(), 3);
        assert_eq!(first.next, "3");
        log.push("added", "4", "added", None);
        let second = log.page(&first.next);
        assert_eq!(second.events.len(), 1);
        assert_eq!(second.events[0].key, "4");
        assert_eq!(second.next, "4");
        let nothing = log.page(&second.next);
        assert!(nothing.events.is_empty());
        assert_eq!(nothing.next, "4");
    }

    #[test]
    fn a_page_holds_at_most_a_hundred_and_the_cursor_moves() {
        let log = EventLog::counting_from(500, 0);
        for n in 0..250 {
            log.push("added", &n.to_string(), "added", None);
        }
        let first = log.page("");
        assert_eq!(first.events.len(), EVENTS_PER_PAGE);
        assert_eq!(first.next, "100");
        let second = log.page(&first.next);
        assert_eq!(second.events[0].key, "100");
    }

    /// More happens after the restart than was told before it, so that a
    /// count begun again would have passed the cursor.
    #[test]
    fn a_program_started_again_loses_no_event() {
        let before = EventLog::new(10);
        before.push("added", "before", "added", None);
        let cursor = before.page("").next;
        std::thread::sleep(std::time::Duration::from_millis(2));
        let again = EventLog::new(10);
        for n in 1..=3 {
            again.push("added", &n.to_string(), "added", None);
        }
        let page = again.page(&cursor);
        let keys: Vec<&str> = page.events.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, ["1", "2", "3"]);
    }

    #[test]
    fn an_unreadable_cursor_starts_from_the_oldest_kept() {
        let log = EventLog::counting_from(2, 0);
        for n in 1..=3 {
            log.push("added", &n.to_string(), "added", None);
        }
        for cursor in ["garbage", "99", "-1"] {
            let page = log.page(cursor);
            let keys: Vec<&str> = page.events.iter().map(|e| e.key.as_str()).collect();
            assert_eq!(keys, ["2", "3"], "{cursor}");
            assert_eq!(page.next, "3");
        }
    }
}
