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
