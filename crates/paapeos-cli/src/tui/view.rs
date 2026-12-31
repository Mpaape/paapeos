//! Draws the [`App`] on a ratatui frame: one figure a screen, the list one
//! key behind it. See `docs/explanation/tui-design.md`.

mod overlays;
pub(crate) mod overview;

use super::app::{App, Focus, Page};
use super::figures::cells::{Pen, Sign};
use super::figures::{self, lasted, Look};
use super::theme::Theme;
use crate::render::{Line as TextLine, Role};
use crate::text::{clean, truncate};
use overview::{Area, Overview, WIDE_WIDTH};
use paapeos_core::presentation::figure::{Figure, Part};
use paapeos_core::presentation::format;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

/// The smallest terminal the interface draws in.
pub const MIN_WIDTH: u16 = 60;
/// The smallest terminal height the interface draws in.
pub const MIN_HEIGHT: u16 = 15;
/// The columns of the left pane, where there are two.
const PANE: u16 = 66;
/// The columns the picture of the overview takes.
const PICTURE: u16 = 42;
/// After how long without a reading the bar says how old the last one is.
const OLD_SECONDS: u64 = 45;

/// The keys of the foot on the overview.
const OVERVIEW_KEYS: &[(&str, &str)] = &[
    ("0-9", "tui.key.areas"),
    ("/", "tui.key.search"),
    ("x", "tui.key.actions"),
    ("?", "tui.key.keys"),
];
/// The keys of the foot in a figure.
const FIGURE_KEYS: &[(&str, &str)] = &[
    ("↑↓", "tui.key.choose"),
    ("enter", "tui.key.open_it"),
    ("tab", "tui.key.list"),
    ("x", "tui.key.actions"),
    ("esc", "tui.key.up"),
];
/// The same in a figure that has nothing to choose.
const STILL_KEYS: &[(&str, &str)] = &[
    ("tab", "tui.key.list"),
    ("/", "tui.key.search"),
    ("x", "tui.key.actions"),
    ("esc", "tui.key.up"),
];
/// The keys of the foot in the list behind a figure.
const LIST_KEYS: &[(&str, &str)] = &[
    ("↑↓", "tui.key.choose"),
    ("enter", "tui.key.open_it"),
    ("tab", "tui.key.figure"),
    ("x", "tui.key.actions"),
    ("esc", "tui.key.up"),
];
/// The keys of the foot in a list that is the whole screen.
const ONLY_LIST_KEYS: &[(&str, &str)] = &[
    ("↑↓", "tui.key.choose"),
    ("enter", "tui.key.open_it"),
    ("/", "tui.key.search"),
    ("x", "tui.key.actions"),
    ("esc", "tui.key.up"),
];

/// Every key, for the help.
pub const ALL_KEYS: &[(&str, &str)] = &[
    ("0 to 9", "tui.key.areas"),
    ("1 to 4", "tui.key.places"),
    ("↑ ↓  j k", "tui.key.choose"),
    ("enter", "tui.key.open"),
    ("tab  ← →  h l", "tui.key.pane"),
    ("[ ]", "tui.key.next"),
    ("esc  backspace", "tui.key.up"),
    ("/", "tui.key.search"),
    ("f", "tui.key.filter"),
    ("x", "tui.key.actions"),
    ("pgup pgdn  g G", "tui.key.scroll"),
    ("r", "tui.key.refresh"),
    ("R", "tui.key.refresh_all"),
    ("y", "tui.key.copy"),
    ("t", "tui.key.theme"),
    ("?", "tui.key.help"),
    ("q  ctrl-c", "tui.key.quit"),
];

fn spans(line: &TextLine, theme: &Theme) -> Vec<Span<'static>> {
    line.spans
        .iter()
        .map(|span| Span::styled(span.text.clone(), theme.role(span.role)))
        .collect()
}

