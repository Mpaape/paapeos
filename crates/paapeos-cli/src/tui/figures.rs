//! The figure of a screen ([`Figure`], ADR 88) in cells: one arm a kind.
//!
//! [`paint`] draws it whole, on the screen it answers; [`row`] draws it in
//! one to four rows, as an area of the overview; [`sign`] says whether
//! anything in it is wrong. What each looks like is in
//! `docs/explanation/tui-design.md`.

pub mod cells;
mod whole;

use crate::render::Role;
use crate::text::clean;
use crate::Texts;
use cells::{largest, resample, share, Ink, Pen, Sign};
use jiff::tz::TimeZone;
use jiff::Timestamp;
use paapeos_core::presentation::figure::{Extent, Figure, Gauged, Pool, Reached, Span};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{Block, Target};
use ratatui::style::Style;

pub use whole::paint;

/// What a drawing needs besides its data.
#[derive(Clone, Copy)]
pub struct Look<'a> {
    /// The words, in the reader's language.
    pub texts: &'a Texts,
    /// Where the reader's hours are.
    pub zone: &'a TimeZone,
    /// The present, seconds since 1970, UTC.
    pub now: u64,
    /// Whether the terminal has room for two panes.
    pub wide: bool,
    /// The thing that is chosen, as an index of [`things`].
    pub chosen: Option<usize>,
}

impl Look<'_> {
    /// The hour and the minute of an instant, such as `21:40`.
    #[must_use]
    pub fn time(&self, unix: u64) -> String {
        self.at(unix, "%H:%M")
    }

    /// The hour of an instant, such as `4 h`.
    #[must_use]
    pub fn hour(&self, unix: u64) -> String {
        self.at(unix, "%-H h")
    }

    fn at(&self, unix: u64, format: &str) -> String {
        i64::try_from(unix)
            .ok()
            .and_then(|unix| Timestamp::from_second(unix).ok())
            .map(|at| at.to_zoned_datetime(self.zone.clone()).strftime(format).to_string())
            .unwrap_or_default()
    }
}

/// How long something lasted: `42 min`, `3h40`, `5 d`.
#[must_use]
pub fn lasted(seconds: u64) -> String {
    let minutes = seconds / 60;
    match minutes / 60 {
        0 => format!("{minutes} min"),
        hours @ 1..=47 => format!("{hours}h{:02}", minutes % 60),
        hours => format!("{} d", hours / 24),
    }
}

/// The answer of a screen in words: its `hero`, read as one value, one
/// sentence and one note.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answer {
    /// The value, such as `94%`.
    pub value: String,
    /// What the value counts, such as `machines up`.
    pub label: String,
    /// One sentence that says how things are.
    pub sentence: String,
    /// Since when, or what follows.
    pub note: String,
    /// How it is.
    pub sign: Sign,
}

impl Answer {
    /// The answer among some blocks, if they have one.
    #[must_use]
    pub fn of(blocks: &[Block]) -> Option<Answer> {
        blocks.iter().find_map(|block| match block {
            Block::Hero {
                eyebrow,
                headline,
                health,
                facts,
            } => Some(Answer {
                value: facts.first().map(|f| clean(&f.value)).unwrap_or_default(),
                label: facts.first().map(|f| clean(&f.label)).unwrap_or_default(),
                sentence: clean(headline),
                note: clean(eyebrow),
                sign: Sign::of(Some(*health)),
            }),
            _ => None,
        })
    }
}

/// The figure among some blocks, when this build knows its kind.
#[must_use]
pub fn of(blocks: &[Block]) -> Option<Figure> {
    blocks.iter().find_map(|block| match block {
        Block::Figure { figure, .. } if *figure != Figure::Unknown => Some(figure.clone()),
        _ => None,
    })
}

/// How one gauged thing is: its state, or attention past a limit.
fn gauged(thing: &Gauged) -> Sign {
    let over = thing
        .values
        .iter()
        .flatten()
        .any(|value| value.limit.is_some_and(|limit| value.percent >= limit));
    let read = thing.values.iter().any(Option::is_some);
    let own = Sign::of(thing.state);
    if over {
        own.max(Sign::Attention)
    } else if read {
        own
    } else {
        own.max(Sign::Unread)
    }
}

