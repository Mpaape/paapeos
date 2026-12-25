//! A figure drawn whole, on the screen it answers. The first column of the
//! area is for the mark of the chosen row; the drawing starts after it.

use super::cells::{cells, largest, share, Ink, Pen, Sign};
use super::{free, gauged, lasted, lasts, open, pooled, queued, reach_cell, used, Look, DAY};
use crate::render::{mark_sign, Role};
use crate::text::{clean, width};
use paapeos_core::presentation::figure::{
    Arriving, Deck, DeviceGroup, Extent, Figure, Gauged, History, Job, Link, Node, Part, Pool,
    Provider, Reached, Role as NodeRole, Running, Span, Task, Worker,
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
    all.map(|name| count(width(name))).max().unwrap_or(0).clamp(5, most)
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
        Figure::Day { now, slots, spans } => {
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
        _ => {}
    }
    (whole.y.saturating_sub(area.y), whole.hits)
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
        self.pen.strong(self.x, self.y, &clean(name), at.saturating_sub(1));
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
        let w = (self.w.saturating_sub(long + 5) / each).saturating_sub(3).clamp(4, most);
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
            self.pen
                .set(cell.x + 1, cell.y, '◂', self.pen.theme.now());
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
            self.pen
                .text(self.x, row, &format!("{limit:.0}"), warn, 3);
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
        self.name(&part.name, 10, sign);
        let ink = if sign == Sign::Attention {
            Ink::Warn
        } else {
            Ink::Along
        };
        let w = self.w.saturating_sub(24);
        self.pen
            .length(self.x + 12, self.y, w, share(part.share, most), ink, false);
        let value = part.value.as_deref().map_or_else(
            || format::percent(part.share * 100.0),
            clean,
        );
        let style = self.role(Role::Muted);
        self.pen.right(self.x + self.w - 1, self.y, &value, style);
        self.y += 1;
    }

    fn links(&mut self, figure: &Figure) {
        let Figure::Links {
            nodes,
            links,
            received,
            sent,
            disagree,
        } = figure
        else {
            return;
        };
        if !(received.is_empty() && sent.is_empty()) {
            let w = self.w.saturating_sub(16).min(60);
            mirrored(self.pen, (self.x, self.y, w, 7), received, sent);
            rates(self.pen, self.x + w + 2, self.y + 1, 4, received, sent, self.look);
            self.y += 8;
        }
        let long = names(nodes.iter().map(|node| &node.name), 18) + 4;
        let rate = |node: &Node| {
            let to = |link: &&Link| link.to == node.id;
            links.iter().find(to).map(|link| (link.rate, link.state))
        };
        let most = nodes
            .iter()
            .filter_map(|node| rate(node)?.0)
            .fold(0.0, f64::max);
        for node in nodes.iter().filter(|node| node.role != NodeRole::Outside) {
            let (rate, path) = rate(node).unwrap_or((None, None));
            let mut sign = Sign::of(node.state).max(Sign::of(path));
            if disagree.contains(&node.id) {
                sign = sign.max(Sign::Attention);
            }
            let name = match node.count {
                Some(count) if count > 1 => format!("{} ({count})", node.name),
                _ => node.name.clone(),
            };
            self.name(&name, long, sign);
            let (x, w) = (self.x + long + 2, 24);
            match (sign, rate) {
                (Sign::Stopped, _) => {
                    self.pen.meter(x, self.y, w, None, None);
                    let style = sign.style(self.pen.theme);
                    self.pen.set(x + w / 2, self.y, '×', style);
                }
                (_, Some(rate)) => {
                    // A path that carries something is never nothing.
                    let length = share(rate, most).sqrt().max(0.04);
                    self.pen.length(x, self.y, w, length, Ink::Along, false);
                    let text = per_second(rate, self.look);
                    self.muted(x + w + 2, self.y, &text);
                }
                (_, None) => {}
            }
            self.y += 1;
        }
    }

    fn store(&mut self, pools: &[Pool], devices: &[DeviceGroup]) {
        let long = names(pools.iter().map(|pool| &pool.name), 14) + 2;
        let most = pools.iter().map(|pool| pool.capacity).max().unwrap_or(1);
        let room = self.w.saturating_sub(long + 20).min(50);
        for pool in pools {
            self.name(&pool.name, long, pooled(pool));
            let x = self.x + long + 2;
            let w = pool_width(pool, most, room);
            pool_bar(self.pen, x, self.y, w, pool);
            let values = [("size", free(pool, self.look))];
            let values = values.each_ref().map(|(name, value)| (*name, value.as_str()));
            let text = self.look.texts.fill("tui.figure.free", &values);
            self.pen.strong(x + room + 2, self.y, &text, 16);
            self.y += 1;
            if let Some(before) = pool.before {
                self.pen.tick(x, self.y, w, before / 100.0, '╵');
                self.y += 1;
            }
            let kinds: Vec<String> = pool
                .parts
                .iter()
                .filter(|part| !part.name.is_empty())
                .map(|part| {
                    let size = format::bytes(self.look.texts.lang(), part.bytes);
                    format!("{} {size}", clean(&part.name))
                })
                .collect();
            if !kinds.is_empty() {
                self.muted(x, self.y, &kinds.join(" · "));
                self.y += 1;
            }
            self.y += 1;
        }
        let long = names(devices.iter().map(|group| &group.machine), 14) + 2;
        for group in devices {
            self.name(&group.machine, long, Sign::Fine);
            let all: Vec<_> = group
                .devices
                .iter()
                .map(|one| Sign::of(one.state).cell(self.pen.theme))
                .collect();
            let x = self.x + long + 2;
            let rows = self.pen.things(x, self.y, 34, 2, &all);
            let least = group.devices.iter().filter_map(|one| one.life);
            let least = least.fold(f64::INFINITY, f64::min);
            if least.is_finite() {
                let life = format::percent(least * 100.0);
                let text = self.look.texts.fill("tui.figure.life", &[("percent", &life)]);
                self.muted(x + 36, self.y, &text);
            }
            self.y += rows.max(1);
        }
    }

    fn spans(&mut self, now: u64, spans: &[Span]) {
        let long = names(spans.iter().map(|span| &span.name), 24) + 2;
        for span in spans.iter().rev() {
            self.thing(1);
            let lasting = lasts(span);
            let role = if lasting { Role::Bad } else { Role::Muted };
            let style = self.role(role);
            let mark = if lasting { '×' } else { '✓' };
            self.pen.set(self.x, self.y, mark, style);
            let x = self.x + 2;
            if lasting {
                self.pen.strong(x, self.y, &clean(&span.name), long);
            } else {
                self.pen.text(x, self.y, &clean(&span.name), style, long);
            }
            let to = span.to.unwrap_or(now);
            let text = lasted(to.saturating_sub(span.from));
            self.pen.text(x + long, self.y, &text, style, 8);
            let from = self.look.time(span.from);
            let when = match span.to {
                Some(to) => format!("{from} – {}", self.look.time(to)),
                None => from,
            };
            self.muted(x + long + 9, self.y, &when);
            self.y += 1;
        }
    }

    fn reach(&mut self, things: &[Reached], refused: &[u64]) {
        let all: Vec<_> = things.iter().map(|one| reach_cell(one, self.pen)).collect();
        self.y += self.pen.things(self.x, self.y, self.w.min(60), 2, &all) + 1;
        let texts = self.look.texts;
        for thing in things.iter().filter(|thing| open(thing)) {
            self.thing(1);
            self.pen
                .set(self.x, self.y, '▲', self.pen.theme.role(Role::Warn));
            let name = clean(&thing.name);
            let end = self.pen.strong(self.x + 2, self.y, &name, 20);
            self.muted(end + 2, self.y, &texts.t("tui.reach.open"));
            self.y += 1;
        }
        let outside = |one: &Reached| one.measured && one.reach == Extent::Outside;
        type Is<'f> = &'f dyn Fn(&Reached) -> bool;
        let groups: [(&str, Is<'_>); 4] = [
            ("tui.reach.declared", &|one| outside(one) && one.declared),
            ("tui.reach.network", &|one| {
                one.measured && one.reach == Extent::Network
            }),
            ("tui.reach.server", &|one| {
                one.measured && one.reach == Extent::Server
            }),
            ("tui.reach.unread", &|one| {
                !one.measured || one.reach == Extent::Unknown
            }),
        ];
        let long = groups
            .iter()
            .map(|(key, _)| count(width(&texts.t(key))))
            .max()
            .unwrap_or(0);
        for (key, is) in groups {
            let of: Vec<&Reached> = things.iter().filter(|one| is(one)).collect();
            let Some(first) = of.first() else { continue };
            let (c, style) = reach_cell(first, self.pen);
            self.pen.set(self.x, self.y, c, style);
            self.muted(self.x + 2, self.y, &texts.t(key));
            let all: Vec<String> = of.iter().map(|one| clean(&one.name)).collect();
            let plain = self.role(Role::Plain);
            let left = self.x + 4 + long;
            let room = (self.x + self.w).saturating_sub(left);
            self.pen.text(left, self.y, &all.join(", "), plain, room);
            self.y += 1;
        }
        let refused: u64 = refused.iter().sum();
        if refused > 0 {
            let text = texts.count("tui.reach.refused", refused);
            self.muted(self.x + 2, self.y, &text);
            self.y += 1;
        }
    }

    fn playing(&mut self, figure: &Figure) {
        let Figure::Playing {
            title,
            place,
            position,
            left,
            arriving,
            ..
        } = figure
        else {
            return;
        };
        if let Some(title) = title {
            let end = self.pen.strong(self.x, self.y, &clean(title), self.w);
            if let Some(place) = place {
                self.muted(end + 2, self.y, &clean(place));
            }
            self.y += 1;
        }
        let w = self.w.saturating_sub(12).min(60);
        match position {
            Some(position) => self.pen.bar(self.x, self.y, w, *position, Ink::Along),
            None => self.pen.meter(self.x, self.y, w, None, None),
        }
        if let Some(left) = left {
            let text = format!("−{left} min");
            let now = self.pen.theme.now();
            self.pen.text(self.x + w + 2, self.y, &text, now, 10);
        }
        self.y += 2;
        let long = names(arriving.iter().map(|one| &one.title), 24) + 2;
        for one in arriving {
            self.arrival(one, long);
        }
    }

    fn arrival(&mut self, one: &Arriving, long: u16) {
        self.thing(1);
        self.name(&one.title, long, Sign::Fine);
        let w = self.w.saturating_sub(long + 8).min(34);
        self.pen
            .bar(self.x + long, self.y, w, one.share, Ink::Whole);
        let text = if one.share >= 1.0 {
            "✓".to_string()
        } else {
            format::percent(one.share * 100.0)
        };
        self.muted(self.x + long + w + 2, self.y, &text);
        self.y += 1;
    }

    fn job(&mut self, job: &Job) {
        self.pen.strong(self.x, self.y, &clean(&job.name), self.w);
        self.y += 1;
        let steps = count(job.steps.len());
        let at = u16::try_from(job.at).unwrap_or(u16::MAX);
        let columns = self
            .pen
            .steps(self.x, self.y, 2, steps, at, job.failed);
        let end = columns.last().map_or(self.x, |last| last + 3);
        if let Some(step) = job.steps.get(usize::from(at)) {
            let style = if job.failed {
                self.role(Role::Bad)
            } else {
                self.pen.theme.now()
            };
            self.pen.text(end, self.y, &clean(step), style, 24);
        }
        self.y += 1;
    }

    fn tasks(&mut self, tasks: &[Task], week: &[Option<Vec<f64>>]) {
        let long = names(tasks.iter().map(|task| &task.name), 20) + 2;
        for task in tasks {
            let sign = task.mark.and_then(mark_sign);
            self.name(&task.name, long, Sign::Fine);
            let w = self.w.saturating_sub(long + 20).min(34);
            self.pen
                .bar(self.x + long, self.y, w, task.share, Ink::Whole);
            let x = self.x + long + w + 2;
            if let Some((mark, role)) = sign {
                let style = self.role(role);
                self.pen.text(x, self.y, mark, style, 2);
            }
            let value = task.value.as_deref().map(clean).unwrap_or_default();
            self.muted(x + 2, self.y, &value);
            self.y += 2;
        }
        if !week.is_empty() {
            let days: Vec<Option<f64>> = week
                .iter()
                .map(|day| {
                    let day = day.as_ref()?;
                    let count = f64::from(count(day.len().max(1)));
                    Some(day.iter().sum::<f64>() / count)
                })
                .collect();
            let end = self.muted(self.x, self.y, &self.look.texts.t("tui.figure.week"));
            let x = (self.x + long).max(end + 2);
            for (nth, day) in (0u16..).zip(&days) {
                let style = self.pen.theme.measure(1.0);
                self.pen
                    .spark(x + nth * 2, self.y, &[*day], (0.0, 1.0), style);
            }
            self.y += 1;
        }
    }

    fn trace(&mut self, figure: &Figure) {
        let Figure::Trace {
            points,
            plan,
            range,
            target,
            days,
            whole,
            named,
            over,
            ..
        } = figure
        else {
            return;
        };
        if let Some(whole) = whole {
            let last = points.iter().rposition(Option::is_some);
            let left = last.and_then(|at| points[at]).unwrap_or(0.0);
            let w = self.w.min(60);
            self.pen
                .bar(self.x, self.y, w, share(left, *whole), Ink::Along);
            if let Some(planned) = last.and_then(|at| plan.get(at).copied().flatten()) {
                self.pen
                    .tick(self.x, self.y + 1, w, share(planned, *whole), '▴');
            }
            if let Some(over) = over {
                let text = format!("▲ {}", clean(over));
                let warn = self.role(Role::Warn);
                self.pen.text(self.x + w + 2, self.y, &text, warn, 16);
            }
            self.y += 3;
        }
        let known = || {
            let marks = range.iter().flatten().chain(target).copied();
            points.iter().chain(plan).flatten().copied().chain(marks)
        };
        let high = known().fold(f64::NEG_INFINITY, f64::max);
        let low = known().fold(f64::INFINITY, f64::min);
        if !high.is_finite() {
            return;
        }
        // From nothing when it is what is left of a whole, else a little
        // under the least.
        let low = if whole.is_some() {
            low.min(0.0)
        } else {
            low - (high - low) * 0.15
        };
        let at = |value: f64| share(value - low, high - low);
        let lang = self.look.texts.lang();
        let labels: Vec<(f64, String)> = range
            .iter()
            .flatten()
            .chain(target)
            .map(|value| (*value, format::number(lang, *value)))
            .collect();
        let margin = labels
            .iter()
            .map(|(_, text)| count(width(text)) + 1)
            .max()
            .unwrap_or(0);
        let plot = Rect::new(
            self.x + margin,
            self.y,
            self.w.saturating_sub(margin).min(72),
            7,
        );
        let theme = self.pen.theme;
        // A line, so that the plan and the range are seen on both sides.
        let mut before = None;
        let line: Vec<_> = stretched(points, usize::from(plot.width) * 2)
            .into_iter()
            .map(|value| {
                let here = value.map(at);
                let from = before.or(here);
                before = here;
                let (from, here) = (from?, here?);
                Some((from.min(here), from.max(here)))
            })
            .collect();
        self.pen.dots(plot, &line, |t| theme.measure(t));
        let plain = self.role(Role::Plain);
        let muted = self.role(Role::Muted);
        for (value, text) in &labels {
            let row = plot.y + row_of(at(*value), plot.height);
            self.dotted(plot, row, plain);
            self.pen.right(plot.x - 1, row, text, muted);
        }
        for (nth, value) in (0u16..).zip(stretched(plan, usize::from(plot.width))) {
            if let Some(value) = value.filter(|_| nth % 2 == 0) {
                let row = plot.y + row_of(at(value), plot.height);
                self.dotted(Rect::new(plot.x + nth, plot.y, 1, 1), row, plain);
            }
        }
        self.y = plot.bottom();
        if !days.is_empty() {
            // Under the points they are of: what has not come is not known.
            let mut days = days.clone();
            days.resize(points.len().max(days.len()), None);
            let bars = stretched(&days, usize::from(plot.width));
            self.pen
                .spark(plot.x, self.y, &bars, (0.0, largest(&days)), muted);
            self.y += 1;
        }
        let across = f64::from(plot.width) / f64::from(count(points.len().max(1)));
        for one in named {
            let x = plot.x + cells(f64::from(one.at) * across);
            self.muted(x, self.y, &clean(&one.text));
        }
        self.y += u16::from(!named.is_empty());
    }

    fn workers(&mut self, workers: &[Worker]) {
        let long = names(workers.iter().map(|one| &one.name), 20) + 2;
        for worker in workers {
            let mut sign = Sign::of(worker.state);
            if worker.waits {
                sign = sign.max(Sign::Attention);
            }
            self.name(&worker.name, long, sign);
            let x = self.x + long + 2;
            let end = match (worker.step, worker.steps) {
                (Some(step), Some(steps)) => {
                    let small = |many: u32| u16::try_from(many.min(24)).unwrap_or(24);
                    let columns = self
                        .pen
                        .steps(x, self.y, 0, small(steps), small(step), false);
                    columns.last().map_or(x, |last| last + 1)
                }
                _ => self.muted(x, self.y, "·"),
            };
            if worker.waits {
                let warn = self.role(Role::Warn);
                let text = self.look.texts.t("tui.figure.approval");
                self.pen.text(end + 2, self.y, &text, warn, 30);
            }
            self.y += 1;
        }
    }

    fn queue(&mut self, figure: &Figure) {
        let Figure::Queue {
            capacity,
            running,
            waiting,
            done,
            failed,
            providers,
        } = figure
        else {
            return;
        };
        let w = self.w.saturating_sub(16).min(60);
        let held: f64 = running.iter().map(|one| one.amount).sum();
        self.pen
            .bar(self.x, self.y, w, share(held, *capacity), Ink::Along);
        let lang = self.look.texts.lang();
        let values = [
            ("done", format::number(lang, held)),
            ("total", format::number(lang, *capacity)),
        ];
        let values = values.each_ref().map(|(name, value)| (*name, value.as_str()));
        let text = self.look.texts.fill("tui.figure.done", &values);
        self.muted(self.x + w + 2, self.y, &text);
        self.y += 1;
        let mut x = self.x;
        if *waiting > 0 {
            x = self.muted(x, self.y, &queued(*waiting, self.look.texts)) + 3;
        }
        if *done > 0 {
            x = self.muted(x, self.y, &format!("✓ {done}")) + 3;
        }
        if *failed > 0 {
            let bad = self.role(Role::Bad);
            self.pen.text(x, self.y, &format!("× {failed}"), bad, 8);
        }
        self.y += 2;
        self.running(running, *capacity);
        self.providers(providers);
    }

    fn running(&mut self, running: &[Running], capacity: f64) {
        let long = names(running.iter().map(|one| &one.name), 20) + 2;
        for one in running {
            self.name(&one.name, long, Sign::Fine);
            let w = self.w.saturating_sub(long + 8).min(34);
            let part = share(one.amount, capacity);
            self.pen
                .length(self.x + long, self.y, w, part, Ink::Along, false);
            let text = format::number(self.look.texts.lang(), one.amount);
            self.muted(self.x + long + w + 2, self.y, &text);
            self.y += 1;
        }
        self.y += u16::from(!running.is_empty());
    }

    fn providers(&mut self, providers: &[Provider]) {
        let long = names(providers.iter().map(|one| &one.name), 20) + 2;
        let most = providers.iter().map(|one| one.amount).fold(0.0, f64::max);
        for one in providers {
            self.name(&one.name, long, Sign::Fine);
            let w = cells(share(one.amount, most) * 24.0).max(1);
            for at in 0..w {
                // One that takes no work is a dashed line.
                let (c, role) = if one.accepting {
                    ('━', Role::Plain)
                } else {
                    ('┄', Role::Muted)
                };
                let style = self.role(role);
                self.pen.set(self.x + long + at, self.y, c, style);
            }
            let text = format::number(self.look.texts.lang(), one.amount);
            self.muted(self.x + long + 26, self.y, &text);
            self.y += 1;
        }
    }

    fn decks(&mut self, decks: &[Deck], ahead: &[u32]) {
        let long = names(decks.iter().map(|deck| &deck.name), 20) + 2;
        let most = decks.iter().map(|deck| deck.due).max().unwrap_or(0);
        for deck in decks {
            self.name(&deck.name, long, Sign::Fine);
            // As long as what is due in it.
            let due = share(f64::from(deck.due), f64::from(most));
            let w = cells(due * 34.0).max(1);
            let done = share(f64::from(deck.done), f64::from(deck.due));
            self.pen
                .bar(self.x + long, self.y, w, done, Ink::Along);
            let text = format!("{}/{}", deck.done, deck.due);
            self.muted(self.x + long + 36, self.y, &text);
            self.y += 2;
        }
        if !ahead.is_empty() {
            let values: Vec<_> = ahead.iter().map(|many| Some(f64::from(*many))).collect();
            let text = self
                .look
                .texts
                .fill("tui.figure.ahead", &[("count", &ahead.len().to_string())]);
            let end = self.muted(self.x, self.y, &text);
            let x = (self.x + long).max(end + 2);
            let style = self.role(Role::Muted);
            self.pen
                .spark(x, self.y, &values, (0.0, largest(&values)), style);
            self.pen.set(x, self.y, first(&values), self.pen.theme.now());
            self.y += 1;
        }
    }
}

/// The column of today, among those of the days ahead.
fn first(values: &[Option<f64>]) -> char {
    let level = share(values.first().copied().flatten().unwrap_or(0.0), largest(values));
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