/// Draws everything.
pub fn draw(frame: &mut Frame, app: &mut App, theme: &Theme) {
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let text = app.texts.fill(
            "tui.too_small",
            &[
                ("need", &format!("{MIN_WIDTH}×{MIN_HEIGHT}")),
                ("have", &format!("{}×{}", area.width, area.height)),
            ],
        );
        let paragraph = Paragraph::new(text)
            .style(theme.role(Role::Warn))
            .wrap(Wrap { trim: true });
        frame.render_widget(paragraph, area);
        return;
    }
    frame.buffer_mut().set_style(area, theme.base());
    app.hits.areas.clear();
    app.hits.things.clear();
    app.hits.panel = Rect::default();
    bar(frame, app, theme, area);
    let texts = app.texts.clone();
    let zone = app.zone.clone();
    let look = Look {
        texts: &texts,
        zone: &zone,
        now: app.now,
        wide: area.width >= WIDE_WIDTH,
        chosen: app.chosen_thing(),
    };
    if app.on_overview() {
        draw_overview(frame, app, theme, area, look);
    } else {
        draw_screen(frame, app, theme, area, look);
    }
    let notice = app
        .status
        .as_ref()
        .map(|(text, role)| (text.as_str(), *role))
        .or_else(|| app.outdated.as_deref().map(|text| (text, Role::Warn)));
    if let Some((text, role)) = notice {
        let row = Rect::new(2, area.bottom() - 2, area.width - 3, 1);
        let line = Line::styled(truncate(text, usize::from(row.width)), theme.role(role));
        frame.buffer_mut().set_style(row, theme.base());
        frame.render_widget(ratatui::widgets::Clear, row);
        frame.buffer_mut().set_style(row, theme.base());
        frame.render_widget(Paragraph::new(line), row);
    }
    let keys = match (
        app.on_overview() && app.focus == Focus::Figure,
        app.listing(),
    ) {
        (true, _) => OVERVIEW_KEYS,
        (_, false) if app.chosen_thing().is_some() => FIGURE_KEYS,
        (_, false) => STILL_KEYS,
        _ if app.page().is_some_and(|page| page.figure.is_some()) => LIST_KEYS,
        _ => ONLY_LIST_KEYS,
    };
    let mut pen = Pen {
        buf: frame.buffer_mut(),
        theme,
        area,
    };
    overview::keys(&mut pen, 2, area.bottom() - 1, keys, look);
    overlays::draw(frame, app, theme, area);
}

/// What the overview draws, from what was read.
pub(crate) fn read_overview(app: &App) -> Overview<'_> {
    let areas = app.areas().into_iter().filter_map(|index| {
        let page = app.pages.get(&app.tabs[index].view())?;
        Some(Area {
            name: app.tab_name(index),
            figure: page.drawn()?,
            answer: page.answer.as_ref(),
        })
    });
    let overview = super::app::View::Module(paapeos_core::model::Module::Overview);
    Overview {
        areas: areas.collect(),
        answer: app
            .pages
            .get(&overview)
            .and_then(|page| page.answer.as_ref()),
    }
}

/// How each area of the overview is, for the arcs of its picture.
#[must_use]
pub fn area_signs(app: &App) -> Vec<Sign> {
    let data = read_overview(app);
    data.areas
        .iter()
        .map(|area| figures::sign(&area.figure))
        .collect()
}