/// How much of a pool is used, from 0 to 1.
#[allow(clippy::cast_precision_loss)] // Nobody sees it in a bar.
fn used(pool: &Pool) -> f64 {
    let used: u64 = pool.parts.iter().map(|part| part.bytes).sum();
    share(used as f64, pool.capacity as f64)
}

fn pooled(pool: &Pool) -> Sign {
    let over = pool.limit.is_some_and(|limit| used(pool) * 100.0 >= limit);
    Sign::of(pool.state).max(if over { Sign::Attention } else { Sign::Fine })
}

/// One that answers from outside and nobody said it should.
fn open(thing: &Reached) -> bool {
    thing.measured && !thing.declared && thing.reach == Extent::Outside
}

fn lasts(span: &Span) -> bool {
    span.to.is_none() && !span.solved
}

/// Whether anything in a figure is wrong: the worst of what it shows.
#[must_use]
pub fn sign(figure: &Figure) -> Sign {
    let worst = |signs: &mut dyn Iterator<Item = Sign>| signs.max().unwrap_or(Sign::Fine);
    let attention = |is: bool| if is { Sign::Attention } else { Sign::Fine };
    match figure {
        Figure::Gauges { things, .. } => worst(&mut things.iter().map(gauged)),
        Figure::Load {
            percent,
            limit,
            parts,
            ..
        } => match percent {
            None => Sign::Unread,
            Some(percent) => attention(limit.is_some_and(|limit| *percent >= limit))
                .max(worst(&mut parts.iter().map(|part| Sign::of(part.state)))),
        },
        Figure::Links {
            nodes,
            links,
            disagree,
            ..
        } => worst(&mut nodes.iter().map(|node| Sign::of(node.state)))
            .max(worst(&mut links.iter().map(|link| Sign::of(link.state))))
            .max(attention(!disagree.is_empty())),
        Figure::Store { pools, devices } => worst(&mut pools.iter().map(pooled)).max(worst(
            &mut devices
                .iter()
                .flat_map(|group| &group.devices)
                .map(|device| Sign::of(device.state)),
        )),
        Figure::Day { spans, .. } if spans.iter().any(lasts) => Sign::Stopped,
        Figure::Reach { things, .. } => attention(things.iter().any(open)),
        Figure::Phase { job, .. } if job.as_ref().is_some_and(|job| job.failed) => Sign::Stopped,
        Figure::Trace { over, .. } => attention(over.is_some()),
        Figure::Workers { workers } => {
            worst(&mut workers.iter().map(|worker| {
                Sign::of(worker.state).max(attention(worker.waits))
            }))
        }
        Figure::Queue { failed, .. } => attention(*failed > 0),
        _ => Sign::Fine,
    }
}

