//! A figure drawn whole, on the screen it answers. The first column of the
//! area is for the mark of the chosen row; the drawing starts after it.

use super::cells::{cells, largest, share, Ink, Pen, Sign};
use super::{free, gauged, lasted, lasts, open, pooled, queued, reach_cell, used, Look, DAY};
use crate::render::{mark_sign, Role};
use crate::text::{clean, width};
use paapeos_core::presentation::figure::{
    Arriving, Deck, DeviceGroup, Extent, Figure, Gauged, History, Job, Lane, Link, Node, Part,
    Pool, Provider, Reached, Role as NodeRole, Running, Span, Task, Worker,
};
use paapeos_core::presentation::format;
use ratatui::layout::Rect;
use ratatui::style::Style;

/// The most gauged things with a row of their own; past it, one cell each.
const ROWS_OF_GAUGES: usize = 12;
/// The widest a drawing grows: nothing is stretched to fill a screen.
const WIDEST: u16 = 84;

/// A number of rows or of columns that is never near the end of its type.
fn count(many: usize) -> u16 {
    u16::try_from(many).unwrap_or(u16::MAX)
}

/// The columns names take, with what stands after them.
fn names<'a>(all: impl Iterator<Item = &'a String>, most: u16) -> u16 {
    all.map(|name| count(width(name)))
        .max()
        .unwrap_or(0)
        .clamp(5, most)
}

/// A figure being drawn: the hand, where it is, and the rows drawn so far
/// that stand for a thing.
struct Whole<'p, 'b, 'l> {
    pen: &'p mut Pen<'b>,
    look: Look<'l>,
    /// The first column of the drawing, and its columns.
    x: u16,
    w: u16,
    /// The next row.
    y: u16,
    hits: Vec<Rect>,
}

/// Draws `figure` in the area of `pen`, from its head. Returns the rows it
/// took and the row of each of its [things](super::things), for the mouse.
pub fn paint(pen: &mut Pen<'_>, figure: &Figure, look: Look<'_>) -> (u16, Vec<Rect>) {
    let area = pen.area;
    let mut whole = Whole {
        pen,
        look,
        x: area.x + 1,
        w: area.width.saturating_sub(1),
        y: area.y,
        hits: Vec::new(),
    };
    match figure {
        Figure::Gauges { measures, things } => whole.gauges(measures, things),
        Figure::Load { .. } => whole.load(figure),
        Figure::Links { .. } => whole.links(figure),
        Figure::Store { pools, devices } => whole.store(pools, devices),
        Figure::Day {
            now, slots, spans, ..
        } => {
            let w = whole.w.min(WIDEST);
            super::strip(whole.pen, (whole.x, whole.y, w), *now, slots, spans, look);
            whole.y += 4;
            whole.spans(*now, spans);
        }
        Figure::Reach { things, refused } => whole.reach(things, refused),
        Figure::Playing { .. } => whole.playing(figure),
        Figure::Phase {
            total,
            behind,
            urgent,
            job,
        } => {
            let all = super::phase_cells(whole.pen, *total, *behind, *urgent, 200);
            let w = whole.w.min(50);
            whole.y += whole.pen.things(whole.x, whole.y, w, 1, &all) + 1;
            if let Some(job) = job {
                whole.job(job);
            }
        }
        Figure::Tasks { tasks, week } => whole.tasks(tasks, week),
        Figure::Trace { .. } => whole.trace(figure),
        Figure::Workers { workers } => whole.workers(workers),
        Figure::Queue { .. } => whole.queue(figure),
        Figure::Decks { decks, ahead } => whole.decks(decks, ahead),
        Figure::Board { things, .. } => whole.board(things),
        _ => {}
    }
    (whole.y.saturating_sub(area.y), whole.hits)
}

mod system;
mod work;

/// What a pool has given out: what each of its providers no longer has when
/// all of them say it, else what the jobs that run hold.
pub(super) fn held(running: &[Running], providers: &[Provider]) -> f64 {
    let given = providers
        .iter()
        .map(|one| Some(one.amount - one.free?))
        .sum::<Option<f64>>();
    given
        .filter(|_| !providers.is_empty())
        .unwrap_or_else(|| running.iter().map(|one| one.amount).sum())
}

