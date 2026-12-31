//! What opens over a screen: the keys, the search, the actions, the themes,
//! a question and what to do about a failure.

use super::ALL_KEYS;
use crate::render::{LineAction, Role};
use crate::text::{truncate, width};
use crate::tui::app::{App, Found};
use crate::tui::theme::Theme;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Wrap};
use ratatui::Frame;

/// Draws whatever is open over the screen.
pub(super) fn draw(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    if app.failure {
        draw_failure(frame, app, theme, area);
    }
    if app.help {
        draw_help(frame, app, theme, area);
    }
    if app.search.is_some() {
        draw_search(frame, app, theme, area);
    }
    if app.acting.is_some() {
        draw_actions(frame, app, theme, area);
    }
    if app.choosing_theme.is_some() {
        draw_themes(frame, app, theme, area);
    }
    if app.dialog.is_some() || app.asking.is_some() {
        draw_dialog(frame, app, theme, area);
    }
}

/// A frame of the interface: round corners, square on a text console.
fn bordered(theme: &Theme) -> Block<'static> {
    Block::bordered().border_type(if theme.console() {
        BorderType::Plain
    } else {
        BorderType::Rounded
    })
}

/// A short list in the middle, its chosen row marked, with a line over it.
/// `right` is what stands at the end of a row.
fn draw_menu(
    frame: &mut Frame,
    theme: &Theme,
    area: Rect,
    title: &str,
    head: Option<Line<'static>>,
    (rows, at): (&[(String, String)], usize),
) {
    let room = area.height.saturating_sub(6).min(16);
    let shown = u16::try_from(rows.len()).unwrap_or(u16::MAX).clamp(1, room);
    let over = if head.is_some() { 2 } else { 0 };
    let rect = centered(area, 56, shown + over + 2);
    frame.render_widget(Clear, rect);
    frame.buffer_mut().set_style(rect, theme.base());
    let mut block = bordered(theme).border_style(theme.border(true));
    if !title.is_empty() {
        block = block.title(Span::styled(format!(" {title} "), theme.title()));
    }
    let mut inner = block.inner(rect);
    frame.render_widget(block, rect);
    if let Some(head) = head {
        frame.render_widget(Paragraph::new(head), Rect { height: 1, ..inner });
        inner.y += 2;
        inner.height = inner.height.saturating_sub(2);
    }
    let visible = usize::from(inner.height);
    let offset = (at + 1).saturating_sub(visible);
    let wide = usize::from(inner.width);
    let lines: Vec<Line> = rows
        .iter()
        .enumerate()
        .skip(offset)
        .take(visible)
        .map(|(nth, (name, right))| {
            let room = wide.saturating_sub(width(right) + 4);
            let name = truncate(name, room);
            let gap = " ".repeat(room.saturating_sub(width(&name)) + 1);
            let mark = if nth == at { "▌ " } else { "  " };
            let line = Line::from(vec![
                Span::styled(mark, theme.now()),
                Span::styled(name, theme.role(Role::Strong)),
                Span::styled(format!("{gap}{right} "), theme.role(Role::Muted)),
            ]);
            if nth == at {
                line.style(theme.chosen())
            } else {
                line
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

/// The groups of the home, and what holds the text once some is typed.
fn draw_search(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    let Some(search) = &app.search else { return };
    let areas = app.areas();
    let numbered = if areas.is_empty() {
        app.ordered()
    } else {
        &areas
    };
    let key = |tab: usize| {
        let nth = numbered.iter().take(10).position(|one| *one == tab)?;
        Some(((nth + 1) % 10).to_string())
    };
    let rows: Vec<(String, String)> = app
        .found()
        .into_iter()
        .map(|found| match found {
            Found::Tab(tab) => {
                // Beside its number, its group of the menu once it is known.
                let key = key(tab).unwrap_or_default();
                let beside = match app.group_of(tab) {
                    Some(group) if key.is_empty() => group.to_string(),
                    Some(group) => format!("{group}  {key}"),
                    None => key,
                };
                (app.tab_name(tab), beside)
            }
            Found::Thing { name, tab, .. } => (name, app.tab_name(tab)),
            Found::Act { label, action } => {
                let mark = if matches!(action, LineAction::Restart { .. }) {
                    "↻"
                } else {
                    "▶"
                };
                (label, mark.to_string())
            }
        })
        .collect();
    let typed = if search.text.is_empty() {
        Span::styled(app.texts.t("tui.search.hint"), theme.role(Role::Muted))
    } else {
        Span::styled(search.text.clone(), theme.role(Role::Strong))
    };
    let mut head = vec![Span::styled(" / ", theme.key())];
    if search.text.is_empty() {
        head.extend([Span::styled("▏", theme.now()), typed]);
    } else {
        head.extend([typed, Span::styled("▏", theme.now())]);
    }
    let none = app
        .texts
        .fill("tui.search.none", &[("text", search.text.trim())]);
    let rows = if rows.is_empty() {
        vec![(none, String::new())]
    } else {
        rows
    };
    draw_menu(
        frame,
        theme,
        area,
        "",
        Some(Line::from(head)),
        (&rows, search.at),
    );
}

/// What the open screen may do.
fn draw_actions(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    let rows: Vec<(String, String)> = app
        .actions()
        .into_iter()
        .map(|(label, _)| (label, String::new()))
        .collect();
    let title = app.texts.t("tui.actions.title");
    let at = app.acting.unwrap_or(0);
    draw_menu(frame, theme, area, &title, None, (&rows, at));
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

fn draw_help(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    let rows = u16::try_from(ALL_KEYS.len()).unwrap_or(u16::MAX);
    let rect = centered(area, 56, rows + 5);
    frame.render_widget(Clear, rect);
    frame.buffer_mut().set_style(rect, theme.base());
    let block = bordered(theme)
        .title(Span::styled(
            format!(" {} ", app.texts.t("tui.help.title")),
            theme.title(),
        ))
        .border_style(theme.border(true));
    let mut lines: Vec<Line> = ALL_KEYS
        .iter()
        .map(|(key, text)| {
            Line::from(vec![
                Span::styled(format!(" {key:<16}"), theme.key()),
                Span::styled(app.texts.t(text), theme.key_description()),
            ])
        })
        .collect();
    // Which server this is, and who it says we are.
    lines.push(Line::default());
    let server = app.server.trim_end_matches('/').to_string();
    let who = app.who.clone().unwrap_or_default();
    for (key, value) in [("tui.help.server", server), ("tui.help.account", who)] {
        lines.push(Line::from(vec![
            Span::styled(
                format!(" {:<16}", app.texts.t(key)),
                theme.role(Role::Muted),
            ),
            Span::styled(value, theme.role(Role::Plain)),
        ]));
    }
    frame.render_widget(Paragraph::new(lines).block(block), rect);
}

/// What failed: what to do, the code and the cause.
fn draw_failure(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    let Some(told) = app.page().and_then(|page| page.error.as_ref()) else {
        return;
    };
    let plain = |text: &str| Line::styled(text.to_string(), theme.role(Role::Plain));
    let muted = |text: String| Line::styled(text, theme.role(Role::Muted));
    let mut text = vec![Line::styled(told.line.clone(), theme.role(Role::Strong))];
    text.extend(told.said.iter().chain(&told.todo).map(|said| plain(said)));
    text.push(Line::default());
    if let Some(code) = &told.code {
        text.push(muted(format!("{} {code}", app.texts.t("failure.code"))));
    }
    let cause = [("cause", told.cause.as_str())];
    text.push(muted(app.texts.fill("cli.failure.cause", &cause)));
    if told.reportable {
        text.push(Line::default());
        text.push(plain(&app.texts.t("tui.failure.kept")));
    }
    text.push(Line::default());
    text.push(Line::styled(app.texts.t("tui.failure.keys"), theme.key()));
    let rect = centered(area, 72, 16);
    frame.render_widget(Clear, rect);
    frame.buffer_mut().set_style(rect, theme.base());
    let block = bordered(theme).border_style(theme.role(Role::Bad));
    frame.render_widget(
        Paragraph::new(text).block(block).wrap(Wrap { trim: true }),
        rect,
    );
}

/// The list of themes, on the right so the interface shows behind it in the
/// theme under the cursor.
fn draw_themes(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    let width = 30.min(area.width);
    let rows = u16::try_from(app.themes.len()).unwrap_or(u16::MAX);
    let height = rows.saturating_add(3).min(area.height.saturating_sub(4));
    let rect = Rect::new(area.right() - width, area.y + 2, width, height);
    frame.render_widget(Clear, rect);
    frame.buffer_mut().set_style(rect, theme.base());
    let block = bordered(theme)
        .title(Span::styled(
            format!(" {} ", app.texts.t("tui.themes.title")),
            theme.title(),
        ))
        .border_style(theme.border(true));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    let [list, keys] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    let visible = usize::from(list.height);
    let offset = (app.theme + 1).saturating_sub(visible);
    let lines: Vec<Line> = app
        .themes
        .iter()
        .enumerate()
        .skip(offset)
        .take(visible)
        .map(|(index, entry)| {
            let name = truncate(&entry.name, usize::from(list.width).saturating_sub(3));
            if index == app.theme {
                Line::styled(format!("▸ {name}"), theme.selected())
            } else {
                Line::styled(format!("  {name}"), theme.role(Role::Plain))
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), list);
    frame.render_widget(
        Paragraph::new(Line::styled(
            truncate(&app.texts.t("tui.themes.keys"), usize::from(keys.width)),
            theme.role(Role::Muted),
        )),
        keys,
    );
}

fn draw_dialog(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    let question = match (&app.dialog, &app.asking) {
        (Some(dialog), _) => app
            .texts
            .fill("tui.confirm.question", &[("target", &dialog.target())]),
        (None, Some(call)) => call.confirm.clone().unwrap_or_else(|| call.label.clone()),
        (None, None) => return,
    };
    let rect = centered(area, 56, 7);
    frame.render_widget(Clear, rect);
    frame.buffer_mut().set_style(rect, theme.base());
    let block = bordered(theme)
        .title(Span::styled(
            format!(" ▲ {} ", app.texts.t("tui.confirm.title")),
            theme.role(Role::Warn),
        ))
        .border_style(theme.role(Role::Warn));
    let text = vec![
        Line::styled(question, theme.role(Role::Strong)),
        Line::default(),
        Line::styled(app.texts.t("tui.confirm.keys"), theme.key()),
    ];
    frame.render_widget(
        Paragraph::new(text).block(block).wrap(Wrap { trim: true }),
        rect,
    );
}