/// The things of a figure one may choose, each with its name and where it
/// leads, in the order they are drawn.
#[must_use]
pub fn things(figure: &Figure) -> Vec<(String, Option<Target>)> {
    match figure {
        Figure::Gauges { things, .. } => things
            .iter()
            .map(|thing| (clean(&thing.name), thing.target.clone()))
            .collect(),
        Figure::Load { parts, .. } => parts
            .iter()
            .map(|part| (clean(&part.name), part.target.clone()))
            .collect(),
        Figure::Day { spans, .. } => spans
            .iter()
            .rev()
            .map(|span| (clean(&span.name), span.target.clone()))
            .collect(),
        Figure::Reach { things, .. } => things
            .iter()
            .filter(|thing| open(thing))
            .map(|thing| (clean(&thing.name), thing.target.clone()))
            .collect(),
        Figure::Playing { arriving, .. } => arriving
            .iter()
            .map(|title| (clean(&title.title), title.target.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

/// The things of [`things`] that are not in order come first to the eye:
/// the one to start on.
#[must_use]
pub fn first_choice(figure: &Figure) -> usize {
    match figure {
        Figure::Gauges { things, .. } => {
            let worst = things.iter().map(gauged).max();
            worst
                .filter(|worst| *worst >= Sign::Attention)
                .and_then(|worst| things.iter().position(|thing| gauged(thing) == worst))
                .unwrap_or(0)
        }
        _ => 0,
    }
}

/// The columns of a figure's cells in a narrow area, and of its words after
/// them.
const NARROW: u16 = 24;
const NARROW_WORDS: u16 = 26;
/// The same in a wide area, for a figure of one cell a thing.
const WIDE_WORDS: u16 = 46;
/// The columns of one thing of a wide set of gauges.
const GAUGED: u16 = 11;

/// Whether a set of gauges is drawn as columns in a wide area: every thing
/// has its name under it.
fn columns_fit(things: &[Gauged], w: u16) -> bool {
    things.len() <= usize::from(w / GAUGED)
}

/// The rows an area takes in the overview, and in which of them its name
/// stands. A wide one may put a mark in the row after them, which is empty.
#[must_use]
pub fn row_size(figure: &Figure, wide: bool, w: u16) -> (u16, u16) {
    match figure {
        Figure::Gauges { things, .. } if wide && columns_fit(things, w) => (4, 2),
        Figure::Links { received, sent, .. } if wide && !(received.is_empty() && sent.is_empty()) => {
            (3, 1)
        }
        Figure::Store { pools, .. } if wide => {
            (u16::try_from(pools.len().clamp(1, 4)).unwrap_or(1), 0)
        }
        _ => (1, 0),
    }
}

/// A few words at the end of an area, and how they look.
struct Word(String, Sign);

/// What an area says after its cells: the exception by its name, else the
/// one number that matters.
fn word(figure: &Figure, answer: Option<&Answer>, wide: bool, look: Look<'_>) -> Option<Word> {
    let texts = look.texts;
    let fine = |text: String| Some(Word(text, Sign::Fine));
    let value = || {
        let answer = answer.filter(|answer| !answer.value.is_empty())?;
        let label = if answer.label.is_empty() {
            String::new()
        } else {
            format!(", {}", answer.label)
        };
        fine(format!("{}{label}", answer.value))
    };
    match figure {
        Figure::Gauges { things, .. } => {
            let worst = things.iter().max_by_key(|thing| gauged(thing))?;
            let sign = gauged(worst);
            let name = clean(&worst.name);
            let over = worst
                .values
                .iter()
                .flatten()
                .find(|value| value.limit.is_some_and(|limit| value.percent >= limit));
            match (sign, over) {
                (Sign::Fine | Sign::Unread, _) => None,
                (_, Some(value)) => Some(Word(
                    format!("{name} {}", format::percent(value.percent)),
                    sign,
                )),
                (_, None) => Some(Word(format!("{name} {}", sign.mark()?), sign)),
            }
        }
        Figure::Load {
            percent: Some(percent),
            ..
        } => Some(Word(format::percent(*percent), sign(figure))),
        Figure::Links { nodes, disagree, .. } => {
            let wrong = nodes
                .iter()
                .find(|node| Sign::of(node.state) >= Sign::Attention)
                .or_else(|| nodes.iter().find(|node| disagree.contains(&node.id)))?;
            let sign = Sign::of(wrong.state).max(Sign::Attention);
            Some(Word(format!("{} {}", clean(&wrong.name), sign.mark()?), sign))
        }
        Figure::Store { pools, .. } if !wide => {
            fine(texts.fill("tui.figure.free", &[("size", &free(pools.first()?, look))]))
        }
        Figure::Day { spans, now, .. } => {
            let span = spans.iter().find(|span| lasts(span))?;
            let since = lasted(now.saturating_sub(span.from));
            Some(Word(format!("{}, {since}", clean(&span.name)), Sign::Stopped))
        }
        Figure::Reach { things, .. } => {
            let name = clean(&things.iter().find(|thing| open(thing))?.name);
            let text = texts.fill("tui.figure.open", &[("name", &name)]);
            Some(Word(text, Sign::Attention))
        }
        Figure::Playing { title, .. } => fine(clean(title.as_deref()?)),
        Figure::Phase { behind: 0, .. } => None,
        Figure::Phase { behind, urgent, .. } => {
            if wide && *urgent > 0 {
                let (behind, urgent) = (behind.to_string(), urgent.to_string());
                let values = [("count", behind.as_str()), ("urgent", urgent.as_str())];
                fine(texts.fill("tui.figure.behind_urgent", &values))
            } else {
                fine(texts.count("tui.figure.behind", u64::from(*behind)))
            }
        }
        Figure::Tasks { tasks, .. } => {
            let done = tasks.iter().filter(|task| task.share >= 1.0).count();
            let values = [
                ("done", done.to_string()),
                ("total", tasks.len().to_string()),
            ];
            let values = values.each_ref().map(|(name, value)| (*name, value.as_str()));
            fine(texts.fill("tui.figure.done", &values))
        }
        Figure::Trace { points, .. } => value().or_else(|| {
            let last = points.iter().rev().flatten().next()?;
            fine(format::number(texts.lang(), *last))
        }),
        Figure::Workers { workers } => {
            let name = clean(&workers.iter().find(|worker| worker.waits)?.name);
            let text = texts.fill("tui.figure.waits", &[("name", &name)]);
            Some(Word(text, Sign::Attention))
        }
        Figure::Queue { waiting, .. } if *waiting > 0 => {
            Some(Word(queued(*waiting, texts), Sign::Unread))
        }
        Figure::Decks { decks, .. } => {
            let left: u32 = decks.iter().map(|d| d.due.saturating_sub(d.done)).sum();
            fine(texts.fill("tui.figure.due", &[("count", &left.to_string())]))
        }
        _ => None,
    }
}

/// `○○ queued`, or a number past a few.
fn queued(waiting: u32, texts: &Texts) -> String {
    let many = if waiting <= 6 {
        (0..waiting).map(|_| '○').collect()
    } else {
        waiting.to_string()
    };
    texts.fill("tui.figure.queued", &[("many", &many)])
}

/// The room left in a pool.
fn free(pool: &Pool, look: Look<'_>) -> String {
    let used: u64 = pool.parts.iter().map(|part| part.bytes).sum();
    format::bytes(look.texts.lang(), pool.capacity.saturating_sub(used))
}

/// The cell of each thing of a reach.
fn reach_cell(thing: &Reached, pen: &Pen<'_>) -> (char, Style) {
    let plain = pen.theme.role(Role::Plain);
    if !thing.measured || thing.reach == Extent::Unknown {
        return ('□', pen.theme.role(Role::Muted));
    }
    match thing.reach {
        Extent::Server => ('·', plain),
        Extent::Network => ('■', plain),
        _ if thing.declared => ('▌', pen.theme.now()),
        _ => Sign::Attention.cell(pen.theme),
    }
}

/// One cell an item of a phase: what is urgent, what is behind, and the
/// rest; past `most` items, their shares of as many cells.
fn phase_cells(pen: &Pen<'_>, total: u32, behind: u32, urgent: u32, most: u16) -> Vec<(char, Style)> {
    let shown = total.min(u32::from(most));
    // Some of a kind is never none of it.
    let scaled = |count: u32| {
        if total == 0 {
            0
        } else {
            let many = u64::from(count) * u64::from(shown);
            let near = (many * 2 + u64::from(total)) / (u64::from(total) * 2);
            u32::try_from(near).unwrap_or(shown).max(u32::from(count > 0))
        }
    };
    let urgent = scaled(urgent);
    let late = scaled(behind).max(urgent);
    (0..shown)
        .map(|at| {
            if at < urgent {
                Sign::Attention.cell(pen.theme)
            } else if at < late {
                ('□', pen.theme.measure(0.0))
            } else {
                ('■', pen.theme.role(Role::Plain))
            }
        })
        .collect()
}

/// One cell an hour of a day: `×` while something was stopped, `✓` when it
/// was solved in it, `·` where nothing is known.
fn day_cells(pen: &Pen<'_>, now: u64, slots: &[Option<f64>], spans: &[Span], n: u16) -> Vec<(char, Style)> {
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
const DAY: u64 = 24 * 3600;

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

/// Draws a figure in the few rows of one area of the overview, from the
/// column `x`, with its words after it.
#[allow(clippy::too_many_lines)] // One arm a kind.
pub fn row(
    pen: &mut Pen<'_>,
    figure: &Figure,
    answer: Option<&Answer>,
    (x, y, w): (u16, u16, u16),
    wide: bool,
    look: Look<'_>,
) {
    let step = if wide { 2 } else { 1 };
    let mut words = x + NARROW_WORDS;
    let cells_words = x + if wide { WIDE_WORDS } else { NARROW_WORDS };
    let plain = pen.theme.role(Role::Plain);
    let muted = pen.theme.role(Role::Muted);
    match figure {
        Figure::Gauges { things, .. } if wide && columns_fit(things, w) => {
            for (at, thing) in (0u16..).zip(things) {
                let left = x + at * GAUGED;
                for (nth, value) in (0u16..).zip(&thing.values) {
                    gauge_column(pen, left + nth * 2, y, 3, value.as_ref());
                }
                let sign = gauged(thing);
                let style = if sign == Sign::Fine { muted } else { sign.style(pen.theme) };
                let name = match sign.mark() {
                    Some(mark) => format!("{} {mark}", clean(&thing.name)),
                    None => clean(&thing.name),
                };
                pen.text(left, y + 3, &name, style, GAUGED - 1);
            }
            return;
        }
        Figure::Gauges { things, measures } => {
            let a_thing = u16::try_from(measures.len()).unwrap_or(1) + 2;
            if things.len() <= usize::from((NARROW + 2) / a_thing) {
                for (at, thing) in (0u16..).zip(things) {
                    let values: Vec<Option<f64>> = thing
                        .values
                        .iter()
                        .map(|value| {
                            value.map(|value| value.percent / value.limit.unwrap_or(100.0) * 100.0)
                        })
                        .collect();
                    let sign = gauged(thing);
                    let left = x + at * a_thing;
                    if sign == Sign::Stopped {
                        let (c, style) = sign.cell(pen.theme);
                        pen.set(left, y, c, style);
                    } else {
                        let style = if sign == Sign::Attention {
                            sign.style(pen.theme)
                        } else {
                            pen.theme.measure(1.0)
                        };
                        pen.spark(left, y, &values, (0.0, 110.0), style);
                    }
                }
            } else {
                let all: Vec<_> = things.iter().map(|t| gauged(t).cell(pen.theme)).collect();
                pen.things(x, y, NARROW, 1, &all[..all.len().min(usize::from(NARROW))]);
            }
        }
        Figure::Load { percent, limit, .. } => pen.meter(x, y, NARROW, *percent, *limit),
        Figure::Links {
            nodes,
            received,
            sent,
            ..
        } => {
            if received.is_empty() && sent.is_empty() {
                let all: Vec<_> = nodes.iter().map(|n| Sign::of(n.state).cell(pen.theme)).collect();
                words = cells_words;
                pen.things(x, y, NARROW * step, step, &all[..all.len().min(usize::from(NARROW))]);
            } else if wide {
                whole::mirrored(pen, (x, y, 36, 3), received, sent);
                whole::rates(pen, x + 38, y, 2, received, sent, look);
                if let Some(Word(text, sign)) = word(figure, answer, wide, look) {
                    pen.text(x + 52, y + 1, &text, sign.style(pen.theme), w.saturating_sub(52));
                }
                return;
            } else {
                let values = resample(received, usize::from(NARROW));
                pen.spark(x, y, &values, (0.0, largest(&values)), pen.theme.measure(0.0));
            }
        }
        Figure::Store { pools, devices } => {
            let shown = if wide { pools.len().min(4) } else { 1 };
            let most = pools.iter().map(|pool| pool.capacity).max().unwrap_or(1);
            for (row, pool) in (0u16..).zip(pools.iter().take(shown)) {
                let room = if wide { 43 } else { NARROW };
                let long = whole::pool_width(pool, most, room);
                whole::pool_bar(pen, x, y + row, long, pool);
                if wide {
                    pen.text(x + 45, y + row, &clean(&pool.name), muted, 9);
                }
            }
            if wide {
                if let Some(pool) = pools.first() {
                    pen.strong(x + 55, y, &free(pool, look), 10);
                }
                let worn = devices
                    .iter()
                    .flat_map(|group| &group.devices)
                    .filter(|device| Sign::of(device.state) >= Sign::Attention)
                    .count();
                if worn > 0 {
                    let text = look.texts.count("tui.figure.disks", worn as u64);
                    let row = if pools.len() > 1 { y + 1 } else { y };
                    let left = if pools.len() > 1 { x + 55 } else { x + 65 };
                    pen.text(left, row, &format!("{text} ▲"), Sign::Attention.style(pen.theme), 14);
                }
                return;
            }
        }
        Figure::Day { now, slots, spans } => {
            words = cells_words;
            let n = if wide { 22 } else { NARROW };
            let all = day_cells(pen, *now, slots, spans, n);
            pen.things(x, y, n * step, step, &all);
        }
        Figure::Reach { things, .. } => {
            words = cells_words;
            let all: Vec<_> = things.iter().map(|thing| reach_cell(thing, pen)).collect();
            let most = if wide { 22 } else { NARROW };
            pen.things(x, y, most * step, step, &all[..all.len().min(usize::from(most))]);
        }
        Figure::Playing { position, .. } => match position {
            Some(position) => pen.bar(x, y, NARROW, *position, Ink::Along),
            None => pen.meter(x, y, NARROW, None, None),
        },
        Figure::Phase {
            total,
            behind,
            urgent,
            ..
        } => {
            let most = if wide { 47 } else { NARROW };
            words = if wide { x + most + 1 } else { words };
            let all = phase_cells(pen, *total, *behind, *urgent, most);
            pen.things(x, y, most, 1, &all);
        }
        Figure::Tasks { tasks, .. } => {
            whole::segments(pen, x, y, NARROW, tasks.iter().map(|task| task.share));
        }
        Figure::Decks { decks, .. } => {
            let done = |deck: &paapeos_core::presentation::figure::Deck| {
                share(f64::from(deck.done), f64::from(deck.due))
            };
            whole::segments(pen, x, y, NARROW, decks.iter().map(done));
        }
        Figure::Trace {
            points,
            plan,
            whole: Some(all),
            ..
        } => {
            let last = points.iter().rposition(Option::is_some);
            let left = last.and_then(|at| points[at]).unwrap_or(0.0);
            pen.bar(x, y, NARROW, share(left, *all), Ink::Along);
            if let Some(planned) = last.and_then(|at| plan.get(at).copied().flatten()) {
                let (row, c) = if wide { (y + 1, '▴') } else { (y, '│') };
                pen.tick(x, row, NARROW, share(planned, *all), c);
            }
        }
        Figure::Trace { points, .. } => {
            let n = usize::from(NARROW).min(points.len());
            let values = resample(points, n);
            let low = values.iter().flatten().copied().fold(f64::INFINITY, f64::min);
            let high = largest(&values);
            // A little under the least, so that it is not nothing.
            let low = low - (high - low) * 0.3;
            pen.spark(x, y, &values, (low, high), pen.theme.measure(1.0));
        }
        Figure::Workers { workers } => {
            let all: Vec<_> = workers.iter().map(|one| whole::worker_cell(pen, one)).collect();
            pen.things(x, y, NARROW, 2, &all);
        }
        Figure::Queue {
            capacity, running, ..
        } => {
            let held: f64 = running.iter().map(|one| one.amount).sum();
            pen.bar(x, y, NARROW, share(held, *capacity), Ink::Along);
        }
        _ => {}
    }
    if let Some(Word(text, sign)) = word(figure, answer, wide, look) {
        let style = match sign {
            Sign::Fine => plain,
            sign => sign.style(pen.theme),
        };
        let room = (x + w).saturating_sub(words);
        pen.text(words, y, &text, style, room);
    }
}

/// One measure of a wide set of gauges: a column as tall as its share of
/// its limit, `▓` in its head when it is past it.
fn gauge_column(
    pen: &mut Pen<'_>,
    x: u16,
    y: u16,
    h: u16,
    value: Option<&paapeos_core::presentation::figure::Reading>,
) {
    let Some(value) = value else {
        for row in 0..h {
            pen.set(x, y + row, '┄', pen.theme.role(Role::Muted));
        }
        return;
    };
    let limit = value.limit.unwrap_or(100.0);
    let over = value.limit.is_some_and(|limit| value.percent >= limit);
    let style = if over {
        pen.theme.role(Role::Warn)
    } else {
        pen.theme.measure(value.percent / 100.0)
    };
    pen.column(x, y, h, share(value.percent, limit), style);
    if over {
        pen.set(x, y, '▓', style);
    }
}

#[cfg(test)]
mod tests;
