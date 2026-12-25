//! What a figure is made of in a terminal: cells, half cells, eighths and
//! braille, in the theme's colours. Every state has a character of its own
//! or a length, so that a drawing without colour says the same.

use crate::render::Role;
use crate::text::{truncate, width};
use crate::tui::theme::Theme;
use paapeos_core::model::Health;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::symbols::Marker;
use ratatui::widgets::canvas::{Canvas, Points};
use ratatui::widgets::Widget;

/// How a thing is, the worst last. In order is silence: it has no mark.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sign {
    /// In order.
    #[default]
    Fine,
    /// Nobody read it.
    Unread,
    /// Past a limit, or degraded; nothing has stopped.
    Attention,
    /// It has stopped.
    Stopped,
}

impl Sign {
    /// The sign of a state; an absent one means in order.
    #[must_use]
    pub fn of(health: Option<Health>) -> Sign {
        match health {
            None | Some(Health::Up) => Sign::Fine,
            Some(Health::Degraded) => Sign::Attention,
            Some(Health::Down) => Sign::Stopped,
            Some(Health::Unknown) => Sign::Unread,
        }
    }

    /// Its character; none when in order.
    #[must_use]
    pub fn mark(self) -> Option<char> {
        match self {
            Sign::Fine => None,
            Sign::Unread => Some('·'),
            Sign::Attention => Some('▲'),
            Sign::Stopped => Some('×'),
        }
    }

    /// Its style.
    #[must_use]
    pub fn style(self, theme: &Theme) -> Style {
        theme.role(match self {
            Sign::Fine => Role::Plain,
            Sign::Unread => Role::Muted,
            Sign::Attention => Role::Warn,
            Sign::Stopped => Role::Bad,
        })
    }

    /// The character and the style of one cell that stands for one thing.
    #[must_use]
    pub fn cell(self, theme: &Theme) -> (char, Style) {
        (self.mark().unwrap_or('■'), self.style(theme))
    }
}

/// The nearest whole number of cells; nothing for what is not a number.
#[must_use]
pub fn cells(value: f64) -> u16 {
    // Clamped to what the type holds, so the cast cannot truncate; a NaN
    // casts to 0.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let whole = value.round().clamp(0.0, f64::from(u16::MAX)) as u16;
    whole
}

/// `part` of `whole`, from 0 to 1; 0 when there is no whole.
#[must_use]
pub fn share(part: f64, whole: f64) -> f64 {
    if whole > 0.0 && part.is_finite() {
        (part / whole).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The value of each of `n` equal parts of `points`, the mean of what falls
/// in it or the point it falls on.
#[must_use]
pub fn resample(points: &[Option<f64>], n: usize) -> Vec<Option<f64>> {
    (0..n)
        .map(|at| {
            let from = at * points.len() / n;
            let to = ((at + 1) * points.len() / n).clamp(from + 1, points.len().max(from + 1));
            let known: Vec<f64> = points
                .get(from..to)?
                .iter()
                .flatten()
                .copied()
                .filter(|value| value.is_finite())
                .collect();
            let count = u32::try_from(known.len()).ok().filter(|count| *count > 0)?;
            Some(known.iter().sum::<f64>() / f64::from(count))
        })
        .collect()
}

/// The largest known value, or 0.
#[must_use]
pub fn largest(points: &[Option<f64>]) -> f64 {
    points.iter().flatten().copied().fold(0.0, f64::max)
}

const UP: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const ALONG: [char; 9] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];

/// What a text console has in the place of a character it lacks.
fn on_console(c: char) -> char {
    match c {
        '▁' => ' ',
        '▂'..='▅' => '▄',
        '▆' | '▇' => '█',
        '▏' => ' ',
        '▎' | '▍' | '▋' => '▌',
        '▊' | '▉' => '█',
        '□' => '░',
        '●' => '■',
        '◉' => '►',
        '┄' | '┈' => '·',
        '▴' => '▲',
        '✓' => '√',
        '╵' => '│',
        '╭' => '┌',
        '╮' => '┐',
        '╰' => '└',
        '╯' => '┘',
        other => other,
    }
}

/// How a bar is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// From the theme's cyan to its accent, along it.
    Along,
    /// The accent.
    Whole,
    /// The colour of what asks for attention.
    Warn,
}

