//! Draws the [`App`] on a ratatui frame. See `docs/explanation/tui-design.md`.

use super::app::{App, Focus};
use super::theme::Theme;
use crate::render::{Line as TextLine, Role};
use crate::text::{truncate, width};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};
use ratatui::Frame;

/// The smallest terminal the interface draws in.
pub const MIN_WIDTH: u16 = 60;
/// The smallest terminal height the interface draws in.
pub const MIN_HEIGHT: u16 = 15;
/// From this width on, modules are a sidebar; below it, tabs.
pub const WIDE_WIDTH: u16 = 96;
/// The width of the sidebar.
pub(crate) const SIDEBAR_WIDTH: u16 = 24;

/// The keys of the footer, as (key, text key).
pub const FOOTER_KEYS: &[(&str, &str)] = &[
    ("q", "tui.key.quit"),
    ("↑↓", "tui.key.move"),
    ("tab", "tui.key.module"),
    ("enter", "tui.key.open"),
    ("/", "tui.key.filter"),
    ("?", "tui.key.help"),
    ("t", "tui.key.theme"),
    ("r", "tui.key.refresh"),
    ("y", "tui.key.copy"),
];

/// Every key, for the help.
pub const ALL_KEYS: &[(&str, &str)] = &[
    ("q  esc  ctrl-c", "tui.key.quit"),
    ("↑ ↓  j k", "tui.key.move"),
    ("← →  h l", "tui.key.focus"),
    ("tab  shift-tab", "tui.key.module"),
    ("enter", "tui.key.open"),
    ("esc  backspace", "tui.key.back"),
    ("1 2 3 4", "tui.key.places"),
    ("pgup pgdn  g G", "tui.key.scroll"),
    ("r", "tui.key.refresh"),
    ("R", "tui.key.refresh_all"),
    ("/", "tui.key.filter"),
    ("y", "tui.key.copy"),
    ("t", "tui.key.theme"),
    ("?", "tui.key.help"),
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
    let [header, body, status, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    frame.buffer_mut().set_style(area, theme.base());
    draw_header(frame, app, theme, header);
    let panel = if area.width >= WIDE_WIDTH {
        let [side, panel] =
            Layout::horizontal([Constraint::Length(SIDEBAR_WIDTH), Constraint::Min(10)])
                .areas(body);
        draw_sidebar(frame, app, theme, side);
        app.hits.tabs.clear();
        panel
    } else {
        let [tabs, panel] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(2)]).areas(body);
        draw_tabs(frame, app, theme, tabs);
        app.hits.sidebar = None;
        panel
    };
    draw_panel(frame, app, theme, panel);
    if let Some((text, role)) = &app.status {
        let line = Line::styled(truncate(text, usize::from(status.width)), theme.role(*role));
        frame.render_widget(Paragraph::new(line), status);
    }
    draw_footer(frame, app, theme, footer);
    if app.failure {
        draw_failure(frame, app, theme, area);
    }
    if app.help {
        draw_help(frame, app, theme, area);
    }
    if app.choosing_theme.is_some() {
        draw_themes(frame, app, theme, area);
    }
    if app.dialog.is_some() || app.asking.is_some() {
        draw_dialog(frame, app, theme, area);
    }
}

fn draw_header(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    let mut parts = vec![
        Span::styled(" paapeOS ", theme.title()),
        Span::styled(
            format!("▸ {}", app.server.trim_end_matches('/')),
            theme.role(Role::Muted),
        ),
    ];
    if let Some(who) = &app.who {
        parts.push(Span::styled("  │  ", theme.role(Role::Muted)));
        parts.push(Span::styled(who.clone(), theme.role(Role::Plain)));
    }
    let updated = if app.loading.contains(&app.view()) {
        app.texts.t("tui.loading")
    } else if let Some(at) = app.page().and_then(|page| page.loaded_at) {
        let seconds = at.elapsed().as_secs().to_string();
        app.texts.fill("tui.updated", &[("seconds", &seconds)])
    } else {
        String::new()
    };
    if !updated.is_empty() {
        parts.push(Span::styled("  │  ", theme.role(Role::Muted)));
        parts.push(Span::styled(updated, theme.role(Role::Muted)));
    }
    frame.render_widget(Paragraph::new(Line::from(parts)), area);
}