impl Whole<'_, '_, '_> {
    fn role(&self, role: Role) -> Style {
        self.pen.theme.role(role)
    }

    fn muted(&mut self, x: u16, y: u16, text: &str) -> u16 {
        let style = self.role(Role::Muted);
        self.pen.text(x, y, text, style, u16::MAX)
    }

    /// Whether the next thing is the chosen one; its row gets its mark and
    /// its ground, and is kept for the mouse.
    fn thing(&mut self, rows: u16) {
        let row = Rect::new(self.x - 1, self.y, self.w + 1, rows);
        if self.look.chosen == Some(self.hits.len()) {
            let ground = self.pen.theme.chosen();
            self.pen.ground(row.x, row.y, row.width, ground);
            self.pen.set(row.x, row.y, '▌', self.pen.theme.now());
        }
        self.hits.push(row);
    }

    /// A name, in the ink of its state, and its mark `at` columns after.
    fn name(&mut self, name: &str, at: u16, sign: Sign) {
        self.pen
            .strong(self.x, self.y, &clean(name), at.saturating_sub(1));
        if let Some(mark) = sign.mark() {
            self.pen
                .set(self.x + at, self.y, mark, sign.style(self.pen.theme));
        }
    }

    fn gauges(&mut self, measures: &[String], things: &[Gauged]) {
        if things.len() > ROWS_OF_GAUGES {
            return self.many(things);
        }
        let long = names(things.iter().map(|thing| &thing.name), 14);
        let left = self.x + long + 5;
        let each = count(measures.len().max(1));
        let most = if self.look.wide { 15 } else { 12 };
        let w = (self.w.saturating_sub(long + 5) / each)
            .saturating_sub(3)
            .clamp(4, most);
        for (nth, measure) in (0u16..).zip(measures) {
            let style = self.role(Role::Muted);
            let at = left + nth * (w + 3);
            self.pen.text(at, self.y, &clean(measure), style, w + 2);
        }
        self.y += 2;
        for thing in things {
            self.thing(1);
            self.x += 1;
            self.name(&thing.name, long + 1, gauged(thing));
            self.x -= 1;
            for nth in 0..each {
                let value = thing.values.get(usize::from(nth)).copied().flatten();
                let at = left + nth * (w + 3);
                self.pen.meter(
                    at,
                    self.y,
                    w,
                    value.map(|value| value.percent),
                    value.and_then(|value| value.limit),
                );
            }
            self.y += 2;
        }
    }

    /// Too many for a row each: one cell a thing, the exceptions by name.
    fn many(&mut self, things: &[Gauged]) {
        let all: Vec<_> = things
            .iter()
            .map(|thing| gauged(thing).cell(self.pen.theme))
            .collect();
        let columns = self.w.min(40);
        let a_row = columns.div_ceil(2).max(1);
        for at in 0..count(things.len()) {
            let cell = Rect::new(self.x + at % a_row * 2, self.y + at / a_row, 1, 1);
            self.hits.push(cell);
        }
        self.y += self.pen.things(self.x, self.y, columns, 2, &all) + 1;
        if let Some(cell) = self.look.chosen.and_then(|at| self.hits.get(at)) {
            self.pen.set(cell.x + 1, cell.y, '◂', self.pen.theme.now());
        }
        let mut x = self.x;
        let chosen = self.look.chosen;
        for (at, thing) in things.iter().enumerate() {
            let sign = gauged(thing);
            if sign < Sign::Attention && chosen != Some(at) {
                continue;
            }
            let name = match sign.mark() {
                Some(mark) => format!("{} {mark}", clean(&thing.name)),
                None => clean(&thing.name),
            };
            if x + count(width(&name)) > self.x + self.w {
                (x, self.y) = (self.x, self.y + 1);
            }
            let style = sign.style(self.pen.theme);
            x = self.pen.text(x, self.y, &name, style, self.w) + 3;
        }
        self.y += 1;
    }

    fn load(&mut self, figure: &Figure) {
        let Figure::Load {
            percent,
            limit,
            before,
            parts,
            history,
            others,
            ..
        } = figure
        else {
            return;
        };
        if let Some(history) = history {
            self.history(history, *limit);
        } else {
            let w = self.w.min(60);
            self.pen.meter(self.x, self.y, w, *percent, *limit);
            if let Some(before) = before {
                self.pen.tick(self.x, self.y + 1, w, before / 100.0, '╵');
            }
            self.y += 3;
        }
        let most = parts.iter().map(|part| part.share).fold(0.0, f64::max);
        for part in parts {
            self.part(part, most);
        }
        if parts.is_empty() {
            for one in others {
                self.pen.strong(self.x, self.y, &clean(&one.name), 14);
                let w = self.w.saturating_sub(24).min(34);
                self.pen
                    .meter(self.x + 15, self.y, w, one.percent, one.limit);
                let text = one.percent.map(format::percent).unwrap_or_default();
                self.muted(self.x + 17 + w, self.y, &text);
                self.y += 1;
            }
        }
    }

    /// How a measure went: braille, the limit a dotted row, the hours under
    /// it.
    fn history(&mut self, history: &History, limit: Option<f64>) {
        let known = history.points.iter().flatten().copied();
        let least = known.fold(100.0, f64::min);
        let low = (((least - 10.0) / 10.0).floor() * 10.0).clamp(0.0, 90.0);
        let at = |value: f64| share(value - low, 100.0 - low);
        let h = 9;
        let plot = Rect::new(self.x + 4, self.y, self.w.saturating_sub(5).min(WIDEST), h);
        let columns = smooth(&history.points, usize::from(plot.width) * 2);
        let over: Vec<bool> = columns
            .iter()
            .map(|v| v.zip(limit).is_some_and(|(value, limit)| value > limit))
            .collect();
        let bars: Vec<_> = columns
            .iter()
            .map(|value| value.map(|value| (0.0, at(value))))
            .collect();
        let theme = self.pen.theme;
        self.pen.dots(plot, &bars, |t| {
            if over.get(usize::from(cells(t * over.len() as f64)) + 1) == Some(&true) {
                theme.role(Role::Warn)
            } else {
                theme.measure(t)
            }
        });
        let muted = self.role(Role::Muted);
        if let Some(limit) = limit {
            let row = plot.y + row_of(at(limit), h);
            let warn = self.role(Role::Warn);
            self.dotted(plot, row, warn);
            self.pen.text(self.x, row, &format!("{limit:.0}"), warn, 3);
        }
        self.pen
            .text(self.x, plot.bottom() - 1, &format!("{low:.0}"), muted, 3);
        let span = u64::from(history.every) * history.points.len() as u64;
        self.scale(plot, span);
        self.y = plot.bottom() + 3;
    }

    /// The names of the times under a plot that ends now.
    fn scale(&mut self, plot: Rect, seconds: u64) {
        let y = plot.bottom();
        if seconds <= 2 * DAY {
            for quarter in 0..4u16 {
                let ago = seconds - seconds / 4 * u64::from(quarter);
                let hour = self.look.hour(self.look.now.saturating_sub(ago));
                self.muted(plot.x + plot.width / 4 * quarter, y, &hour);
            }
        } else {
            self.muted(plot.x, y, &format!("{} d", seconds / DAY));
        }
        let now = self.look.texts.t("tui.now");
        self.pen.right(plot.right(), y, &now, self.pen.theme.now());
    }

    /// A dotted row over what is not drawn.
    fn dotted(&mut self, plot: Rect, y: u16, style: Style) {
        let row = Rect::new(plot.x, y, plot.width, 1).intersection(self.pen.area);
        for x in row.x..row.right() {
            if row.height > 0 && self.pen.buf[(x, y)].symbol() == " " {
                self.pen.set(x, y, '·', style);
            }
        }
    }

    fn part(&mut self, part: &Part, most: f64) {
        self.thing(1);
        let sign = Sign::of(part.state);
        // Past a dozen the smallest are one, which has no name.
        let name = if part.name.is_empty() {
            self.look.texts.t("tui.figure.rest")
        } else {
            clean(&part.name)
        };
        // Among the parts only the one that is not in order is heavy, and
        // its value with it.
        let wrong = sign >= Sign::Attention;
        if wrong {
            self.name(&name, 10, sign);
        } else {
            let plain = self.role(Role::Plain);
            self.pen.text(self.x, self.y, &name, plain, 9);
            if let Some(mark) = sign.mark() {
                self.pen
                    .set(self.x + 10, self.y, mark, sign.style(self.pen.theme));
            }
        }
        let ink = if sign == Sign::Attention {
            Ink::Warn
        } else {
            Ink::Along
        };
        let w = self.w.saturating_sub(24);
        self.pen
            .length(self.x + 12, self.y, w, share(part.share, most), ink, false);
        let value = part
            .value
            .as_deref()
            .map_or_else(|| format::percent(part.share * 100.0), clean);
        let style = self.role(if wrong { Role::Plain } else { Role::Muted });
        self.pen.right(self.x + self.w - 1, self.y, &value, style);
        self.y += 1;
    }
}

