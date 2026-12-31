//! The overview: the answer, the day, and one area a module, each with its
//! own drawing. `paapeos status` draws the same on a terminal.

use crate::render::{wrap, Line, Role};
use crate::text::width;
use crate::tui::figures::cells::{split_value, Pen, Sign, NUMERAL_ROWS};
use crate::tui::figures::{self, Answer, Look};
use paapeos_core::presentation::figure::Figure;
use ratatui::layout::Rect;
use std::borrow::Cow;

/// From this width on a screen has two panes, and an area more rows.
pub const WIDE_WIDTH: u16 = 120;
/// Under this height or this width the value is not drawn large.
const LARGE: (u16, u16) = (80, 24);

/// One area: a module that has a figure.
#[derive(Debug, Clone)]
pub struct Area<'a> {
    /// Its name.
    pub name: String,
    /// Its figure.
    pub figure: Cow<'a, Figure>,
    /// The answer of its screen.
    pub answer: Option<&'a Answer>,
}

/// What the overview shows.
#[derive(Debug, Clone)]
pub struct Overview<'a> {
    /// The answer of its own screen, for a day when all is in order.
    pub answer: Option<&'a Answer>,
    /// The areas, in the order of their keys.
    pub areas: Vec<Area<'a>>,
}

impl Overview<'_> {
    /// What is worst, in the words of its own screen: among areas as bad as
    /// each other the one that says since when, then the first.
    fn said(&self) -> Option<&Answer> {
        let worst = self
            .areas
            .iter()
            .rev()
            .filter(|area| area.answer.is_some())
            .map(|area| (figures::sign(&area.figure), area))
            .max_by_key(|(sign, area)| (*sign, matches!(*area.figure, Figure::Day { .. })));
        match worst {
            Some((sign, area)) if sign >= Sign::Attention => area.answer,
            _ => self.answer,
        }
    }

    /// How many areas have stopped, and how many ask for attention.
    #[must_use]
    pub fn counts(&self) -> (usize, usize) {
        let of = |sign| {
            let is = |area: &&Area<'_>| figures::sign(&area.figure) == sign;
            self.areas.iter().filter(is).count()
        };
        (of(Sign::Stopped), of(Sign::Attention))
    }
}

/// Draws the answer of a screen from the head of `at`: its value large, and
/// beside it one sentence and one note. Returns the rows it takes.
pub(super) fn answer(pen: &mut Pen<'_>, at: Rect, answer: &Answer, screen: Rect) -> u16 {
    let large = screen.width >= LARGE.0 && screen.height >= LARGE.1;
    let mut x = at.x;
    match split_value(&answer.value).filter(|_| large) {
        Some((number, unit)) => {
            x += pen.numeral(x, at.y, number);
            if unit.is_empty() {
                x += 3;
            } else {
                x = pen.strong(x + 1, at.y + 1, unit, 12) + 3;
            }
        }
        None if !answer.value.is_empty() => {
            x = pen.strong(x, at.y + u16::from(large), &answer.value, at.width / 2) + 3;
        }
        None => {}
    }
    let room = usize::from(at.right().saturating_sub(x));
    let piece = |text: &str, role: Role, most: usize| {
        let mut rows = if text.is_empty() {
            Vec::new()
        } else {
            wrap(&Line::of(text, role), room)
        };
        rows.truncate(most);
        rows
    };
    let mut rows = piece(&answer.sentence, Role::Strong, 2);
    rows.extend(piece(&answer.note, Role::Muted, 2));
    // What the value counts stands over them, as after the value itself.
    let label = piece(&answer.label, Role::Muted, 1);
    let labelled = large && !label.is_empty();
    if labelled || rows.is_empty() {
        rows.splice(0..0, label);
    }
    rows.truncate(usize::from(if large { NUMERAL_ROWS } else { 2 }));
    // Beside the middle of the value when there is room above.
    let down = u16::from(large && !labelled && rows.len() < usize::from(NUMERAL_ROWS));
    for (y, row) in (at.y + down..).zip(&rows) {
        let mut left = x;
        for span in &row.spans {
            let style = pen.theme.role(span.role);
            left = pen.text(left, y, &span.text, style, at.right().saturating_sub(left));
        }
    }
    if large {
        NUMERAL_ROWS
    } else {
        2
    }
}