fn module_name(app: &App, index: usize) -> String {
    app.tab_name(index)
}

fn draw_sidebar(frame: &mut Frame, app: &mut App, theme: &Theme, area: Rect) {
    let focused = app.focus == Focus::Sidebar && app.dialog.is_none() && app.asking.is_none();
    let block = Block::bordered()
        .title(Span::styled(
            format!(" {} ", app.texts.t("nav.label")),
            theme.title(),
        ))
        .border_style(theme.border(focused));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    app.hits.sidebar = Some(inner);
    let lines: Vec<Line> = (0..app.tabs.len())
        .map(|index| {
            let name = module_name(app, index);
            let width = usize::from(inner.width);
            if index == app.selected {
                Line::styled(truncate(&format!("▸ {name}"), width), theme.selected())
            } else {
                Line::styled(
                    truncate(&format!("  {name}"), width),
                    theme.role(Role::Plain),
                )
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_tabs(frame: &mut Frame, app: &mut App, theme: &Theme, area: Rect) {
    app.hits.tabs.clear();
    let mut spans = Vec::new();
    let mut x = area.x;
    let end = area.x + area.width;
    for index in 0..app.tabs.len() {
        let name = module_name(app, index);
        let text = if index == app.selected {
            format!("[{name}]")
        } else {
            format!(" {name} ")
        };
        let w = u16::try_from(width(&text)).unwrap_or(u16::MAX);
        if x.saturating_add(w) > end {
            break;
        }
        app.hits.tabs.push((Rect::new(x, area.y, w, 1), index));
        let style = if index == app.selected {
            theme.selected()
        } else {
            theme.role(Role::Muted)
        };
        spans.push(Span::styled(text, style));
        x += w;
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_panel(frame: &mut Frame, app: &mut App, theme: &Theme, area: Rect) {
    let focused = app.focus == Focus::Panel && app.dialog.is_none() && app.asking.is_none();
    let title = app
        .page()
        .map(|page| page.title.clone())
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| module_name(app, app.selected));
    let block = Block::bordered()
        .title(Span::styled(format!(" {title} "), theme.title()))
        .border_style(theme.border(focused));
    let mut inner = block.inner(area);
    frame.render_widget(block, area);

    if app.editing_filter || !app.filter.is_empty() {
        let cursor = if app.editing_filter { "▏" } else { "" };
        let line = Line::from(vec![
            Span::styled(
                format!("/ {}: ", app.texts.t("tui.filter")),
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
                None => app.texts.t("cli.empty"),
            },
        };
        frame.render_widget(
            Paragraph::new(Line::styled(text, theme.role(Role::Muted))),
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
    let lines: Vec<Line> = visible
        .iter()
        .enumerate()
        .skip(app.offset)
        .take(height)
        .map(|(index, line)| {
            let current = index == app.cursor && app.focus == Focus::Panel;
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

fn draw_footer(frame: &mut Frame, app: &App, theme: &Theme, area: Rect) {
    let mut spans = Vec::new();
    let mut used = 0usize;
    let limit = usize::from(area.width);
    for (index, (key, text)) in FOOTER_KEYS.iter().enumerate() {
        let description = app.texts.t(text);
        let separator = if index == 0 { " " } else { " • " };
        let piece = width(separator) + width(key) + 1 + width(&description);
        if used + piece > limit {
            break;
        }
        used += piece;
        spans.push(Span::styled(separator, theme.role(Role::Muted)));
        spans.push(Span::styled((*key).to_string(), theme.key()));
        spans.push(Span::styled(
            format!(" {description}"),
            theme.key_description(),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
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
    let rect = centered(area, 48, rows + 2);
    frame.render_widget(Clear, rect);
    frame.buffer_mut().set_style(rect, theme.base());
    let block = Block::bordered()
        .title(Span::styled(
            format!(" {} ", app.texts.t("tui.help.title")),
            theme.title(),
        ))
        .border_style(theme.border(true));
    let lines: Vec<Line> = ALL_KEYS
        .iter()
        .map(|(key, text)| {
            Line::from(vec![
                Span::styled(format!(" {key:<16}"), theme.key()),
                Span::styled(app.texts.t(text), theme.key_description()),
            ])
        })
        .collect();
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
    let block = Block::bordered().border_style(theme.role(Role::Bad));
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
    let block = Block::bordered()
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
    let block = Block::bordered()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::{Dialog, Msg, Tab, View};
    use crate::Texts;
    use paapeos_core::model::{Health, Module, WorkloadKind, WorkloadRef};
    use paapeos_core::presentation::i18n::Lang;
    use paapeos_core::presentation::ui::{Block as UiBlock, Fact, Screen};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn app() -> App {
        let mut app = App::new(
            Texts::new(Lang::En),
            "https://lab.example".into(),
            Tab::Module(Module::Overview),
        );
        app.start();
        app.update(Msg::Screen(
            Module::Overview,
            Ok(Screen {
                module: Module::Overview,
                title: "Overview".into(),
                blocks: vec![UiBlock::Hero {
                    eyebrow: "Home lab".into(),
                    headline: "Everything is running".into(),
                    health: Health::Up,
                    facts: vec![Fact {
                        value: "3".into(),
                        label: "machines up".into(),
                    }],
                }],
            }),
        ));
        app
    }

    fn render(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| draw(frame, app, &Theme::new(false)))
            .unwrap();
        let buffer = terminal.backend().buffer().clone();
        let mut out = String::new();
        for y in 0..buffer.area.height {
            for x in 0..buffer.area.width {
                out.push_str(buffer[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn the_themes_preview_and_only_enter_keeps_one() {
        use crate::tui::app::Effect;
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let key = |code| Msg::Key(KeyEvent::new(code, KeyModifiers::NONE));
        let mut app = app();
        app.themes = crate::themes::all(std::path::Path::new("/nonexistent"));
        app.update(key(KeyCode::Char('t')));
        app.update(key(KeyCode::Down));
        let text = render(&mut app, 100, 24);
        assert!(
            text.contains("Themes") && text.contains("▸ anduril"),
            "{text}"
        );
        assert!(app.update(key(KeyCode::Esc)).is_empty());
        assert_eq!(app.theme, 0);
        app.update(key(KeyCode::Char('t')));
        app.update(key(KeyCode::Down));
        let effects = app.update(key(KeyCode::Enter));
        assert_eq!(effects, [Effect::SaveTheme("anduril-bluechip".into())]);
        assert_eq!((app.theme, app.choosing_theme), (1, None));
    }

    #[test]
    fn a_wide_terminal_has_a_sidebar_header_panel_and_footer() {
        let mut app = app();
        let screen = render(&mut app, 100, 20);
        let lines: Vec<&str> = screen.lines().collect();
        assert!(
            lines[0].starts_with(" paapeOS ▸ https://lab.example"),
            "{}",
            lines[0]
        );
        assert!(lines[0].contains("updated 0s ago"), "{}", lines[0]);
        assert!(screen.contains("▸ Overview"));
        assert!(screen.contains("Infrastructure"));
        assert!(screen.contains("● Everything is running"));
        assert!(screen.contains("3 machines up"));
        assert!(
            lines[19].starts_with(" q quit • ↑↓ move • tab module"),
            "{}",
            lines[19]
        );
        assert!(app.hits.sidebar.is_some());
    }

    #[test]
    fn what_failed_says_what_to_do_until_it_comes_back() {
        use paapeos_client::ClientError;
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let key = |code| Msg::Key(KeyEvent::new(code, KeyModifiers::NONE));
        let mut app = App::new(
            Texts::new(Lang::En),
            "https://lab.example".into(),
            Tab::Module(Module::Overview),
        );
        app.start();
        let away = || Err(ClientError::Unreachable("connection refused".into()));
        app.update(Msg::Screen(Module::Overview, away()));
        let screen = render(&mut app, 120, 24);
        let status = "✖ The server is not answering. · C-NET-000 · enter: what to do";
        assert!(screen.contains(status), "{screen}");
        assert!(!screen.contains("connection refused"), "{screen}");
        assert!(app.update(key(KeyCode::Enter)).is_empty());
        let screen = render(&mut app, 120, 24);
        for said in [
            "It may be turned off or restarting",
            "Code C-NET-000",
            "Cause: cannot reach the server: connection refused",
            "paapeos report",
            "r try again",
        ] {
            assert!(screen.contains(said), "{said} in {screen}");
        }
        assert_eq!(
            app.update(key(KeyCode::Char('r'))),
            [crate::tui::app::Effect::Load(View::Module(
                Module::Overview
            ))]
        );
        assert!(!app.failure);
        app.update(Msg::Screen(Module::Overview, away()));
        app.update(key(KeyCode::Enter));
        let screen = Screen {
            module: Module::Overview,
            title: "Overview".into(),
            blocks: Vec::new(),
        };
        app.update(Msg::Screen(Module::Overview, Ok(screen)));
        assert!(!app.failure && app.status.is_none(), "it came back");
    }

    #[test]
    fn a_narrow_terminal_has_tabs_instead() {
        let mut app = app();
        let screen = render(&mut app, 70, 20);
        let lines: Vec<&str> = screen.lines().collect();
        assert!(lines[1].starts_with("[Overview] Apps"), "{}", lines[1]);
        assert!(app.hits.sidebar.is_none());
        assert!(!app.hits.tabs.is_empty());
    }

    #[test]
    fn a_tiny_terminal_says_so() {
        let mut app = app();
        let screen = render(&mut app, 40, 10);
        assert!(screen.contains("too small"), "{screen}");
    }

    #[test]
    fn the_restart_dialog_and_the_help_draw_over_the_panel() {
        let mut app = app();
        app.dialog = Some(Dialog {
            kind: WorkloadKind::Service,
            workload: WorkloadRef::new("cluster", "web", "site"),
        });
        let screen = render(&mut app, 100, 24);
        assert!(screen.contains("Restart workload"), "{screen}");
        assert!(screen.contains("service cluster/web/site"), "{screen}");
        app.dialog = None;
        app.help = true;
        let screen = render(&mut app, 100, 24);
        assert!(screen.contains("refresh all"), "{screen}");
    }

    #[test]
    fn the_pool_tab_draws_its_meters_and_a_task_in_full() {
        use crate::pool::view::tests::{pool_data, task_data};
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let mut app = App::new(
            Texts::new(Lang::En),
            "https://lab.example".into(),
            Tab::Pool,
        );
        app.start();
        app.update(Msg::Pool(Ok(pool_data())));
        let screen = render(&mut app, 140, 30);
        assert!(screen.contains("▸ Pool"), "{screen}");
        assert!(screen.contains("1 of 2 machines take work"), "{screen}");
        assert!(screen.contains("███░░░░░░░  25%"), "{screen}");
        assert!(screen.contains("▲ Waiting for an operator"), "{screen}");

        app.focus = crate::tui::app::Focus::Panel;
        let row = app
            .visible()
            .iter()
            .position(|line| line.plain().contains("compile"))
            .unwrap();
        app.cursor = row;
        let key = |code| Msg::Key(KeyEvent::new(code, KeyModifiers::NONE));
        assert_eq!(
            app.update(key(KeyCode::Enter)),
            vec![crate::tui::app::Effect::Load(View::Task(
                paapeos_core::pool::TaskId(7)
            ))]
        );
        app.update(Msg::Task(
            paapeos_core::pool::TaskId(7),
            Ok(Box::new(task_data())),
        ));
        let screen = render(&mut app, 140, 40);
        assert!(
            screen.contains(" #7 compile "),
            "the panel's title: {screen}"
        );
        assert!(screen.contains("── attempt 1 ──"), "{screen}");
        assert!(!screen.contains("hunter22"), "{screen}");
    }

    #[test]
    fn a_click_on_the_sidebar_opens_a_module() {
        use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        let mut app = app();
        render(&mut app, 100, 20);
        let sidebar = app.hits.sidebar.unwrap();
        let effects = app.update(Msg::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: sidebar.x + 1,
            row: sidebar.y + 5,
            modifiers: KeyModifiers::NONE,
        }));
        assert_eq!(app.tab(), Tab::Module(Module::Infra));
        assert_eq!(
            effects,
            vec![crate::tui::app::Effect::Load(View::Module(Module::Infra))]
        );
    }

    /// A long message and what may be done after it, opened from its list.
    fn conversation(text: &str) -> App {
        use paapeos_core::presentation::ui::{Cell, Column, Command, Target};
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let place = Target::Conversation {
            inbox: "chat".into(),
            conversation: "a".into(),
        };
        let table = |rows| Screen {
            module: Module::Apps,
            title: "Ana".into(),
            blocks: vec![UiBlock::Table {
                title: String::new(),
                note: None,
                columns: vec![Column::text("When"), Column::text("From"), Column::text("")],
                rows,
            }],
        };
        let mut app = app();
        app.update(Msg::Screen(
            Module::Overview,
            Ok(table(vec![vec![Cell::Open {
                text: "Ana".into(),
                target: place.clone(),
            }]])),
        ));
        app.focus = Focus::Panel;
        app.cursor = 1;
        app.update(Msg::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
        app.update(Msg::Opened(
            0,
            place.clone(),
            Ok(table(vec![
                vec![
                    Cell::text("2026-12-23 10:02"),
                    Cell::text("Ana"),
                    Cell::text(text),
                ],
                vec![
                    Cell::Empty,
                    Cell::Empty,
                    Cell::Command {
                        label: "Mark read".into(),
                        command: Command::call("messages_read", serde_json::json!({})),
                    },
                ],
            ])),
        ));
        app
    }

    #[test]
    fn a_long_message_is_read_whole_and_the_highlight_stays_on_its_line() {
        let words: Vec<String> = (0..60).map(|n| format!("word{n}")).collect();
        let address = "x".repeat(150);
        let mut app = conversation(&format!("{} {address}", words.join(" ")));
        let last = |app: &App| app.visible()[app.cursor].plain();
        for width in [60, 120, 60] {
            let screen = render(&mut app, width, 40);
            for word in &words {
                // Whole, not the start of another.
                let there = screen
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|piece| piece == word);
                assert!(there, "{word} at {width}: {screen}");
            }
            let long = screen.chars().filter(|c| *c == 'x').count();
            assert!(long >= address.len(), "{long} at {width}: {screen}");
            // On the button from the first draw on, wherever it went.
            let at = app
                .visible()
                .iter()
                .position(|line| line.action.is_some())
                .unwrap();
            if app.cursor == 0 {
                app.cursor = at;
            }
            assert_eq!(app.cursor, at, "at {width}: {screen}");
            assert!(last(&app).contains("Mark read"));
        }
        // A panel of 40 columns, as beside the list of modules.
        app.fit(40);
        let rows: Vec<String> = app.visible().iter().map(|line| line.plain()).collect();
        assert!(rows.iter().all(|row| super::width(row) <= 40), "{rows:?}");
        let text = rows.join(" ");
        let there: Vec<&str> = text.split_whitespace().collect();
        assert!(words.iter().all(|word| there.contains(&word.as_str())));
        assert!(last(&app).contains("Mark read"));
        render(&mut app, 60, 40);
        // On a row of the message, still on the message.
        app.cursor = 5;
        assert!(last(&app).contains("word"));
        render(&mut app, 120, 40);
        assert!(last(&app).contains("word"), "{}", last(&app));
        // Through the filter too, whose rows are fewer.
        app.filter = "mark".into();
        app.cursor = app.visible().len() - 1;
        render(&mut app, 60, 40);
        assert!(last(&app).contains("Mark read"));
    }

    #[test]
    fn a_tab_is_drawn_as_it_was() {
        let mut app = app();
        let lines = app.page().unwrap().lines.clone();
        render(&mut app, 24, 20);
        assert_eq!(app.page().unwrap().lines, lines);
    }
}