/// A hand that draws on some cells. Outside its area it draws nothing.
pub struct Pen<'a> {
    /// Where it draws.
    pub buf: &'a mut Buffer,
    /// With what.
    pub theme: &'a Theme,
    /// Which cells it may touch.
    pub area: Rect,
}

impl Pen<'_> {
    /// One cell.
    pub fn set(&mut self, x: u16, y: u16, c: char, style: Style) {
        if self.area.contains((x, y).into()) {
            let c = if self.theme.console() {
                on_console(c)
            } else {
                c
            };
            self.buf[(x, y)].set_char(c).set_style(style);
        }
    }

    /// A line of text, cut with `…` at `room` columns and at the edge.
    /// Returns the column after it.
    pub fn text(&mut self, x: u16, y: u16, text: &str, style: Style, room: u16) -> u16 {
        if !self.area.contains((x, y).into()) {
            return x;
        }
        let room = room.min(self.area.right() - x);
        let text = truncate(text, usize::from(room));
        self.buf.set_string(x, y, &text, style);
        x + u16::try_from(width(&text)).unwrap_or(room)
    }

    /// A line of text that ends before the column `end`.
    pub fn right(&mut self, end: u16, y: u16, text: &str, style: Style) {
        let wide = u16::try_from(width(text)).unwrap_or(u16::MAX);
        if let Some(x) = end.checked_sub(wide) {
            self.text(x, y, text, style, wide);
        }
    }

    /// A colour behind a stretch of a row.
    pub fn ground(&mut self, x: u16, y: u16, w: u16, style: Style) {
        let row = Rect::new(x, y, w, 1).intersection(self.area);
        self.buf.set_style(row, style);
    }

    /// A value against its limit: the bar is the measure, `│` the limit, and
    /// past it the bar is of another colour and of another texture.
    pub fn meter(&mut self, x: u16, y: u16, w: u16, percent: Option<f64>, limit: Option<f64>) {
        let Some(percent) = percent.filter(|value| value.is_finite()) else {
            for at in 0..w {
                self.set(x + at, y, '┄', self.theme.role(Role::Muted));
            }
            return;
        };
        let reached = percent.clamp(0.0, 100.0) / 100.0 * f64::from(w);
        let end = w.saturating_sub(1);
        let limit = limit.map(|limit| (limit, cells(limit / 100.0 * f64::from(w)).min(end)));
        // Past the limit by less than a cell is past it too.
        let over = limit.filter(|(limit, _)| percent >= *limit);
        let warn = self.theme.role(Role::Warn);
        for at in 0..w {
            let filled = reached - f64::from(at);
            if over.is_some_and(|(_, mark)| at == mark || (at > mark && filled >= 0.5)) {
                self.set(x + at, y, '▓', warn);
            } else if filled >= 0.5 {
                let c = if filled >= 1.0 { '█' } else { '▌' };
                let t = f64::from(at) / f64::from(w);
                self.set(x + at, y, c, self.theme.measure(t));
            } else {
                self.set(x + at, y, '─', self.theme.track());
            }
        }
        if let (Some((_, mark)), None) = (limit, over) {
            self.set(x + mark, y, '│', self.theme.role(Role::Plain));
        }
    }

    /// A share of a whole, from 0 to 1, to the eighth of a cell, on its
    /// track.
    pub fn bar(&mut self, x: u16, y: u16, w: u16, share: f64, ink: Ink) {
        self.length(x, y, w, share, ink, true);
    }

    /// A length among others under it: a bar, with or without its track.
    pub fn length(&mut self, x: u16, y: u16, w: u16, share: f64, ink: Ink, track: bool) {
        let eighths = cells(share.clamp(0.0, 1.0) * f64::from(w) * 8.0);
        for at in 0..w {
            let filled = usize::from(eighths.saturating_sub(at * 8).min(8));
            let style = match ink {
                Ink::Along => self
                    .theme
                    .measure(f64::from(at) / f64::from(w.max(2) - 1)),
                Ink::Whole => self.theme.measure(1.0),
                Ink::Warn => self.theme.role(Role::Warn),
            };
            if self.theme.grounds() && track {
                let style = style.patch(self.theme.track_ground());
                self.set(x + at, y, ALONG[filled], style);
            } else if filled >= 4 || (!track && filled > 0) {
                let c = if track { ['▌', '█'][filled / 8] } else { ALONG[filled] };
                self.set(x + at, y, c, style);
            } else if track {
                self.set(x + at, y, '─', self.theme.track());
            }
        }
    }

    /// The mark of a limit or of a plan on a bar, `share` of the way along.
    pub fn tick(&mut self, x: u16, y: u16, w: u16, share: f64, c: char) {
        let at = cells(share.clamp(0.0, 1.0) * f64::from(w)).min(w.saturating_sub(1));
        self.set(x + at, y, c, self.theme.role(Role::Plain));
    }

    /// A bar one cell wide that grows up in the `h` rows from `y`.
    pub fn column(&mut self, x: u16, y: u16, h: u16, share: f64, style: Style) {
        let eighths = cells(share.clamp(0.0, 1.0) * f64::from(h) * 8.0);
        for up in 0..h {
            let filled = usize::from(eighths.saturating_sub(up * 8).min(8));
            let style = style.patch(self.theme.track_ground());
            // With no colour behind it, an empty cell says where the column is.
            if filled == 0 && !self.theme.grounds() {
                self.set(x, y + h - 1 - up, '·', self.theme.track());
            } else {
                self.set(x, y + h - 1 - up, UP[filled], style);
            }
        }
    }

    /// A row of columns, a value a cell, from `low` to `high`; `·` where
    /// nothing is known.
    pub fn spark(
        &mut self,
        x: u16,
        y: u16,
        values: &[Option<f64>],
        (low, high): (f64, f64),
        style: Style,
    ) {
        for (at, value) in (0u16..).zip(values) {
            match value {
                Some(value) => {
                    let level = 1 + cells(share(value - low, high - low) * 7.0);
                    self.set(x + at, y, UP[usize::from(level.min(8))], style);
                }
                None => self.set(x + at, y, '·', self.theme.role(Role::Muted)),
            }
        }
    }

    /// One cell a thing, `step` columns apart, in as many rows as it takes
    /// of `w` columns. Returns how many rows.
    pub fn things(&mut self, x: u16, y: u16, w: u16, step: u16, all: &[(char, Style)]) -> u16 {
        let a_row = ((w + step - 1) / step).max(1);
        let mut rows = 0;
        for (at, (c, style)) in (0u16..).zip(all) {
            rows = at / a_row + 1;
            self.set(x + at % a_row * step, y + at / a_row, *c, *style);
        }
        rows
    }

    /// The steps of a job: done `●`, now `◉`, to come `○`; a failure is a
    /// break at its step with `×`. Returns the column of each step.
    pub fn steps(&mut self, x: u16, y: u16, gap: u16, steps: u16, at: u16, failed: bool) -> Vec<u16> {
        let muted = self.theme.role(Role::Muted);
        let plain = self.theme.role(Role::Plain);
        let mut columns = Vec::new();
        for step in 0..steps {
            let here = x + step * (gap + 1);
            columns.push(here);
            let (c, style) = if step < at {
                ('●', plain)
            } else if step > at {
                ('○', muted)
            } else if failed {
                ('×', self.theme.role(Role::Bad))
            } else {
                ('◉', self.theme.now())
            };
            self.set(here, y, c, style);
            if step + 1 < steps {
                for between in 1..=gap {
                    let (c, style) = if step < at { ('─', plain) } else { ('┄', muted) };
                    self.set(here + between, y, c, style);
                }
            }
        }
        columns
    }

    /// The columns of a drawing in dots, each from one height to another,
    /// both from 0 (the foot) to 1: braille, or half cells on a console.
    /// `style` is asked for the way along, from 0 to 1.
    pub fn dots(
        &mut self,
        area: Rect,
        columns: &[Option<(f64, f64)>],
        style: impl Fn(f64) -> Style,
    ) {
        for position in area.intersection(self.area).positions() {
            self.buf[position].set_char(' ');
        }
        self.over(area, columns, style);
    }

    /// As [`Pen::dots`], over what is already drawn there: a cell keeps the
    /// dots it has.
    pub fn over(
        &mut self,
        area: Rect,
        columns: &[Option<(f64, f64)>],
        style: impl Fn(f64) -> Style,
    ) {
        let area = area.intersection(self.area);
        if area.is_empty() || columns.is_empty() {
            return;
        }
        let across = if self.theme.console() { 1 } else { 2 };
        let up = if self.theme.console() { 2 } else { 4 };
        let (wide, high) = (area.width * across, area.height * up);
        let top = f64::from(high) - 1.0;
        let mut coords = Vec::new();
        for px in 0..wide {
            let at = usize::from(px) * columns.len() / usize::from(wide);
            let Some((from, to)) = columns.get(at).copied().flatten() else {
                continue;
            };
            let (from, to) = (cells(from.clamp(0.0, 1.0) * top), cells(to.clamp(0.0, 1.0) * top));
            coords.extend((from..=to).map(|py| (px, py)));
        }
        if self.theme.console() {
            self.halves(area, &coords, style);
            return;
        }
        // Drawn apart: the canvas gives its cells a background, and this one
        // is the page's.
        let mut apart = Buffer::empty(area);
        let points: Vec<(f64, f64)> = coords
            .iter()
            .map(|(px, py)| (f64::from(*px), f64::from(*py)))
            .collect();
        Canvas::default()
            .marker(Marker::Braille)
            .x_bounds([0.0, f64::from(wide) - 1.0])
            .y_bounds([0.0, top])
            .paint(|context| {
                context.draw(&Points::new(&points, ratatui::style::Color::White));
            })
            .render(area, &mut apart);
        for position in area.positions() {
            let drawn = braille(apart[position].symbol());
            if drawn > 0 {
                let both = drawn | braille(self.buf[position].symbol());
                let t = f64::from(position.x - area.x) / f64::from(area.width);
                let c = char::from_u32(0x2800 + both).unwrap_or(' ');
                self.buf[position].set_char(c).set_style(style(t));
            }
        }
    }

    fn halves(&mut self, area: Rect, coords: &[(u16, u16)], style: impl Fn(f64) -> Style) {
        let mut lit = vec![[false; 2]; usize::from(area.width) * usize::from(area.height)];
        for (px, py) in coords {
            let row = area.height - 1 - py / 2;
            let cell = usize::from(row) * usize::from(area.width) + usize::from(*px);
            if let Some(cell) = lit.get_mut(cell) {
                cell[usize::from(py % 2)] = true;
            }
        }
        for (position, [foot, head]) in area.positions().zip(lit) {
            let there = self.buf[position].symbol();
            let foot_there = foot || matches!(there, "▄" | "█");
            let head_there = head || matches!(there, "▀" | "█");
            let c = match (foot_there, head_there) {
                _ if !foot && !head => continue,
                (true, true) => '█',
                (true, false) => '▄',
                (false, _) => '▀',
            };
            let t = f64::from(position.x - area.x) / f64::from(area.width);
            self.buf[position].set_char(c).set_style(style(t));
        }
    }

    /// A frame: its title set into the border at the left, one number at
    /// the right, the keys that act on it in the lower edge. Returns what is
    /// inside.
    pub fn frame(&mut self, rect: Rect, title: &str, number: &str, keys: &str) -> Rect {
        let edge = self.theme.border(true);
        let (right, foot) = (rect.right() - 1, rect.bottom() - 1);
        for x in rect.x + 1..right {
            self.set(x, rect.y, '─', edge);
            self.set(x, foot, '─', edge);
        }
        for y in rect.y + 1..foot {
            self.set(rect.x, y, '│', edge);
            self.set(right, y, '│', edge);
        }
        for (x, y, c) in [
            (rect.x, rect.y, '╭'),
            (right, rect.y, '╮'),
            (rect.x, foot, '╰'),
            (right, foot, '╯'),
        ] {
            self.set(x, y, c, edge);
        }
        let muted = self.theme.role(Role::Muted);
        let number = if number.is_empty() {
            String::new()
        } else {
            format!(" {number} ")
        };
        let taken = u16::try_from(width(&number)).unwrap_or(0);
        if !title.is_empty() {
            let room = rect.width.saturating_sub(6 + taken);
            let title = format!(" {} ", truncate(title, usize::from(room)));
            self.text(rect.x + 2, rect.y, &title, self.theme.title(), room + 2);
        }
        self.right(right - 1, rect.y, &number, muted);
        if !keys.is_empty() {
            let room = rect.width.saturating_sub(6);
            let keys = format!(" {} ", truncate(keys, usize::from(room)));
            self.text(rect.x + 2, foot, &keys, muted, room + 2);
        }
        Rect::new(
            rect.x + 2,
            rect.y + 1,
            rect.width.saturating_sub(4),
            rect.height.saturating_sub(2),
        )
    }
}