/// The bar: the system, the screen, how many areas ask for something, and
/// the hour. In order it says nothing.
fn bar(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    let mut pen = Pen {
        buf: frame.buffer_mut(),
        theme,
        area,
    };
    pen.ground(0, 0, area.width, theme.bar());
    pen.text(1, 0, " paapeOS ", theme.brand(), 9);
    let title = app
        .page()
        .map(|page| page.title.clone())
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| app.tab_name(app.selected));
    let mut x = pen.strong(12, 0, &title, area.width.saturating_sub(36));
    let page = app.page();
    let alone = page.filter(|page| page.figure.is_none());
    if let Some(sign) = alone.and_then(|page| Some(page.answer.as_ref()?.sign)) {
        if let Some(mark) = sign.mark() {
            pen.set(x + 1, 0, mark, sign.style(theme));
            x += 2;
        }
    }
    let muted = theme.role(Role::Muted);
    let room = area.width.saturating_sub(24 + x);
    match page.and_then(|page| page.loaded_at) {
        None if app.loading.contains(&app.view()) => {
            pen.text(x + 2, 0, &app.texts.t("tui.loading"), muted, room);
        }
        Some(at) if at.elapsed().as_secs() >= OLD_SECONDS => {
            let seconds = at.elapsed().as_secs().to_string();
            let text = app.texts.fill("tui.updated", &[("seconds", &seconds)]);
            pen.text(x + 2, 0, &text, muted, room);
        }
        _ => {}
    }
    let (stopped, attention) = read_overview(app).counts();
    for (from, sign, count) in [
        (22, Sign::Stopped, stopped),
        (16, Sign::Attention, attention),
    ] {
        if let Some(mark) = sign.mark().filter(|_| count > 0) {
            let x = area.width - from;
            pen.set(x, 0, mark, sign.style(theme));
            pen.text(x + 2, 0, &count.to_string(), theme.role(Role::Plain), 3);
        }
    }
    let look = Look {
        texts: &app.texts,
        zone: &app.zone,
        now: app.now,
        wide: false,
        chosen: None,
    };
    pen.strong(area.width - 7, 0, &look.time(app.now), 5);
}

/// Where the picture of the overview goes, when this terminal takes one.
#[must_use]
pub fn picture_place(app: &App, area: Rect) -> Option<Rect> {
    let room = area.width >= WIDE_WIDTH && area.height >= 24;
    (app.pictures && room && app.on_overview()).then(|| Rect::new(0, 1, PICTURE, area.height - 3))
}

fn draw_overview(frame: &mut Frame, app: &mut App, theme: &Theme, area: Rect, look: Look<'_>) {
    let x = picture_place(app, area).map_or(2, |picture| picture.right() + 4);
    let listing = app.listing();
    let search = area.bottom() - if area.height >= 30 { 3 } else { 2 };
    let inside = Rect::new(x, 2, area.width - x - 1, search.saturating_sub(2));
    let mut pen = Pen {
        buf: frame.buffer_mut(),
        theme,
        area: inside,
    };
    let data = read_overview(app);
    let chosen = app.area.filter(|_| !listing);
    let (rows, hits) = overview::draw(&mut pen, &data, area, chosen, !listing, look);
    pen.area = area;
    if app.status.is_none() || area.height >= 30 {
        overview::search_line(&mut pen, x, search, look);
    }
    app.hits.areas = hits;
    if listing {
        let y = inside.y + rows;
        let list = Rect::new(x - 2, y, area.width - x + 1, search.saturating_sub(y + 1));
        draw_list(frame, app, theme, list);
    }
}

/// A screen: its answer, its figure and, beside it or in its place, the
/// chosen thing or the list.
fn draw_screen(frame: &mut Frame, app: &mut App, theme: &Theme, area: Rect, look: Look<'_>) {
    let mut pen = Pen {
        buf: frame.buffer_mut(),
        theme,
        area,
    };
    let mut y = 2;
    if let Some(answer) = app.page().and_then(|page| page.answer.as_ref()) {
        let at = Rect::new(2, y, area.width - 3, 4);
        y += overview::answer(&mut pen, at, answer, area) + 1;
    }
    let foot = area.bottom() - 2;
    let listing = app.listing();
    let figure = app.page().and_then(Page::drawn).map(|f| f.into_owned());
    let whole = Rect::new(0, y, area.width, foot.saturating_sub(y));
    let Some(figure) = figure else {
        draw_list(frame, app, theme, whole);
        return;
    };
    if !look.wide && listing {
        draw_list(frame, app, theme, whole);
        return;
    }
    let columns = if look.wide { PANE - 1 } else { area.width - 2 };
    pen.area = Rect::new(1, y, columns, whole.height);
    let look = Look {
        chosen: look.chosen.filter(|_| !listing),
        ..look
    };
    let (rows, things) = figures::paint(&mut pen, &figure, look);
    app.hits.things = things;
    if look.wide {
        let top = y.saturating_sub(1).max(2);
        let room = Rect::new(
            PANE + 2,
            top,
            area.width - PANE - 4,
            foot.saturating_sub(top),
        );
        if listing || !draw_beside(frame, app, theme, room, look) {
            let keys = app.texts.t("tui.key.list");
            let mut pen = Pen {
                buf: frame.buffer_mut(),
                theme,
                area,
            };
            let inner = pen.frame(room, &keys, "", "");
            let list = Rect::new(room.x + 1, inner.y, room.width - 2, inner.height);
            draw_list(frame, app, theme, list);
        }
    } else {
        // Two rows more than the figure: a line, then the chosen thing.
        let line = y + rows;
        if line + 1 < foot {
            beside_line(&mut pen, app, line, look);
        }
    }
}

