use super::*;
use crate::tui::app::{Dialog, Msg, Tab, View};
use crate::tui::fixtures;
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
fn an_older_command_says_how_to_update_on_the_screen() {
    let mut app = app();
    app.outdated = Some("Update paapeos with apt upgrade paapeos".into());
    let screen = render(&mut app, 120, 24);
    assert!(
        screen.contains("Update paapeos with apt upgrade paapeos"),
        "{screen}"
    );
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
fn a_screen_without_a_figure_is_its_answer_and_its_list() {
    let mut app = app();
    let screen = render(&mut app, 100, 24);
    let lines: Vec<&str> = screen.lines().collect();
    assert!(lines[0].starts_with("  paapeOS   Overview"), "{}", lines[0]);
    // The value is drawn large, its words beside it.
    assert!(lines[2].contains("▀"), "{screen}");
    assert!(lines[3].contains("Everything is running"), "{screen}");
    assert!(lines[4].contains("Home lab"), "{screen}");
    assert!(lines[2].contains("machines up"), "{screen}");
    assert!(lines[22].contains("/ search applications"), "{screen}");
    // In a small terminal it is a word.
    let screen = render(&mut app, 70, 16);
    assert!(screen.contains("3   Everything is running"), "{screen}");
}

/// The keys of the foot, five at most, on every screen.
#[test]
fn the_foot_has_five_keys_at_most() {
    for keys in [
        OVERVIEW_KEYS,
        FIGURE_KEYS,
        STILL_KEYS,
        LIST_KEYS,
        ONLY_LIST_KEYS,
    ] {
        assert!(keys.len() <= 5);
        for (_, text) in keys {
            assert!(ALL_KEYS.len() > 5 && text.starts_with("tui.key."));
        }
    }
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
fn the_search_opens_with_the_groups_of_the_home() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let key = |code| Msg::Key(KeyEvent::new(code, KeyModifiers::NONE));
    let mut app = app();
    let groups = [
        ("storage", "Disks"),
        ("money", "Money"),
        ("infra", "Machines"),
    ];
    let groups = groups.map(|(id, name)| (id.to_string(), name.to_string()));
    app.update(Msg::Sections(Ok(groups.to_vec())));
    app.update(key(KeyCode::Char('/')));
    let screen = render(&mut app, 100, 24);
    let at = |text: &str| {
        screen
            .find(text)
            .unwrap_or_else(|| panic!("{text}: {screen}"))
    };
    // In the order and with the names of the server; then the rest.
    assert!(at("Disks") < at("Money"), "{screen}");
    assert!(at("Money") < at("Machines"), "{screen}");
    assert!(at("Machines") < at("Media"), "{screen}");
    for c in "mone".chars() {
        app.update(key(KeyCode::Char(c)));
    }
    let screen = render(&mut app, 100, 24);
    assert!(screen.contains("/ mone▏"), "{screen}");
    assert!(!screen.contains("Disks"), "{screen}");
    app.update(key(KeyCode::Enter));
    assert_eq!(app.tab(), Tab::Section(0));
    app.update(key(KeyCode::Char('/')));
    app.update(key(KeyCode::Char('§')));
    let screen = render(&mut app, 100, 24);
    assert!(screen.contains("Nothing found for “§”."), "{screen}");
    assert!(app.update(key(KeyCode::Enter)).is_empty());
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
    assert!(screen.contains("paapeOS   Pool"), "{screen}");
    assert!(screen.contains("1 of 2 machines take work"), "{screen}");
    assert!(screen.contains("███░░░░░░│  25%"), "{screen}");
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
        screen.contains("paapeOS   #7 compile"),
        "the title: {screen}"
    );
    assert!(screen.contains("── attempt 1 ──"), "{screen}");
    assert!(!screen.contains("hunter22"), "{screen}");
}

#[test]
fn a_click_on_an_area_opens_it_and_one_on_a_thing_chooses_it() {
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let click = |rect: Rect| {
        Msg::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x + 3,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        })
    };
    let mut app = fixtures::app(Tab::Module(Module::Overview), false);
    render(&mut app, 100, 24);
    let first = app.hits.areas[0];
    app.update(click(first));
    assert_eq!(app.tab(), Tab::Module(Module::Infra));
    render(&mut app, 100, 24);
    assert_eq!(app.chosen_thing(), Some(2), "gama, past its limit");
    let beta = app.hits.things[1];
    app.update(click(beta));
    assert_eq!(app.chosen_thing(), Some(1));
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
    assert!(
        rows.iter().all(|row| crate::text::width(row) <= 40),
        "{rows:?}"
    );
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

/// How a drawing is looked at.
fn draw_with(app: &mut App, theme: &Theme, width: u16, height: u16) -> ratatui::buffer::Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| draw(frame, app, theme)).unwrap();
    terminal.backend().buffer().clone()
}

fn text_of(buffer: &ratatui::buffer::Buffer) -> String {
    let rows = buffer.area.rows();
    rows.map(|row| {
        let row: String = row.positions().map(|at| buffer[at].symbol()).collect();
        format!("{}\n", row.trim_end())
    })
    .collect()
}