/// The column of today, among those of the days ahead.
fn first(values: &[Option<f64>]) -> char {
    let level = share(
        values.first().copied().flatten().unwrap_or(0.0),
        largest(values),
    );
    ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][usize::from(cells(level * 7.0).min(7))]
}

/// The row, from the head of `h`, where a height from 0 to 1 falls.
fn row_of(at: f64, h: u16) -> u16 {
    let dots = f64::from(h) * 4.0 - 1.0;
    cells((((1.0 - at) * dots) / 4.0).floor()).min(h.saturating_sub(1))
}

/// `points` over `n` columns, straight from one to the next; nothing where
/// either is not known.
fn smooth(points: &[Option<f64>], n: usize) -> Vec<Option<f64>> {
    let Some(last) = points.len().checked_sub(1) else {
        return Vec::new();
    };
    (0..n)
        .map(|column| {
            // Few enough points and columns for a whole number of each.
            #[allow(clippy::cast_precision_loss)]
            let at = column as f64 / (n.max(2) - 1) as f64 * last as f64;
            let from = usize::from(cells(at.floor())).min(last);
            let (a, b) = (points[from]?, points[(from + 1).min(last)]?);
            Some(a + (b - a) * at.fract())
        })
        .collect()
}

/// `points` over `n` columns, each as wide as the next.
fn stretched(points: &[Option<f64>], n: usize) -> Vec<Option<f64>> {
    (0..n)
        .map(|at| points.get(at * points.len() / n).copied().flatten())
        .collect()
}