/// The dots of a braille character, as the last bits of its number; none for
/// any other.
fn braille(symbol: &str) -> u32 {
    let c = symbol.chars().next().map_or(0, u32::from);
    if (0x2800..=0x28FF).contains(&c) {
        c - 0x2800
    } else {
        0
    }
}

/// The figures of one large value a screen, 5 dots by 7: a crate for large
/// text has none this narrow.
const FIGURES: [(char, [u8; 7]); 18] = [
    ('0', [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E]),
    ('1', [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E]),
    ('2', [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F]),
    ('3', [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E]),
    ('4', [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02]),
    ('5', [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E]),
    ('6', [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E]),
    ('7', [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08]),
    ('8', [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E]),
    ('9', [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C]),
    ('h', [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11]),
    ('d', [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C]),
    (':', [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x00]),
    ('.', [0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x04]),
    (',', [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08]),
    ('-', [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00]),
    ('+', [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00]),
    ('/', [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10]),
];

/// The rows of a value drawn large.
pub const NUMERAL_ROWS: u16 = 4;

/// A value as what may be drawn large and what stands beside it small: its
/// unit. `None` when it does not start with a figure, or has more than six
/// characters to draw.
#[must_use]
pub fn split_value(value: &str) -> Option<(&str, &str)> {
    let value = value.trim();
    let large = |c: char| FIGURES.iter().any(|(known, _)| *known == c);
    let mut end = value.find(|c| !large(c)).unwrap_or(value.len());
    // "3h40" is one value; the letter of "12 h" or "40d" is its unit.
    if value[..end].ends_with(['h', 'd']) {
        end -= 1;
    }
    let (number, unit) = value.split_at(end);
    let starts = number.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+'));
    let any = number.contains(|c: char| c.is_ascii_digit());
    (starts && any && number.len() <= 6).then(|| (number, unit.trim()))
}

impl Pen<'_> {
    /// A value drawn large, six cells a character. Returns the columns it
    /// took.
    pub fn numeral(&mut self, x: u16, y: u16, number: &str) -> u16 {
        let style = self.theme.role(Role::Plain);
        let mut left = x;
        for c in number.chars() {
            let Some((_, rows)) = FIGURES.iter().find(|(known, _)| *known == c) else {
                continue;
            };
            for row in 0..NUMERAL_ROWS {
                let at = usize::from(row) * 2;
                let (head, foot) = (rows[at], rows.get(at + 1).copied().unwrap_or(0));
                for column in 0..5 {
                    let bit = 0x10 >> column;
                    let c = match (head & bit != 0, foot & bit != 0) {
                        (true, true) => '█',
                        (true, false) => '▀',
                        (false, true) => '▄',
                        (false, false) => continue,
                    };
                    self.set(left + column, y + row, c, style);
                }
            }
            left += 6;
        }
        left - x
    }

    /// A word in bold.
    pub fn strong(&mut self, x: u16, y: u16, text: &str, room: u16) -> u16 {
        let style = self
            .theme
            .role(Role::Plain)
            .add_modifier(Modifier::BOLD);
        self.text(x, y, text, style, room)
    }
}