/// Draws the overview in the area of `pen`, whose left margin is its own,
/// and returns the rows it took and the rows of each area. Without `areas`
/// it stops after the day.
pub(crate) fn draw(
    pen: &mut Pen<'_>,
    data: &Overview<'_>,
    screen: Rect,
    chosen: Option<usize>,
    areas: bool,
    look: Look<'_>,
) -> (u16, Vec<Rect>) {
    let area = pen.area;
    let mut y = area.y;
    if let Some(said) = data.said() {
        y += answer(pen, area, said, screen) + 1;
    }
    let day = data.areas.iter().find_map(|area| match &*area.figure {
        Figure::Day {
            now, slots, spans, ..
        } => Some((*now, slots.clone(), spans.clone())),
        _ => None,
    });
    if let Some((now, slots, spans)) = day.filter(|_| screen.height >= 20) {
        // Its quarters are whole cells, so that the hours stand under them.
        let w = area.width.min(85).saturating_sub(1) / 4 * 4;
        figures::strip(pen, (area.x, y, w), now, &slots, &spans, look);
        y += 4;
    }
    if !areas {
        return (y - area.y, Vec::new());
    }
    let mut hits = vec![Rect::default(); data.areas.len()];
    let w = area.width.saturating_sub(20);
    let room = area.bottom().saturating_sub(y);
    let sizes = |wide: bool| -> Vec<(u16, u16)> {
        let size = |area: &Area<'_>| figures::row_size(&area.figure, wide, w);
        data.areas.iter().map(size).collect()
    };
    let total = |wide: bool, gap: u16| sizes(wide).iter().map(|(rows, _)| rows + gap).sum::<u16>();
    let (wide, gap) = match (look.wide, room + 1) {
        (true, room) if total(true, 1) <= room => (true, 1),
        (_, room) if total(false, 1) <= room => (false, 1),
        _ => (false, 0),
    };
    // Where there is no room for all, those around the chosen one.
    let shown = usize::from(room / (1 + gap));
    let skip = if wide {
        0
    } else {
        (chosen.unwrap_or(0) + 1).saturating_sub(shown)
    };
    let all = data.areas.iter().zip(sizes(wide)).enumerate().skip(skip);
    for (nth, (one, (rows, name))) in all {
        if y + rows > area.bottom() {
            break;
        }
        let row = Rect::new(area.x.saturating_sub(1), y, area.width + 1, rows);
        hits[nth] = row;
        let named = y + name;
        if chosen == Some(nth) {
            pen.ground(area.x, named, 19, pen.theme.chosen());
            // The margin of the page is the mark's.
            if let Some(cell) = pen.buf.cell_mut((row.x, named)) {
                cell.set_char('▌').set_style(pen.theme.now());
            }
        }
        let key = ((nth + 1) % 10).to_string();
        pen.text(area.x, named, &key, pen.theme.key(), 1);
        pen.strong(area.x + 2, named, &one.name, 14);
        let sign = figures::sign(&one.figure);
        if let Some(mark) = sign.mark() {
            pen.set(area.x + 17, named, mark, sign.style(pen.theme));
        }
        let at = (area.x + 20, y, w);
        figures::row(pen, &one.figure, one.answer, at, wide, look);
        y += rows + gap;
    }
    (y - area.y, hits)
}

/// The line that says one may search.
pub(super) fn search_line(pen: &mut Pen<'_>, x: u16, y: u16, look: Look<'_>) {
    let hint = look.texts.t("tui.search.hint");
    pen.text(x, y, "/", pen.theme.key(), 1);
    pen.text(x + 2, y, &hint, pen.theme.role(Role::Muted), u16::MAX);
}

/// The keys that act here, five at most.
pub(super) fn keys(pen: &mut Pen<'_>, x: u16, y: u16, keys: &[(&str, &str)], look: Look<'_>) {
    let mut x = x;
    for (key, text) in keys.iter().take(5) {
        let text = look.texts.t(text);
        let long = width(key) + 1 + width(&text);
        if usize::from(x) + long > usize::from(pen.area.right()) {
            break;
        }
        x = pen.text(x, y, key, pen.theme.key(), 12) + 1;
        x = pen.text(x, y, &text, pen.theme.key_description(), 24) + 3;
    }
}
