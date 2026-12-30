//! The figures of what plays, of what is behind, and of what people, agents
//! and machines have to do.

use super::super::waited;
use super::*;
use paapeos_core::presentation::ui::Named;

impl Whole<'_, '_, '_> {
    pub(super) fn playing(&mut self, figure: &Figure) {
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

    pub(super) fn job(&mut self, job: &Job) {
        self.pen.strong(self.x, self.y, &clean(&job.name), self.w);
        self.y += 1;
        let steps = count(job.steps.len());
        let at = u16::try_from(job.at).unwrap_or(u16::MAX);
        let columns = self.pen.steps(self.x, self.y, 2, steps, at, job.failed);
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

    pub(super) fn tasks(&mut self, tasks: &[Task], week: &[Option<Vec<f64>>]) {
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

    pub(super) fn trace(&mut self, figure: &Figure) {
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
            return self.only_days(days, named);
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

    /// The bars alone, when nothing else was measured.
    fn only_days(&mut self, days: &[Option<f64>], named: &[Named]) {
        if days.is_empty() {
            return;
        }
        let w = self.w.min(count(days.len()).saturating_mul(2)).max(1);
        let bars = stretched(days, usize::from(w));
        let style = self.pen.theme.measure(1.0);
        self.pen
            .spark(self.x, self.y, &bars, (0.0, largest(days)), style);
        self.y += 1;
        let across = f64::from(w) / f64::from(count(days.len()));
        // The newest first: a name another would lie on is not written.
        let mut free = self.x + w;
        for one in named.iter().rev() {
            let text = clean(&one.text);
            let wide = count(width(&text));
            let at = self.x + cells(f64::from(one.at) * across);
            let x = at.min(free.saturating_sub(wide));
            if x < self.x || x + wide > free {
                continue;
            }
            self.muted(x, self.y, &text);
            free = x.saturating_sub(1);
        }
        self.y += u16::from(!named.is_empty());
    }

    pub(super) fn workers(&mut self, workers: &[Worker]) {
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
            } else if let Some(value) = &worker.value {
                self.muted(end + 2, self.y, &clean(value));
            }
            self.y += 1;
        }
    }

    pub(super) fn queue(&mut self, figure: &Figure) {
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
        let held = held(running, providers);
        self.pen
            .bar(self.x, self.y, w, share(held, *capacity), Ink::Along);
        let lang = self.look.texts.lang();
        let values = [
            ("done", format::number(lang, held)),
            ("total", format::number(lang, *capacity)),
        ];
        let values = values
            .each_ref()
            .map(|(name, value)| (*name, value.as_str()));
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

    /// One row a thing: its name, what waits for somebody and what failed,
    /// and what it holds by step, the end first.
    pub(super) fn board(&mut self, things: &[Lane]) {
        let long = names(things.iter().map(|lane| &lane.name), 24) + 1;
        for lane in things {
            self.thing(1);
            let sign = waited(lane);
            self.name(&lane.name, long, sign);
            if lane.failing > 0 && lane.waiting > 0 {
                let warn = self.role(Role::Warn);
                self.pen.set(self.x + long + 2, self.y, '▲', warn);
            }
            let x = self.x + long + 4;
            let w = self.w.saturating_sub(long + 14).min(40);
            if sign == Sign::Unread {
                self.pen.meter(x, self.y, w, None, None);
                self.y += 2;
                continue;
            }
            let whole: u32 = lane.counts.iter().sum();
            let last = lane.counts.len().saturating_sub(1);
            let mut from = 0;
            let mut upto = 0;
            for (step, held) in lane.counts.iter().enumerate().rev() {
                upto += held;
                let to = cells(share(f64::from(upto), f64::from(whole)) * f64::from(w));
                let (c, style) = if step == last {
                    ('█', self.pen.theme.measure(1.0))
                } else if step > 0 {
                    ('▓', self.pen.theme.measure(0.5))
                } else {
                    ('░', self.role(Role::Muted))
                };
                for at in from..to {
                    self.pen.set(x + at, self.y, c, style);
                }
                from = from.max(to);
            }
            let done = lane.counts.last().copied().unwrap_or(0);
            self.muted(x + w + 2, self.y, &format!("{done}/{whole}"));
            self.y += 2;
        }
    }

    pub(super) fn decks(&mut self, decks: &[Deck], ahead: &[u32]) {
        let long = names(decks.iter().map(|deck| &deck.name), 20) + 2;
        let most = decks.iter().map(|deck| deck.due).max().unwrap_or(0);
        for deck in decks {
            self.name(&deck.name, long, Sign::Fine);
            // As long as what is due in it.
            let due = share(f64::from(deck.due), f64::from(most));
            let w = cells(due * 34.0).max(1);
            let done = share(f64::from(deck.done), f64::from(deck.due));
            self.pen.bar(self.x + long, self.y, w, done, Ink::Along);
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
            self.pen
                .set(x, self.y, first(&values), self.pen.theme.now());
            self.y += 1;
        }
    }
}