fn per_second(rate: f64, look: Look<'_>) -> String {
    // A rate is far below what the type holds.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let bytes = rate.max(0.0) as u64;
    format!("{}/s", format::bytes(look.texts.lang(), bytes))
}

/// What came in above a middle line and what went out below it, on one
/// scale.
pub(super) fn mirrored(
    pen: &mut Pen<'_>,
    (x, y, w, h): (u16, u16, u16, u16),
    received: &[Option<f64>],
    sent: &[Option<f64>],
) {
    // The line is between two rows of cells, since a cell has one colour;
    // the upper half has the odd one.
    let above = h.div_ceil(2);
    let below = h - above;
    // What a row stands for, so that both fit on the same scale.
    let a_row = (largest(received) / f64::from(above)).max(largest(sent) / f64::from(below));
    let columns = usize::from(w) * 2;
    let theme = pen.theme;
    let up: Vec<_> = stretched(received, columns)
        .into_iter()
        .map(|value| Some((0.0, share(value?, a_row * f64::from(above)))))
        .collect();
    let down: Vec<_> = stretched(sent, columns)
        .into_iter()
        .map(|value| Some((1.0 - share(value?, a_row * f64::from(below)), 1.0)))
        .collect();
    pen.dots(Rect::new(x, y, w, above), &up, |_| theme.measure(0.0));
    pen.dots(Rect::new(x, y + above, w, below), &down, |_| {
        theme.measure(1.0)
    });
}

/// The last of both rates, in words, `apart` rows from each other.
pub(super) fn rates(
    pen: &mut Pen<'_>,
    x: u16,
    y: u16,
    apart: u16,
    received: &[Option<f64>],
    sent: &[Option<f64>],
    look: Look<'_>,
) {
    let last = |points: &[Option<f64>]| points.last().copied().flatten();
    for (row, points, arrow, t) in [(y, received, '↓', 0.0), (y + apart, sent, '↑', 1.0)] {
        if let Some(rate) = last(points) {
            let text = format!("{} {arrow}", per_second(rate, look));
            pen.text(x, row, &text, pen.theme.measure(t), 14);
        }
    }
}

/// The columns of a pool: as long as its capacity beside the largest.
#[allow(clippy::cast_precision_loss)] // Nobody sees it in a bar.
pub(super) fn pool_width(pool: &Pool, most: u64, room: u16) -> u16 {
    cells(share(pool.capacity as f64, most as f64) * f64::from(room)).max(2)
}

pub(super) fn pool_bar(pen: &mut Pen<'_>, x: u16, y: u16, w: u16, pool: &Pool) {
    let used = used(pool);
    pen.bar(x, y, w, used, Ink::Along);
    let Some(limit) = pool.limit else { return };
    if used * 100.0 < limit {
        pen.tick(x, y, w, limit / 100.0, '│');
        return;
    }
    let warn = pen.theme.role(Role::Warn);
    let from = cells(limit / 100.0 * f64::from(w)).min(w - 1);
    for at in from..cells(used * f64::from(w)).max(from + 1) {
        pen.set(x + at, y, '▓', warn);
    }
}

/// A row of short bars, one a share, over `w` columns.
pub(super) fn segments(
    pen: &mut Pen<'_>,
    x: u16,
    y: u16,
    w: u16,
    shares: impl ExactSizeIterator<Item = f64>,
) {
    let each = ((w + 1) / count(shares.len().max(1))).max(2);
    for (nth, part) in (0u16..w / each + 1).zip(shares) {
        pen.bar(x + nth * each, y, each - 1, part, Ink::Whole);
    }
}

/// How much of a thing of a board is at its last step, from 0 to 1.
pub(super) fn ended(lane: &Lane) -> f64 {
    let whole: u32 = lane.counts.iter().sum();
    let done = lane.counts.last().copied().unwrap_or(0);
    share(f64::from(done), f64::from(whole))
}

/// The cell of an agent: at work `■`, at rest `□`.
pub(super) fn worker_cell(pen: &Pen<'_>, worker: &Worker) -> (char, Style) {
    let sign = Sign::of(worker.state).max(if worker.waits {
        Sign::Attention
    } else {
        Sign::Fine
    });
    match (sign, worker.step) {
        (Sign::Fine, None) => ('□', pen.theme.role(Role::Muted)),
        _ => sign.cell(pen.theme),
    }
}
