use super::*;
use crate::pool::view::tests::{machine_view, pool_data, task_data};
use paapeos_core::model::Health;
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::presentation::ui::{Block, Cell, Column, Command};

fn key(code: KeyCode) -> Msg {
    Msg::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn infra() -> Screen {
    Screen {
        module: Module::Infra,
        title: "Infrastructure".into(),
        blocks: vec![Block::Table {
            title: "Workloads".into(),
            note: None,
            columns: vec![
                Column::text("Name"),
                Column::text("State"),
                Column::text(""),
            ],
            rows: vec![
                vec![
                    Cell::code("web/site"),
                    Cell::Status {
                        health: Health::Up,
                        label: "Up".into(),
                    },
                    Cell::Command {
                        label: "Restart".into(),
                        command: Command::restart(
                            WorkloadKind::Service,
                            &WorkloadRef::new("cluster", "web", "site"),
                        ),
                    },
                ],
                vec![
                    Cell::code("ai/bot"),
                    Cell::Status {
                        health: Health::Down,
                        label: "Down".into(),
                    },
                    Cell::Empty,
                ],
            ],
        }],
    }
}

fn app() -> App {
    let mut app = App::new(
        Texts::new(Lang::En),
        "https://lab.example".into(),
        Tab::Module(Module::Infra),
    );
    assert_eq!(
        app.start(),
        vec![Effect::Who, Effect::Load(View::Module(Module::Infra))]
    );
    app.update(Msg::Screen(Module::Infra, Ok(infra())));
    app
}

/// The interface on the Pool tab, with machines and tasks loaded.
fn pool_app() -> App {
    let mut app = App::new(
        Texts::new(Lang::En),
        "https://lab.example".into(),
        Tab::Pool,
    );
    assert_eq!(app.start(), vec![Effect::Who, Effect::Load(View::Pool)]);
    app.update(Msg::Pool(Ok(pool_data())));
    app.focus = Focus::Panel;
    app
}

/// Moves the highlight to the first line whose text holds `text`.
fn highlight(app: &mut App, text: &str) {
    let index = app
        .visible()
        .iter()
        .position(|line| line.plain().contains(text))
        .unwrap_or_else(|| panic!("no line holds {text:?}"));
    app.cursor = index;
}

#[test]
fn quitting_keys() {
    assert_eq!(app().update(key(KeyCode::Char('q'))), vec![Effect::Quit]);
    let ctrl_c = Msg::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(app().update(ctrl_c), vec![Effect::Quit]);
    // Esc goes up one level, and leaves from the first screen.
    let mut app = app();
    let overview = View::Module(Module::Overview);
    assert_eq!(app.update(key(KeyCode::Esc)), vec![Effect::Load(overview)]);
    assert_eq!(app.view(), overview);
    assert_eq!(app.update(key(KeyCode::Esc)), vec![Effect::Quit]);
}

#[test]
fn brackets_change_modules_and_load_them_once() {
    let mut app = app();
    let tabs = Tab::all();
    let infra = tabs
        .iter()
        .position(|tab| *tab == Tab::Module(Module::Infra))
        .unwrap();
    let next = tabs[infra + 1];
    let (back, on) = (KeyCode::Char('['), KeyCode::Char(']'));
    assert_eq!(app.update(key(on)), vec![Effect::Load(next.view())]);
    assert_eq!(app.tab(), next);
    assert_eq!(app.update(key(back)), Vec::new());
    assert_eq!(app.tab(), Tab::Module(Module::Infra));
    assert_eq!(app.update(key(on)), Vec::new());
    assert_eq!(app.tab(), next, "still loading, not asked again");
}

/// The interface on the machines of the invented day.
fn machines() -> App {
    crate::tui::fixtures::app(Tab::Module(Module::Infra), false)
}

#[test]
fn a_digit_opens_an_area_and_the_overview_reads_them_all_once() {
    let mut app = crate::tui::fixtures::app(Tab::Module(Module::Overview), false);
    let areas = app.areas();
    assert_eq!(areas.len(), AREAS);
    app.update(key(KeyCode::Char('4')));
    assert_eq!(app.tab(), Tab::Module(Module::Monitoring));
    app.update(key(KeyCode::Char('0')));
    assert_eq!(app.tab(), Tab::Section(2), "the tenth");
    app.update(key(KeyCode::Esc));
    // The arrows choose one too.
    app.update(key(KeyCode::Down));
    app.update(key(KeyCode::Down));
    app.update(key(KeyCode::Enter));
    assert_eq!(app.tab(), Tab::Module(Module::Network));

    // A new one asks for the screens it has not read, a few at a time.
    let first = Tab::Module(Module::Overview);
    let mut app = App::new(Texts::new(Lang::En), String::new(), first);
    app.start();
    let effects = app.update(Msg::Screen(Module::Overview, Ok(infra())));
    let glance = |module| Effect::Glance(View::Module(module));
    assert!(effects.contains(&glance(Module::Infra)), "{effects:?}");
    assert!(!effects.contains(&glance(Module::Apps)), "{effects:?}");
    assert!(app
        .update(Msg::Screen(Module::Overview, Ok(infra())))
        .is_empty());
    // One that fails there says nothing, and is asked again when opened.
    let late = || Err(ClientError::Timeout("late".into()));
    app.update(Msg::Screen(Module::Infra, late()));
    assert!(app.status.is_none());
    app.update(Msg::Screen(Module::Media, Ok(infra())));
    let digit = app
        .ordered()
        .iter()
        .position(|at| app.tabs[*at] == Tab::Module(Module::Infra));
    let digit = char::from_digit(u32::try_from(digit.unwrap() + 1).unwrap(), 10).unwrap();
    // Without a figure anywhere, the digits are the first tabs.
    let effects = app.update(key(KeyCode::Char(digit)));
    assert_eq!(effects, [Effect::Load(View::Module(Module::Infra))]);
    // Without a figure, only the open screen is refreshed.
    app.update(Msg::Screen(Module::Infra, Ok(infra())));
    let effects = app.update(Msg::Refresh);
    assert_eq!(effects, [Effect::Load(View::Module(Module::Infra))]);
}

#[test]
fn a_thing_is_read_when_it_is_chosen_and_opened_by_enter() {
    use crate::tui::fixtures;
    let mut app = machines();
    // The one past its limit is chosen first, and was read.
    assert_eq!(app.chosen_thing(), Some(2));
    let (name, page) = app.beside().expect("gama was read");
    assert_eq!((name.as_str(), page.title.as_str()), ("gama", "gama"));
    assert!(page.figure.is_some());
    let effects = app.update(key(KeyCode::Char(']')));
    assert_eq!(effects, [Effect::Beside(fixtures::machine("delta"))]);
    assert!(app.beside().is_none(), "not read yet");
    assert!(app.update(Msg::Tick).is_empty(), "asked once");
    app.update(key(KeyCode::Up));
    assert!(app.beside().is_some(), "what was read is kept");
    let effects = app.update(key(KeyCode::Enter));
    assert_eq!(effects, [Effect::Load(View::Opened(0))]);
    app.update(key(KeyCode::Esc));
    assert_eq!(app.view(), View::Module(Module::Infra));
    assert_eq!(app.chosen_thing(), Some(2), "as it was left");
}

#[test]
fn tab_passes_from_the_figure_to_the_list_and_escape_goes_up() {
    let mut app = machines();
    assert!(!app.listing());
    app.update(key(KeyCode::Tab));
    assert!(app.listing());
    app.update(key(KeyCode::Down));
    assert_eq!((app.cursor, app.chosen_thing()), (1, Some(2)));
    assert!(app.update(key(KeyCode::Esc)).is_empty());
    assert!(!app.listing(), "back to the figure");
    app.update(key(KeyCode::Esc));
    assert!(app.on_overview());
    // A screen without a figure is its list.
    let mut app = super::tests::app();
    assert!(app.listing());
    app.update(key(KeyCode::Down));
    assert_eq!(app.cursor, 1);
}

#[test]
fn x_shows_what_may_be_done_and_enter_does_it() {
    let mut app = machines();
    let labels: Vec<String> = app.actions().into_iter().map(|(label, _)| label).collect();
    assert_eq!(labels, ["▶ reiniciar um serviço"]);
    app.update(key(KeyCode::Char('x')));
    assert_eq!(app.acting, Some(0));
    assert!(app.update(key(KeyCode::Enter)).is_empty());
    assert!(app.asking.is_some(), "it asks first");
    app.update(key(KeyCode::Char('n')));
    // Where there is none, it says so.
    app.update(key(KeyCode::Esc));
    app.update(key(KeyCode::Char('x')));
    assert_eq!(app.acting, None);
    assert_eq!(app.status.as_ref().unwrap().0, "Não há ações aqui.");
}

#[test]
fn the_search_finds_tabs_things_and_actions() {
    let mut app = machines();
    app.update(key(KeyCode::Char('/')));
    assert!(matches!(app.found().first(), Some(Found::Tab(_))));
    for c in "GAMA".chars() {
        app.update(key(KeyCode::Char(c)));
    }
    let found = app.found();
    assert!(
        matches!(found.as_slice(), [Found::Thing { name, .. }] if name == "gama"),
        "{found:?}"
    );
    app.update(key(KeyCode::Enter));
    assert_eq!(app.view(), View::Opened(0));
    let mut app = machines();
    app.update(key(KeyCode::Char('/')));
    for c in "reiniciar".chars() {
        app.update(key(KeyCode::Char(c)));
    }
    app.update(key(KeyCode::Enter));
    assert!(app.asking.is_some());
}

#[test]
fn the_search_finds_settings_and_takes_one_letter_off() {
    use paapeos_core::settings::SettingsPart;
    let mut app = machines();
    app.update(key(KeyCode::Char('/')));
    for c in "pessoaz".chars() {
        app.update(key(KeyCode::Char(c)));
    }
    let found = app.found();
    let people = found.iter().any(|one| match one {
        Found::Thing {
            name,
            target:
                Target::Settings {
                    part: SettingsPart::People,
                    ..
                },
            ..
        } => name == "Pessoas",
        _ => false,
    });
    assert!(people, "{found:?}");
    // A name with one letter off still finds its tab.
    let mut app = machines();
    app.update(key(KeyCode::Char('/')));
    for c in "máquinaz".chars() {
        app.update(key(KeyCode::Char(c)));
    }
    let found = app.found();
    let infra = found.iter().any(|one| match one {
        Found::Tab(tab) => app.tabs[*tab] == Tab::Module(Module::Infra),
        _ => false,
    });
    assert!(infra, "{found:?}");
}

#[test]
fn a_meter_eases_to_its_new_value_and_rests() {
    use crate::tui::fixtures;
    let memory = |app: &App| match app.page().unwrap().drawn().unwrap().as_ref() {
        Figure::Gauges { things, .. } => things[2].values[1].unwrap().percent,
        other => panic!("{other:?}"),
    };
    let mut app = machines();
    app.motion = true;
    assert!(!app.moving(), "nothing moves at rest");
    app.update(Msg::Screen(Module::Infra, Ok(fixtures::machines(true))));
    let mut seen = Vec::new();
    while app.moving() {
        seen.push(memory(&app));
        app.update(Msg::Frame);
    }
    assert!((3..=5).contains(&seen.len()), "{seen:?}");
    assert!(seen.windows(2).all(|two| two[1] < two[0]), "{seen:?}");
    assert!(seen[0] < 94.0);
    assert!((memory(&app) - 62.0).abs() < f64::EPSILON);
    // The same reading again moves nothing, and nothing does without motion.
    app.update(Msg::Screen(Module::Infra, Ok(fixtures::machines(true))));
    assert!(!app.moving());
    app.motion = false;
    app.update(Msg::Screen(Module::Infra, Ok(fixtures::machines(false))));
    assert!(!app.moving());
    assert!((memory(&app) - 94.0).abs() < f64::EPSILON);
}

#[test]
fn the_pool_has_one_tab_where_the_navigation_lists_it() {
    let tabs = Tab::all();
    assert_eq!(tabs.iter().filter(|tab| **tab == Tab::Pool).count(), 1);
    assert!(
        !tabs
            .iter()
            .any(|tab| matches!(tab, Tab::Module(module) if module.slug() == "pool")),
        "the pool is drawn from its JSON, never as a module's screen"
    );
    let listed = Module::ALL.iter().any(|module| module.slug() == "pool");
    // Every module, the pool when the navigation does not list it, the places
    // after the modules (ADR 26), the Studio and the settings (ADR 30).
    assert_eq!(
        tabs.len(),
        Module::ALL.len() + usize::from(!listed) + super::Place::ALL.len() + 2
    );
    assert_eq!(tabs[tabs.len() - 2], Tab::Studio);
    assert_eq!(tabs.last(), Some(&Tab::Settings));
    for tab in &tabs {
        assert_eq!(Tab::from_slug(tab.slug()), Some(*tab));
    }
    let mut app = App::new(
        Texts::new(Lang::En),
        "https://lab.example".into(),
        Tab::Module(Module::Overview),
    );
    let pool = tabs.iter().position(|tab| *tab == Tab::Pool).unwrap();
    let mut effects = Vec::new();
    for _ in 0..pool {
        effects = app.update(key(KeyCode::Char(']')));
    }
    assert_eq!(effects, vec![Effect::Load(View::Pool)]);
    assert_eq!(app.tab(), Tab::Pool);
    assert_eq!(app.tab_name(app.selected), "Pool");
    assert_eq!(app.equivalent_command(), "paapeos pool");
}

#[test]
fn enter_on_a_restart_row_asks_first_and_y_confirms() {
    let mut app = app();
    app.focus = Focus::Panel;
    // The panel starts with the table's title, then its heading row.
    app.update(key(KeyCode::Down));
    app.update(key(KeyCode::Down));
    assert_eq!(
        app.equivalent_command(),
        "paapeos restart cluster/web/service/site"
    );
    assert!(app.update(key(KeyCode::Enter)).is_empty());
    let dialog = app.dialog.clone().expect("a dialog");
    assert_eq!(dialog.target(), "service cluster/web/site");
    assert_eq!(
        app.update(key(KeyCode::Char('y'))),
        vec![Effect::Restart(dialog)]
    );
    assert!(app.dialog.is_none());
}

#[test]
fn escape_cancels_a_restart_without_quitting() {
    let mut app = app();
    app.dialog = Some(Dialog {
        kind: WorkloadKind::Service,
        workload: WorkloadRef::new("cluster", "web", "site"),
    });
    assert!(app.update(key(KeyCode::Esc)).is_empty());
    assert!(app.dialog.is_none());
}

#[test]
fn the_filter_keeps_matching_rows_and_headings_and_q_types() {
    let mut app = app();
    app.update(key(KeyCode::Char('f')));
    for c in "bot".chars() {
        app.update(key(KeyCode::Char(c)));
    }
    app.update(key(KeyCode::Char('q')));
    assert_eq!(app.filter, "botq");
    app.update(key(KeyCode::Backspace));
    app.update(key(KeyCode::Enter));
    let visible: Vec<String> = app.visible().iter().map(|l| l.plain()).collect();
    assert_eq!(visible.len(), 2, "{visible:?}");
    assert!(visible[1].contains("ai/bot"));
    assert!(
        app.update(key(KeyCode::Esc)).is_empty(),
        "Esc clears the filter first"
    );
    assert!(app.filter.is_empty());
}

#[test]
fn y_copies_the_module_command_and_r_reloads() {
    let mut app = app();
    assert_eq!(
        app.update(key(KeyCode::Char('y'))),
        vec![Effect::Copy("paapeos machines".into())]
    );
    assert_eq!(
        app.update(key(KeyCode::Char('r'))),
        vec![Effect::Load(View::Module(Module::Infra))]
    );
    assert_eq!(
        app.update(key(KeyCode::Char('r'))),
        Vec::new(),
        "already loading"
    );
    let all = app.update(key(KeyCode::Char('R')));
    assert_eq!(all, vec![Effect::Who]);
}

#[test]
fn a_failed_load_keeps_the_old_lines_and_says_why() {
    let mut app = app();
    app.update(Msg::Refresh);
    app.update(Msg::Screen(
        Module::Infra,
        Err(ClientError::Timeout("late".into())),
    ));
    assert!(!app.page().unwrap().lines.is_empty());
    let (text, role) = app.status.clone().unwrap();
    assert_eq!(
        text,
        "✖ The answer is taking too long. · C-SLO-000 · enter: what to do"
    );
    assert_eq!(role, Role::Bad);
}

#[test]
fn help_opens_and_any_key_closes_it() {
    let mut app = app();
    app.update(key(KeyCode::Char('?')));
    assert!(app.help);
    assert!(app.update(key(KeyCode::Esc)).is_empty());
    assert!(!app.help);
}

#[test]
fn the_pool_tab_shows_machines_with_meters_and_tasks() {
    let app = pool_app();
    let text: Vec<String> = app.visible().iter().map(|line| line.plain()).collect();
    let text = text.join("\n");
    assert!(text.contains("1 of 2 machines take work"), "{text}");
    assert!(text.contains("builder"), "{text}");
    assert!(
        text.contains("█"),
        "a meter for the machine with a sample: {text}"
    );
    assert!(text.contains("compile"), "{text}");
    assert!(text.contains("▲ Waiting for an operator"), "{text}");
}

#[test]
fn enter_on_a_task_opens_it_and_escape_comes_back() {
    let mut app = pool_app();
    highlight(&mut app, "compile");
    assert_eq!(app.equivalent_command(), "paapeos tasks show 7");
    assert_eq!(
        app.update(key(KeyCode::Enter)),
        vec![Effect::Load(View::Task(TaskId(7)))]
    );
    assert_eq!(app.view(), View::Task(TaskId(7)));
    app.update(Msg::Task(TaskId(7), Ok(Box::new(task_data()))));
    let page = app.page().expect("the task's page");
    assert_eq!(page.title, "#7 compile");
    let text: Vec<String> = page.lines.iter().map(Line::plain).collect();
    let text = text.join("\n");
    assert!(text.contains("Output"), "{text}");
    assert!(text.contains("building 1 of 2"), "{text}");
    assert!(!text.contains("hunter22"), "a sensitive value never shows");
    assert_eq!(app.equivalent_command(), "paapeos tasks show 7");
    assert_eq!(
        app.update(key(KeyCode::Char('r'))),
        vec![Effect::Load(View::Task(TaskId(7)))]
    );
    assert!(app.update(key(KeyCode::Esc)).is_empty(), "back, not quit");
    assert_eq!(app.view(), View::Pool);
    assert_eq!(app.cursor, 0);
}

#[test]
fn enter_on_a_machine_opens_it() {
    let mut app = pool_app();
    highlight(&mut app, "builder");
    assert_eq!(app.equivalent_command(), "paapeos pool show 1");
    assert_eq!(
        app.update(key(KeyCode::Enter)),
        vec![Effect::Load(View::Machine(MachineId(1)))]
    );
    app.update(Msg::Machine(
        MachineId(1),
        Ok((Box::new(machine_view()), 1_000_100)),
    ));
    let text: Vec<String> = app.visible().iter().map(|line| line.plain()).collect();
    let text = text.join("\n");
    assert!(text.contains("Runners"), "{text}");
    assert!(text.contains("self.zone"), "{text}");
    // Backspace also comes back; switching tabs forgets the detail.
    app.update(key(KeyCode::Backspace));
    assert_eq!(app.view(), View::Pool);
    app.update(key(KeyCode::Enter));
    app.update(key(KeyCode::Char(']')));
    assert_eq!(app.detail, None);
}

#[test]
fn a_failed_pool_load_says_why() {
    let mut app = pool_app();
    app.update(Msg::Refresh);
    app.update(Msg::Pool(Err(ClientError::Refused {
        status: 404,
        refusal: paapeos_core::api::pool::PoolRefusal {
            kind: paapeos_core::api::pool::PoolRefusalKind::Disabled,
            message: "the pool is off".into(),
        },
    })));
    let (text, role) = app.status.clone().unwrap();
    assert!(text.contains("the pool is off"), "{text}");
    assert_eq!(role, Role::Bad);
    assert!(!app.page().unwrap().lines.is_empty(), "the old lines stay");
}

#[test]
fn declared_sections_become_tabs_that_load_their_screen() {
    let on = || {
        App::new(
            Texts::new(Lang::En),
            "https://lab.example".into(),
            Tab::Module(Module::Overview),
        )
    };
    let mut app = on();
    let modules = app.tabs.len();
    app.update(Msg::Sections(Ok(vec![
        ("money".into(), "Money".into()),
        ("news".into(), "News".into()),
    ])));
    assert_eq!(app.tabs.len(), modules + 2);
    assert_eq!(app.tab_name(modules), "Money");
    // From the first tab, back to the last one.
    let effects = app.update(key(KeyCode::Char('[')));
    assert_eq!(app.tab(), Tab::Section(1));
    assert_eq!(effects, vec![Effect::Load(View::Section(1))]);
    assert_eq!(app.section_id(View::Section(1)).as_deref(), Some("news"));
    assert_eq!(app.equivalent_command(), "paapeos sections news");
    app.update(Msg::SectionScreen(
        1,
        Ok(Screen {
            module: Module::Apps,
            title: "News".into(),
            blocks: Vec::new(),
        }),
    ));
    assert_eq!(app.page().unwrap().title, "News");
    // An older server without sections keeps the modules' tabs.
    let mut old = on();
    old.update(Msg::Sections(Err("not found".into())));
    assert_eq!(old.tabs.len(), modules);
}

#[test]
fn installed_apps_become_tabs_that_open_their_first_screen() {
    let mut app = App::new(
        Texts::new(Lang::En),
        "https://lab.example".into(),
        Tab::Module(Module::Overview),
    );
    let modules = app.tabs.len();
    app.update(Msg::Apps(Ok(vec![(
        "bookmarks".into(),
        "Bookmarks".into(),
        "all".into(),
    )])));
    assert_eq!(app.tabs.len(), modules + 1);
    assert_eq!(app.tabs[modules], Tab::App(0));
    assert_eq!(app.tab_name(modules), "Bookmarks");
    let effects = app.update(key(KeyCode::Char('[')));
    assert_eq!(app.tab(), Tab::App(0));
    assert_eq!(effects, vec![Effect::Load(View::App(0))]);
    assert_eq!(
        app.app_of(View::App(0)),
        Some(("bookmarks".into(), "all".into()))
    );
    assert_eq!(app.equivalent_command(), "paapeos app screen bookmarks all");
    app.update(Msg::AppScreen(
        0,
        Ok(Screen {
            module: Module::Apps,
            title: "Bookmarks".into(),
            blocks: Vec::new(),
        }),
    ));
    assert_eq!(app.page().unwrap().title, "Bookmarks");
    app.update(Msg::Apps(Err("not found".into())));
    assert_eq!(app.tabs.len(), modules + 1, "an older server keeps them");
}

#[test]
fn a_call_runs_at_once_or_after_a_yes_when_it_asks() {
    let mut app = app();
    let calls = Screen {
        module: Module::Infra,
        title: "Home".into(),
        blocks: vec![Block::Table {
            title: "Devices".into(),
            note: None,
            columns: vec![Column::text("Name"), Column::text("")],
            rows: vec![
                vec![
                    Cell::text("Hall light"),
                    Cell::Command {
                        label: "Turn off".into(),
                        command: Command::call(
                            "home_act",
                            serde_json::json!({"device": "light.hall", "action": "off"}),
                        ),
                    },
                ],
                vec![
                    Cell::text("Front door"),
                    Cell::Command {
                        label: "Unlock".into(),
                        command: Command::call(
                            "home_act",
                            serde_json::json!({"device": "lock.front", "action": "off", "confirm": true}),
                        )
                        .confirmed("Unlock: Front door?"),
                    },
                ],
            ],
        }],
    };
    app.update(Msg::Screen(Module::Infra, Ok(calls)));
    app.focus = Focus::Panel;
    highlight(&mut app, "Turn off");
    assert!(app
        .equivalent_command()
        .starts_with("paapeos actions run home_act"));
    let effects = app.update(key(KeyCode::Enter));
    assert!(
        matches!(effects.as_slice(), [Effect::Call(call)] if call.label == "Turn off"),
        "{effects:?}"
    );
    assert!(app.asking.is_none());
    let [Effect::Call(call)] = effects.as_slice() else {
        unreachable!();
    };
    app.update(Msg::Called(call.clone(), Ok(None)));
    highlight(&mut app, "Unlock");
    assert!(app.update(key(KeyCode::Enter)).is_empty());
    assert_eq!(
        app.asking.as_ref().and_then(|call| call.confirm.as_deref()),
        Some("Unlock: Front door?")
    );
    // No cancels; yes sends it.
    assert!(app.update(key(KeyCode::Char('n'))).is_empty());
    assert!(app.asking.is_none());
    app.update(key(KeyCode::Enter));
    let effects = app.update(key(KeyCode::Char('y')));
    assert!(matches!(effects.as_slice(), [Effect::Call(call)] if call.label == "Unlock"));
}

#[test]
fn enter_on_a_todo_row_runs_its_command_and_asks_first_when_it_asks() {
    let row = |title: &str, mark: paapeos_core::presentation::ui::Mark, command: Command| {
        paapeos_core::presentation::ui::Card {
            title: title.into(),
            mark: Some(mark),
            command: Some(paapeos_core::presentation::ui::CardCommand {
                label: "Done".into(),
                command,
            }),
            ..paapeos_core::presentation::ui::Card::default()
        }
    };
    let screen = Screen {
        module: Module::Infra,
        title: "Today".into(),
        blocks: vec![Block::Cards {
            title: String::new(),
            style: paapeos_core::presentation::ui::CardStyle::Row,
            cards: vec![
                row(
                    "Walk",
                    paapeos_core::presentation::ui::Mark::Todo,
                    Command::call("app.goals.tick", serde_json::json!({ "goal": "walk" })),
                ),
                row(
                    "Letters",
                    paapeos_core::presentation::ui::Mark::Todo,
                    Command::call("app.goals.tick", serde_json::json!({ "goal": "read" }))
                        .confirmed("Mark the reading as done?"),
                ),
            ],
        }],
    };
    let mut app = app();
    app.update(Msg::Screen(Module::Infra, Ok(screen)));
    app.focus = Focus::Panel;
    highlight(&mut app, "Letters");
    assert!(app.update(key(KeyCode::Enter)).is_empty());
    assert_eq!(
        app.asking.as_ref().and_then(|call| call.confirm.as_deref()),
        Some("Mark the reading as done?")
    );
    app.update(key(KeyCode::Esc));
    assert!(app.asking.is_none());
    // One call at a time: the one that asks nothing is last.
    highlight(&mut app, "Walk");
    let effects = app.update(key(KeyCode::Enter));
    assert!(
        matches!(effects.as_slice(), [Effect::Call(call)] if call.label == "Done"),
        "{effects:?}"
    );
    assert!(app.asking.is_none());
}

const DECK: Target = Target::StudyDeck { deck: 3 };

fn chat(conversation: &str) -> Target {
    Target::Conversation {
        inbox: "chat".into(),
        conversation: conversation.into(),
    }
}

fn front() -> Target {
    Target::StudyReview {
        deck: 3,
        card: None,
    }
}

fn answer(card: u64) -> Target {
    Target::StudyReview {
        deck: 3,
        card: Some(card),
    }
}

fn table(rows: Vec<Vec<Cell>>) -> Screen {
    Screen {
        module: Module::Apps,
        title: "Place".into(),
        blocks: vec![Block::Table {
            title: String::new(),
            note: None,
            columns: vec![Column::text("Name"), Column::text("")],
            rows,
        }],
    }
}

fn link(text: &str, target: Target) -> Vec<Cell> {
    vec![Cell::Open {
        text: text.into(),
        target,
    }]
}

/// The interface on a tab whose list leads to these places.
fn list_app(place: Place, rows: Vec<Vec<Cell>>) -> App {
    let mut app = App::new(
        Texts::new(Lang::En),
        "https://lab.example".into(),
        Tab::Place(place),
    );
    app.start();
    app.update(Msg::Place(place, Ok(table(rows))));
    app.focus = Focus::Panel;
    app
}

#[test]
fn enter_on_a_conversation_opens_it_and_escape_returns_with_the_cursor() {
    let mut app = list_app(
        Place::Messages,
        vec![link("Ana", chat("a")), link("Bia", chat("!b:example.org"))],
    );
    highlight(&mut app, "Bia");
    let at = app.cursor;
    assert_eq!(
        app.equivalent_command(),
        "paapeos messages show chat '!b:example.org'"
    );
    let effects = app.update(key(KeyCode::Enter));
    assert_eq!(effects, vec![Effect::Load(View::Opened(0))]);
    assert_eq!(
        app.opened_target(View::Opened(0)),
        Some(chat("!b:example.org"))
    );
    app.update(Msg::Opened(
        0,
        chat("!b:example.org"),
        Ok(table(vec![vec![Cell::text("hi \x1b[31m there")]])),
    ));
    assert!(app.visible().iter().all(|l| !l.plain().contains('\x1b')));
    assert_eq!(
        app.equivalent_command(),
        "paapeos messages show chat '!b:example.org'"
    );
    assert_eq!(
        app.update(key(KeyCode::Char('r'))),
        vec![Effect::Load(View::Opened(0))]
    );
    app.update(key(KeyCode::Esc));
    assert_eq!(app.view(), View::Place(Place::Messages));
    assert_eq!(app.cursor, at);
    assert!(app.opened.is_empty());
}

#[test]
fn a_review_goes_from_card_to_card() {
    let mut app = list_app(Place::Study, vec![link("Verbs", DECK)]);
    highlight(&mut app, "Verbs");
    app.update(key(KeyCode::Enter));
    assert_eq!(app.equivalent_command(), "paapeos study cards 3");
    app.update(Msg::Opened(
        0,
        DECK,
        Ok(table(vec![link("Start", front())])),
    ));
    highlight(&mut app, "Start");
    app.update(key(KeyCode::Enter));
    app.update(Msg::Opened(
        1,
        front(),
        Ok(table(vec![link("Show", answer(7))])),
    ));
    // The highlight is already on the way to the answer.
    assert_eq!(app.equivalent_command(), "paapeos study review 3");
    app.update(key(KeyCode::Enter));
    // An answer longer than a column is read whole before it is graded.
    let long = format!("{}end", "a word ".repeat(10));
    let grade = |label: &str| Cell::Command {
        label: label.into(),
        command: Command::call("study_review", serde_json::json!({ "card": 7 })).then(front()),
    };
    app.update(Msg::Opened(
        1,
        answer(7),
        Ok(table(vec![vec![
            Cell::text(&long),
            grade("Again"),
            grade("Good"),
        ]])),
    ));
    assert!(app.visible().iter().any(|line| line.plain() == long));
    // Each grade has a line of its own.
    highlight(&mut app, "Good");
    let effects = app.update(key(KeyCode::Enter));
    let [Effect::Call(call)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    assert_eq!(call.label, "Good");
    let effects = app.update(Msg::Called(call.clone(), Ok(None)));
    assert_eq!(effects, vec![Effect::Load(View::Opened(1))]);
    assert_eq!(app.opened_target(View::Opened(1)), Some(front()));
    assert_eq!(app.opened.len(), 2);
    assert!(app.page().is_none(), "the old answer is gone");
    // Back is the deck, not the cards already graded.
    app.update(key(KeyCode::Esc));
    assert_eq!(app.view(), View::Opened(0));
    // A call answered after the person left does not bring the review back.
    let effects = app.update(Msg::Called(call.clone(), Ok(None)));
    assert_eq!(app.view(), View::Opened(0));
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn a_late_answer_for_a_place_left_is_ignored() {
    let mut app = list_app(
        Place::Messages,
        vec![link("Ana", chat("a")), link("Bia", chat("b"))],
    );
    highlight(&mut app, "Ana");
    app.update(key(KeyCode::Enter));
    app.update(key(KeyCode::Esc));
    app.update(Msg::Opened(
        0,
        chat("a"),
        Err(ClientError::Timeout("late".into())),
    ));
    assert!(app.status.is_none());
    assert!(!app.pages.contains_key(&View::Opened(0)));
    highlight(&mut app, "Bia");
    app.update(key(KeyCode::Enter));
    app.update(Msg::Opened(0, chat("a"), Ok(table(vec![link("x", DECK)]))));
    assert!(app.page().is_none());
    assert!(app.loading.contains(&View::Opened(0)));
}

#[test]
fn a_deck_deleted_from_its_own_screen_goes_back_to_the_list() {
    let mut app = list_app(Place::Study, vec![link("Verbs", DECK)]);
    highlight(&mut app, "Verbs");
    app.update(key(KeyCode::Enter));
    let delete = Cell::Command {
        label: "Delete".into(),
        command: Command::call("study_delete_deck", serde_json::json!({ "deck": 3 }))
            .confirmed("Delete Verbs?"),
    };
    app.update(Msg::Opened(0, DECK, Ok(table(vec![vec![delete]]))));
    highlight(&mut app, "Delete");
    app.update(key(KeyCode::Enter));
    let effects = app.update(key(KeyCode::Char('y')));
    let [Effect::Call(call)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    // Refused, the deck is still there.
    app.update(Msg::Called(call.clone(), Err("no".into())));
    assert_eq!(app.view(), View::Opened(0));
    // Done, it is not: the server answers with a sentence and no place.
    let effects = app.update(Msg::Called(call.clone(), Ok(Some("Deleted".into()))));
    assert_eq!(effects, vec![Effect::Load(View::Place(Place::Study))]);
    assert_eq!(app.view(), View::Place(Place::Study));
    assert!(app.opened.is_empty());
}

/// The call an effect asks for, when it is the only one.
fn sent(effects: &[Effect]) -> Option<Call> {
    match effects {
        [Effect::Call(call)] => Some(call.clone()),
        [] => None,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_button_is_sent_once_however_often_enter_is_pressed() {
    for question in [None, Some("Good?")] {
        let mut app = list_app(Place::Study, vec![link("Verbs", answer(7))]);
        highlight(&mut app, "Verbs");
        app.update(key(KeyCode::Enter));
        let command = Command::call("study_review", serde_json::json!({ "card": 7 }));
        let grade = Cell::Command {
            label: "Good".into(),
            command: match question {
                Some(question) => command.then(front()).confirmed(question),
                None => command.then(front()),
            },
        };
        let screen = || table(vec![vec![grade.clone()], link("Elsewhere", DECK)]);
        app.update(Msg::Opened(0, answer(7), Ok(screen())));
        let press = |app: &mut App| {
            highlight(app, "Good");
            let mut effects = app.update(key(KeyCode::Enter));
            if app.asking.is_some() {
                assert!(effects.is_empty());
                effects = app.update(key(KeyCode::Enter));
            }
            sent(&effects)
        };
        let call = press(&mut app).expect("the first press sends it");
        assert_eq!(press(&mut app), None, "the second does not");
        assert!(app.asking.is_none(), "nor asks again");
        // The rest goes on: loading, moving and going back.
        assert_eq!(
            app.update(key(KeyCode::Char('r'))),
            vec![Effect::Load(View::Opened(0))]
        );
        // Refused, it may be pressed again.
        app.update(Msg::Called(call, Err("no".into())));
        let call = press(&mut app).expect("after a failure it sends again");
        // Leaving and coming back does not make it another button.
        app.update(key(KeyCode::Esc));
        highlight(&mut app, "Verbs");
        app.update(key(KeyCode::Enter));
        app.update(Msg::Opened(0, answer(7), Ok(screen())));
        assert_eq!(press(&mut app), None);
        app.update(Msg::Called(call, Ok(None)));
        app.update(Msg::Opened(0, front(), Ok(screen())));
        assert!(press(&mut app).is_some(), "after the answer too");
    }
}

#[test]
fn a_restart_is_sent_once_too() {
    let mut app = app();
    app.focus = Focus::Panel;
    highlight(&mut app, "web/site");
    app.update(key(KeyCode::Enter));
    let effects = app.update(key(KeyCode::Enter));
    let [Effect::Restart(dialog)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    assert!(app.update(key(KeyCode::Enter)).is_empty());
    assert!(app.dialog.is_none(), "it does not ask again meanwhile");
    app.update(Msg::Restarted(dialog.clone(), Err("no".into())));
    app.update(key(KeyCode::Enter));
    assert!(app.dialog.is_some());
}

#[test]
fn package_update_and_project_details_open_and_escape_returns() {
    let cases = [
        (
            Place::Packages,
            Target::Packages {
                repository: Some("lab".into()),
                package: Some("image:site".into()),
            },
            "paapeos packages show lab image:site",
        ),
        (
            Place::Packages,
            Target::PackageWays {
                repository: "lab".into(),
                package: Some("image:site".into()),
            },
            "paapeos packages use lab image:site",
        ),
        (
            Place::Updates,
            Target::UpdatesItem {
                item: "apt:lab/site".into(),
            },
            "paapeos updates show 'apt:lab/site'",
        ),
        (
            Place::Updates,
            Target::Project {
                project: "example/site".into(),
            },
            "paapeos projects show 'example/site'",
        ),
    ];
    for (place, target, command) in cases {
        let mut app = list_app(place, vec![link("Detail", target.clone())]);
        highlight(&mut app, "Detail");
        assert_eq!(app.equivalent_command(), command);
        assert_eq!(
            app.update(key(KeyCode::Enter)),
            vec![Effect::Load(View::Opened(0))]
        );
        assert_eq!(app.opened_target(View::Opened(0)), Some(target.clone()));
        app.update(Msg::Opened(
            0,
            target,
            Ok(table(vec![vec![Cell::text("Opened")]])),
        ));
        assert!(app
            .page()
            .unwrap()
            .lines
            .iter()
            .any(|line| line.plain().contains("Opened")));
        app.update(key(KeyCode::Esc));
        assert_eq!(app.view(), View::Place(place));
        assert!(app.opened.is_empty());
    }
}

#[test]
fn code_place_opens_with_its_tabs_and_filter() {
    use paapeos_core::presentation::ui::{Field, FieldKind, PlaceLink};
    use paapeos_core::shell::launcher::CodeTab;
    let code = |tab| Target::Code { tab, q: None };
    let target = code(CodeTab::Projects);
    let mut app = list_app(Place::Packages, vec![link("Code", target.clone())]);
    highlight(&mut app, "Code");
    assert_eq!(app.equivalent_command(), "paapeos code");
    assert_eq!(
        app.update(key(KeyCode::Enter)),
        vec![Effect::Load(View::Opened(0))]
    );
    assert_eq!(app.opened_target(View::Opened(0)), Some(target.clone()));
    let title = |tab: CodeTab| match tab {
        CodeTab::Projects => "Projects",
        CodeTab::Repositories => "Repositories",
        CodeTab::Unknown => "Unknown",
    };
    let link = |tab: CodeTab, current: CodeTab| PlaceLink {
        title: title(tab).into(),
        target: code(tab),
        current: tab == current,
    };
    let screen = |current: CodeTab| Screen {
        module: Module::Code,
        title: title(current).into(),
        blocks: vec![
            Block::Places {
                app: "code".into(),
                name: "Code".into(),
                icon: "code".into(),
                section: "code".into(),
                places: vec![
                    link(CodeTab::Projects, current),
                    link(CodeTab::Repositories, current),
                ],
            },
            Block::Form {
                title: String::new(),
                note: None,
                command: Command::Open {
                    target: Box::new(code(CodeTab::Repositories)),
                },
                fields: vec![Field::new("q", "Filter", FieldKind::Text)],
                submit: "Filter".into(),
                error: None,
            },
        ],
    };
    let shown = |app: &App| {
        app.visible()
            .iter()
            .map(|line| line.plain())
            .collect::<Vec<_>>()
            .join("\n")
    };
    app.update(Msg::Opened(0, target, Ok(screen(CodeTab::Projects))));
    let text = shown(&app);
    assert!(
        text.contains("[Projects]") && text.contains("Repositories"),
        "{text}"
    );
    assert!(text.contains("Filter:"), "{text}");
    // The second tab replaces the first one in the same opened place.
    assert_eq!(
        app.update(key(KeyCode::Char('2'))),
        vec![Effect::Load(View::Opened(0))]
    );
    assert_eq!(
        app.opened_target(View::Opened(0)),
        Some(code(CodeTab::Repositories))
    );
    app.update(Msg::Opened(
        0,
        code(CodeTab::Repositories),
        Ok(screen(CodeTab::Repositories)),
    ));
    let text = shown(&app);
    assert!(
        text.contains("[Repositories]") && text.contains("Projects"),
        "{text}"
    );
    assert!(text.contains("Filter:"), "{text}");
    app.update(key(KeyCode::Esc));
    assert_eq!(app.view(), View::Place(Place::Packages));
    assert!(app.opened.is_empty());
}

#[test]
fn countdowns_move_with_the_clock_on_an_open_screen() {
    use paapeos_core::model::time;
    let now = time::now_unix();
    let ends = now + 1_000;
    let mut app = App::new(
        Texts::new(Lang::En),
        "https://lab.example".into(),
        Tab::Place(Place::Updates),
    );
    app.start();
    app.update(Msg::Place(
        Place::Updates,
        Ok(Screen {
            module: Module::Apps,
            title: "Rest".into(),
            blocks: vec![Block::Countdown {
                title: "Rest".into(),
                ends_at: time::rfc3339(ends),
                seconds: 90,
                action: None,
            }],
        }),
    ));
    let text = |app: &App| {
        app.visible()
            .iter()
            .map(|line| line.plain())
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(text(&app).contains("1:30"), "{}", text(&app));
    app.now = ends - 42;
    assert!(app.update(Msg::Tick).is_empty());
    assert!(text(&app).contains("0:42"), "{}", text(&app));
    app.now = ends + 1;
    app.update(Msg::Tick);
    assert!(
        text(&app).contains("0:00") && text(&app).contains("Time is up"),
        "{}",
        text(&app)
    );
}

#[test]
fn a_study_review_takes_space_and_the_four_grades() {
    let mut app = list_app(Place::Study, vec![link("Verbs", DECK)]);
    highlight(&mut app, "Verbs");
    app.update(key(KeyCode::Enter));
    app.update(Msg::Opened(
        0,
        DECK,
        Ok(table(vec![link("Start", front())])),
    ));
    highlight(&mut app, "Start");
    app.update(key(KeyCode::Enter));
    let front_screen = Screen {
        module: Module::Apps,
        title: "Verbs".into(),
        blocks: vec![
            Block::Main,
            Block::Form {
                title: String::new(),
                note: None,
                command: Command::Open {
                    target: Box::new(answer(7)),
                },
                fields: Vec::new(),
                submit: "Show the answer".into(),
                error: None,
            },
        ],
    };
    app.update(Msg::Opened(1, front(), Ok(front_screen)));
    app.cursor = 0;
    assert_eq!(
        app.update(key(KeyCode::Char(' '))),
        vec![Effect::Load(View::Opened(1))]
    );
    assert_eq!(app.opened_target(View::Opened(1)), Some(answer(7)));
    let grade = |label: &str, grade: &str| Cell::Command {
        label: label.into(),
        command: Command::call(
            "study_review",
            serde_json::json!({"card": 7, "grade": grade}),
        )
        .then(front()),
    };
    let screen = || {
        table(vec![vec![
            grade("Again", "again"),
            grade("Hard", "hard"),
            grade("Good", "good"),
            grade("Easy", "easy"),
        ]])
    };
    for (digit, label, name) in [
        ('1', "Again", "again"),
        ('2', "Hard", "hard"),
        ('3', "Good", "good"),
        ('4', "Easy", "easy"),
    ] {
        app.update(Msg::Opened(1, answer(7), Ok(screen())));
        app.sending = false;
        app.cursor = 0;
        let effects = app.update(key(KeyCode::Char(digit)));
        let [Effect::Call(call)] = effects.as_slice() else {
            panic!("{effects:?}");
        };
        assert_eq!(call.label, label);
        assert_eq!(call.command["arguments"]["grade"], serde_json::json!(name));
    }
}

#[test]
fn the_places_of_an_app_open_by_number_and_a_row_opens_its_detail() {
    let target = |screen: &str, item: Option<&str>| Target::AppScreen {
        app: "bookmarks".into(),
        screen: screen.into(),
        item: item.map(str::to_string),
    };
    let row = Cell::Open {
        text: "Bookmarks".into(),
        target: target("all", None),
    };
    let mut app = list_app(Place::Files, vec![vec![row]]);
    let screen = |title: &str| Screen {
        module: Module::Apps,
        title: title.into(),
        blocks: render::tests::place(render::tests::sends(Vec::new())),
    };
    highlight(&mut app, "Bookmarks");
    let open = |index: u8| vec![Effect::Load(View::Opened(index))];
    assert_eq!(app.update(key(KeyCode::Enter)), open(0));
    app.update(Msg::Opened(0, target("all", None), Ok(screen("All"))));
    assert_eq!(
        app.equivalent_command(),
        r#"paapeos open '{"kind":"app_screen","app":"bookmarks","screen":"all","item":null}'"#
    );
    // A row opens its detail over the list, and Esc goes back to the row.
    highlight(&mut app, "Docs");
    let at = app.cursor;
    assert_eq!(app.update(key(KeyCode::Enter)), open(1));
    let one = target("one", Some("b1"));
    assert_eq!(app.opened_target(app.view()), Some(one.clone()));
    app.update(Msg::Opened(1, one, Ok(screen("Bookmark"))));
    app.update(key(KeyCode::Esc));
    assert_eq!((app.view(), app.cursor), (View::Opened(0), at));
    // A place of the bar takes the place of all that is open of the app.
    app.update(Msg::Opened(0, target("all", None), Ok(screen("All"))));
    highlight(&mut app, "Docs");
    app.update(key(KeyCode::Enter));
    app.update(Msg::Opened(1, target("one", Some("b1")), Ok(screen("One"))));
    assert_eq!(app.update(key(KeyCode::Char('2'))), open(0));
    assert_eq!(app.opened.len(), 1);
    assert_eq!(app.opened_target(app.view()), Some(target("by_site", None)));
    app.update(Msg::Opened(
        0,
        target("by_site", None),
        Ok(screen("By site")),
    ));
    // The third is none, and the main button asks what the manifest asks.
    assert!(app.update(key(KeyCode::Char('3'))).is_empty());
    highlight(&mut app, "▶ Add");
    assert_eq!(app.update(key(KeyCode::Enter)).len(), 1);
    app.update(key(KeyCode::Esc));
    assert_eq!(app.view(), View::Place(Place::Files));
}

/// The tabs are in the order of the person's menu, the list says the group of
/// each, and a module they turned off is in no list and is passed by.
#[test]
fn the_tabs_follow_the_persons_menu_and_leave_out_what_is_off() {
    use paapeos_core::shell::menu::{MenuGroup, MenuPlace};
    let mut app = App::new(
        Texts::new(Lang::En),
        "https://lab.example".into(),
        Tab::Module(Module::Overview),
    );
    app.update(Msg::Sections(Ok(vec![("money".into(), "Money".into())])));
    let all = app.ordered().len();
    let place = |key: &str, on: bool, stands_for: &[&str]| MenuPlace {
        key: key.into(),
        name: key.into(),
        on,
        does: None,
        stands_for: stands_for.iter().map(|slug| (*slug).to_string()).collect(),
    };
    let group = |id: &str, name: &str, places: Vec<MenuPlace>| MenuGroup {
        id: id.into(),
        name: name.into(),
        places,
    };
    let network = ["infra", "network", "networking", "monitoring"];
    let menu = |network_on: bool| MenuView {
        groups: vec![
            group(
                "personal",
                "Personal",
                vec![place("s:money", true, &["money"])],
            ),
            group(
                "media",
                "Media",
                // A program has no tab here, and one of a newer server none.
                vec![
                    place("m:media", true, &["media"]),
                    place("svc:plex", true, &[]),
                    place("s:newer", true, &["of-a-newer-server"]),
                ],
            ),
            group(
                "network",
                "Network and security",
                vec![place("sys:network", network_on, &network)],
            ),
        ],
    };
    app.update(Msg::Menu(menu(false)));
    let slugs = |app: &App| -> Vec<&'static str> {
        let order = app.ordered().iter();
        order.map(|at| app.tabs[*at].slug()).collect()
    };
    let now = slugs(&app);
    // The overview, where the terminal begins, then the menu, then the rest.
    assert_eq!(&now[..3], ["overview", "sections", "media"]);
    assert!(network.iter().all(|off| !now.contains(off)), "{now:?}");
    assert_eq!(now.len(), all - network.len());
    let money = app.ordered()[1];
    assert_eq!(app.group_of(money), Some("Personal"));
    assert_eq!(app.group_of(app.ordered()[0]), None);
    // The next tab is the next of the menu, and what is off is passed by.
    app.update(key(KeyCode::Char(']')));
    assert_eq!(app.tab(), Tab::Section(0));
    app.update(key(KeyCode::Char(']')));
    assert_eq!(app.tab(), Tab::Module(Module::Media));
    for _ in 0..all {
        app.update(key(KeyCode::Char(']')));
        assert!(!network.contains(&app.tab().slug()), "{:?}", app.tab());
    }
    // Turned on again, its tabs are back, in its group.
    app.update(Msg::Menu(menu(true)));
    let back = slugs(&app);
    assert_eq!(back.len(), all);
    assert_eq!(&back[3..7], network);
    let infra = app.ordered()[3];
    assert_eq!(app.group_of(infra), Some("Network and security"));
}