/// The name and the number a frame has: of the measure when the screen of
/// the thing is about one.
fn beside_title(name: &str, page: &Page) -> (String, String) {
    match &page.figure {
        Some(Figure::Load {
            measure,
            unit,
            percent,
            ..
        }) => {
            let number = percent.map(|percent| {
                let unit = if unit.is_empty() { "%" } else { unit };
                format!("{percent:.0} {}", clean(unit))
            });
            let title = format!("{name} · {}", clean(measure).to_lowercase());
            (title, number.unwrap_or_default())
        }
        _ => {
            let answer = page.answer.as_ref();
            let value = answer.map(|answer| answer.value.clone());
            (name.to_string(), value.unwrap_or_default())
        }
    }
}

/// The chosen thing in a frame: its figure, or its list when it has none.
/// `false` when nothing was read of it.
fn draw_beside(frame: &mut Frame, app: &App, theme: &Theme, room: Rect, look: Look<'_>) -> bool {
    let Some((name, page)) = app.beside() else {
        return false;
    };
    let area = frame.area();
    let mut pen = Pen {
        buf: frame.buffer_mut(),
        theme,
        area: Rect::new(
            room.x + 1,
            room.y + 2,
            room.width - 3,
            room.height.saturating_sub(4),
        ),
    };
    let rows = match page.drawn() {
        Some(figure) => {
            let look = Look {
                chosen: None,
                wide: false,
                ..look
            };
            figures::paint(&mut pen, &figure, look).0
        }
        None => {
            let shown = usize::from(pen.area.height);
            for (y, line) in (pen.area.y..).zip(page.lines.iter().take(shown)) {
                let mut x = pen.area.x + 1;
                for span in &line.spans {
                    let style = theme.role(span.role);
                    x = pen.text(x, y, &span.text, style, u16::MAX);
                }
            }
            u16::try_from(page.lines.len()).unwrap_or(u16::MAX)
        }
    };
    pen.area = area;
    let height = rows.saturating_add(4).min(room.height);
    let (title, number) = beside_title(&name, page);
    // The first thing one may do about it, on the edge it stands in.
    let acts = page.lines.iter().any(|line| line.action.is_some());
    let keys = app
        .actions()
        .first()
        .filter(|_| acts)
        .map(|(label, _)| format!("x {}", label.trim_start_matches(['▶', '↻', ' '])))
        .unwrap_or_default();
    pen.frame(Rect { height, ..room }, &title, &number, &keys);
    true
}

