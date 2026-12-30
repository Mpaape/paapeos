//! The last 24 hours, and what failed in them.

use super::cells::{self, largest, resample, share, Pen, Sign};
use super::Look;
use crate::render::Role;
use paapeos_core::presentation::figure::Span;
use ratatui::style::Style;

/// One cell an hour of a day: `×` while something was stopped, `✓` when it
/// was solved in it, `·` where nothing is known.
pub(super) fn day_cells(
    pen: &Pen<'_>,
    now: u64,
    slots: &[Option<f64>],
    spans: &[Span],
    n: u16,
) -> Vec<(char, Style)> {
    let known = resample(slots, usize::from(n));
    strip_states(now, spans, n)
        .into_iter()
        .zip(known.into_iter().map(Some).chain(std::iter::repeat(None)))
        .map(|(state, known)| match state {
            DayState::Failed => Sign::Stopped.cell(pen.theme),
            DayState::Solved => ('✓', pen.theme.role(Role::Muted)),
            DayState::Fine if !slots.is_empty() && known == Some(None) => {
                Sign::Unread.cell(pen.theme)
            }
            DayState::Fine => ('■', pen.theme.role(Role::Plain)),
        })
        .collect()
}

/// How one part of a day was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DayState {
    Fine,
    Solved,
    Failed,
}

/// The seconds of the day a [`Figure::Day`] shows.
pub(super) const DAY: u64 = 24 * 3600;

/// The state of each of `n` equal parts of the day that ends `now`. What
/// failed for less than a part still shows in one.
fn strip_states(now: u64, spans: &[Span], n: u16) -> Vec<DayState> {
    let start = now.saturating_sub(DAY);
    let mut states = vec![DayState::Fine; usize::from(n)];
    // The nearest cell; the last one at most.
    let cell = |at: u64| {
        let into = at.clamp(start, now) - start;
        usize::try_from((into * u64::from(n) + DAY / 2) / DAY).unwrap_or(0)
    };
    for span in spans {
        let state = if span.solved || span.to.is_some() {
            DayState::Solved
        } else {
            DayState::Failed
        };
        let to = span.to.unwrap_or(now);
        if to < start || n == 0 {
            continue;
        }
        let from = cell(span.from).min(states.len() - 1);
        let to = cell(to).clamp(from + 1, states.len());
        for one in &mut states[from..to] {
            if *one != DayState::Failed {
                *one = state;
            }
        }
    }
    states
}

/// A day as a strip of `w` cells in two rows, its hours under it: what
/// failed is two rows tall, what was solved one and a half.
pub fn strip(
    pen: &mut Pen<'_>,
    (x, y, w): (u16, u16, u16),
    now: u64,
    slots: &[Option<f64>],
    spans: &[Span],
    look: Look<'_>,
) {
    let known = resample(slots, usize::from(w));
    let most = largest(&known);
    let states = strip_states(now, spans, w);
    for (at, (state, known)) in (0u16..).zip(states.into_iter().zip(known)) {
        match state {
            DayState::Failed => {
                let bad = pen.theme.role(Role::Bad);
                pen.set(x + at, y, '█', bad);
                pen.set(x + at, y + 1, '█', bad);
            }
            DayState::Solved => {
                let warn = pen.theme.role(Role::Warn);
                pen.set(x + at, y, '▄', warn);
                pen.set(x + at, y + 1, '█', warn);
            }
            DayState::Fine => match known {
                None if !slots.is_empty() => {
                    pen.set(x + at, y + 1, '·', pen.theme.role(Role::Muted));
                }
                known => {
                    let level = known.map_or(0.0, |value| share(value, most) * 3.0);
                    let c = ['▁', '▂', '▃', '▄'][usize::from(cells::cells(level).min(3))];
                    // On a console the lowest would be nothing at all.
                    let c = if pen.theme.console() { '▄' } else { c };
                    pen.set(x + at, y + 1, c, pen.theme.role(Role::Plain));
                }
            },
        }
    }
    let muted = pen.theme.role(Role::Muted);
    for quarter in 0..4u16 {
        let at = now.saturating_sub(DAY) + DAY / 4 * u64::from(quarter);
        pen.text(x + w / 4 * quarter, y + 2, &look.hour(at), muted, 6);
    }
    let word = look.texts.t("tui.now");
    pen.right(x + w, y + 2, &word, pen.theme.now());
}