/// Compares a drawing with the one kept under `snapshots/`. With
/// `PAAPEOS_SNAPSHOTS=write` it is kept instead, and its colours beside it as
/// a terminal reads them (`.ans`, which git ignores), to be looked at.
fn snapshot(name: &str, buffer: &ratatui::buffer::Buffer) {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tui/view/snapshots");
    let text = text_of(buffer);
    let file = folder.join(format!("{name}.txt"));
    if std::env::var("PAAPEOS_SNAPSHOTS").is_ok_and(|value| value == "write") {
        std::fs::write(&file, &text).unwrap();
        let colours = crate::tui::status::bytes(buffer, buffer.area.height);
        std::fs::write(folder.join(format!("{name}.ans")), colours).unwrap();
    }
    let kept = std::fs::read_to_string(&file).unwrap_or_default();
    assert_eq!(text, kept.replace("\r\n", "\n"), "{name}:\n{text}");
}

fn night() -> Theme {
    use crate::themes::Depth;
    use paapeos_core::presentation::palette::{built_in, Palette};
    let palette = Palette::parse(built_in("cyberpunk").unwrap()).unwrap();
    Theme::of(Some(&palette), Depth::True)
}

const OVERVIEW: Tab = Tab::Module(Module::Overview);
const MACHINES: Tab = Tab::Module(Module::Infra);

#[test]
fn the_overview_at_132_by_40() {
    let mut app = fixtures::app(OVERVIEW, false);
    snapshot("overview-132x40", &draw_with(&mut app, &night(), 132, 40));
    // With a picture, the same beside it.
    app.pictures = true;
    let drawn = draw_with(&mut app, &night(), 132, 40);
    snapshot("overview-132x40-picture", &drawn);
}

#[test]
fn the_machines_at_132_by_40() {
    let mut app = fixtures::app(MACHINES, false);
    snapshot("machines-132x40", &draw_with(&mut app, &night(), 132, 40));
}

#[test]
fn the_overview_at_80_by_24() {
    let mut app = fixtures::app(OVERVIEW, false);
    snapshot("overview-80x24", &draw_with(&mut app, &night(), 80, 24));
}

#[test]
fn the_machines_at_80_by_24() {
    let mut app = fixtures::app(MACHINES, false);
    snapshot("machines-80x24", &draw_with(&mut app, &night(), 80, 24));
}

#[test]
fn the_machines_without_colour() {
    use ratatui::style::Color;
    let mut app = fixtures::app(MACHINES, false);
    let drawn = draw_with(&mut app, &Theme::new(false), 132, 40);
    let plain = |cell: &ratatui::buffer::Cell| cell.fg == Color::Reset && cell.bg == Color::Reset;
    assert!(drawn.content.iter().all(plain));
    snapshot("machines-132x40-no-colour", &drawn);
}

#[test]
fn the_overview_on_the_linux_console() {
    let mut app = fixtures::app(OVERVIEW, false);
    let theme = Theme::of(None, crate::themes::Depth::Console);
    snapshot(
        "overview-80x24-console",
        &draw_with(&mut app, &theme, 80, 24),
    );
}

#[test]
fn a_calm_day_has_no_state_colour() {
    let theme = night();
    let warn = theme.role(Role::Warn).fg;
    let bad = theme.role(Role::Bad).fg;
    for tab in [OVERVIEW, MACHINES] {
        for (width, height) in [(132, 40), (80, 24)] {
            let mut app = fixtures::app(tab, true);
            let drawn = draw_with(&mut app, &theme, width, height);
            let text = text_of(&drawn);
            assert!(!text.contains(['×', '▲', '▓', '✖']), "{text}");
            let coloured = |cell: &&ratatui::buffer::Cell| {
                (Some(cell.fg) == warn || Some(cell.fg) == bad) && cell.symbol() != " "
            };
            assert_eq!(drawn.content.iter().find(coloured), None, "{text}");
        }
    }
    let mut app = fixtures::app(OVERVIEW, true);
    snapshot(
        "overview-132x40-calm",
        &draw_with(&mut app, &theme, 132, 40),
    );
}

#[test]
fn every_figure_has_its_screen() {
    use paapeos_core::presentation::figure::Figure;
    for (nth, figure) in fixtures::every_kind().into_iter().enumerate() {
        for (width, height) in [(132, 40), (80, 24), (60, 15)] {
            let mut app = fixtures::app(MACHINES, false);
            let screen = Screen {
                module: Module::Infra,
                title: "x".into(),
                blocks: vec![figure.clone().block("")],
            };
            app.update(Msg::Screen(Module::Infra, Ok(screen)));
            let drawn = draw_with(&mut app, &night(), width, height);
            let text = text_of(&drawn);
            assert!(text.matches('╭').count() <= 3, "{text}");
            if matches!(figure, Figure::Unknown) {
                continue;
            }
            if width == 80 {
                snapshot(&format!("figure-{nth:02}"), &drawn);
            }
        }
    }
}

#[test]
fn the_overview_is_drawn_in_two_milliseconds() {
    let mut app = fixtures::app(OVERVIEW, false);
    let theme = night();
    let mut terminal = Terminal::new(TestBackend::new(132, 40)).unwrap();
    // The best of some: another test may have the processor meanwhile.
    let best = (0..40)
        .map(|_| {
            let start = std::time::Instant::now();
            terminal
                .draw(|frame| draw(frame, &mut app, &theme))
                .unwrap();
            start.elapsed()
        })
        .min()
        .unwrap();
    // Without optimisation it takes several times as long.
    let most = if cfg!(debug_assertions) { 10 } else { 2 };
    assert!(best.as_millis() < most, "{best:?}");
}