/// The chosen thing in one line, under a figure that has the screen alone.
fn beside_line(pen: &mut Pen<'_>, app: &App, y: u16, look: Look<'_>) {
    let Some((name, page)) = app.beside() else {
        return;
    };
    let Some(Figure::Load {
        limit,
        percent,
        parts,
        history: Some(history),
        ..
    }) = &page.figure
    else {
        return;
    };
    let right = pen.area.right() - 1;
    for x in 2..right {
        pen.set(x, y, '─', pen.theme.track());
    }
    let (title, _) = beside_title(&name, page);
    let span = u64::from(history.every) * history.points.len() as u64;
    let values = [("what", title.as_str()), ("span", &span_text(span))];
    let title = look.texts.fill("tui.figure.over", &values);
    let end = pen.strong(2, y + 1, &title, 30);
    let over = percent.zip(*limit).is_some_and(|(at, limit)| at >= limit);
    let style = if over {
        pen.theme.role(Role::Warn)
    } else {
        pen.theme.measure(0.5)
    };
    let points = figures::cells::resample(&history.points, 24);
    let left = end.max(26) + 2;
    pen.spark(left, y + 1, &points, (30.0, 100.0), style);
    let worst = parts.iter().max_by(|a: &&Part, b: &&Part| {
        let key = |part: &Part| (Sign::of(part.state), part.share);
        key(a)
            .partial_cmp(&key(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if let Some(part) = worst {
        let sign = Sign::of(part.state);
        let value = part
            .value
            .as_deref()
            .map_or_else(|| format::percent(part.share * 100.0), clean);
        let mark = sign
            .mark()
            .map(|mark| format!(" {mark}"))
            .unwrap_or_default();
        let text = format!("{} {value}{mark}", clean(&part.name));
        pen.text(left + 26, y + 1, &text, sign.style(pen.theme), 40);
    }
}

/// How long a history is: `24 h`, `30 d`.
fn span_text(seconds: u64) -> String {
    match seconds / 3600 {
        0 => lasted(seconds),
        hours @ 1..=48 => format!("{hours} h"),
        hours => format!("{} d", hours / 24),
    }
}

/// The list: the blocks of the screen, as the command line prints them.
fn draw_list(frame: &mut Frame, app: &mut App, theme: &Theme, area: Rect) {
    let mut inner = area;
    if app.editing_filter || !app.filter.is_empty() {
        let cursor = if app.editing_filter { "▏" } else { "" };
        let line = Line::from(vec![
            Span::styled(
                format!("  {}: ", app.texts.t("tui.filter")),
                theme.role(Role::Accent),
            ),
            Span::styled(format!("{}{cursor}", app.filter), theme.role(Role::Strong)),
        ]);
        frame.render_widget(Paragraph::new(line), Rect { height: 1, ..inner });
        inner.y += 1;
        inner.height = inner.height.saturating_sub(1);
    }
    app.hits.panel = inner;
    // Two columns are the highlight's mark.
    app.fit(usize::from(inner.width).saturating_sub(2));

    let height = usize::from(inner.height);
    let visible: Vec<TextLine> = app.visible().into_iter().cloned().collect();
    if visible.is_empty() {
        let text = match app.page() {
            None => app.texts.t("tui.loading"),
            Some(page) => match &page.error {
                Some(told) => told.line.clone(),
                // The answer said it all.
                None if page.answer.is_some() || page.figure.is_some() => String::new(),
                None => app.texts.t("cli.empty"),
            },
        };
        frame.render_widget(
            Paragraph::new(Line::styled(format!("  {text}"), theme.role(Role::Muted))),
            inner,
        );
        return;
    }
    app.cursor = app.cursor.min(visible.len() - 1);
    if app.cursor < app.offset {
        app.offset = app.cursor;
    } else if height > 0 && app.cursor >= app.offset + height {
        app.offset = app.cursor + 1 - height;
    }
    // Nothing is left above while there is room for it.
    app.offset = app.offset.min(visible.len().saturating_sub(height));
    let listing = app.listing();
    let lines: Vec<Line> = visible
        .iter()
        .enumerate()
        .skip(app.offset)
        .take(height)
        .map(|(index, line)| {
            let current = index == app.cursor && listing;
            let marker = if current { "▸ " } else { "  " };
            let mut parts = vec![Span::styled(marker, theme.role(Role::Accent))];
            parts.extend(spans(line, theme));
            let line = Line::from(parts);
            if current {
                line.style(theme.selected())
            } else {
                line
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
mod tests;
