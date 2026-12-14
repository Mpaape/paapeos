//! The terminal interface's state and how it changes. No I/O: every key,
//! answer and tick is a [`Msg`], and [`App::update`] returns the
//! [`Effect`]s the runner carries out. Tests drive it directly.

use crate::args::module_command;
use crate::render::{self, Line, LineAction, Role};
use crate::text::clean;
use crate::Texts;
use paapeos_client::{RestartOutcome, WhoAmI};
use paapeos_core::model::{AuditOutcome, Module, WorkloadKind, WorkloadRef};
use paapeos_core::presentation::ui::Screen;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use std::collections::HashMap;
use std::time::Instant;

/// Which pane the arrow keys move in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// The list of modules.
    Sidebar,
    /// The open module's blocks.
    Panel,
}

/// One module's screen, as last loaded.
#[derive(Debug, Clone, Default)]
pub struct Page {
    /// The screen's title.
    pub title: String,
    /// Its blocks, as lines.
    pub lines: Vec<Line>,
    /// When it was loaded.
    pub loaded_at: Option<Instant>,
    /// The error of the last attempt, when it failed.
    pub error: Option<String>,
}

/// A restart waiting for a yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialog {
    /// The workload's kind.
    pub kind: WorkloadKind,
    /// The workload.
    pub workload: WorkloadRef,
}

impl Dialog {
    /// `Deployment web/site`.
    #[must_use]
    pub fn target(&self) -> String {
        format!("{} {}", self.kind, self.workload)
    }

    /// `web/deployment/site`, as `paapeos restart` takes it.
    #[must_use]
    pub fn cli_target(&self) -> String {
        format!(
            "{}/{}/{}",
            self.workload.namespace,
            self.kind.as_str().to_ascii_lowercase(),
            self.workload.name
        )
    }
}

/// Something that happened.
#[derive(Debug)]
pub enum Msg {
    /// A key was pressed.
    Key(KeyEvent),
    /// The mouse did something.
    Mouse(MouseEvent),
    /// A second went by, or the terminal was resized: draw again.
    Tick,
    /// Time to refresh the open module.
    Refresh,
    /// A module's screen arrived, or failed.
    Screen(Module, Result<Screen, String>),
    /// The server said who we are.
    Who(Result<WhoAmI, String>),
    /// A restart ended.
    Restarted(Dialog, Result<RestartOutcome, String>),
}

/// Something for the runner to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Leave.
    Quit,
    /// Load a module's screen.
    Load(Module),
    /// Ask who we are.
    Who,
    /// Restart a workload; the person already said yes.
    Restart(Dialog),
    /// Put this text on the clipboard.
    Copy(String),
}

/// Where things were drawn last, for the mouse.
#[derive(Debug, Clone, Default)]
pub struct HitAreas {
    /// The module list, inside its border; one row per module.
    pub sidebar: Option<Rect>,
    /// Each tab and its module index.
    pub tabs: Vec<(Rect, usize)>,
    /// The panel, inside its border.
    pub panel: Rect,
}

/// The whole state of the interface.
#[derive(Debug)]
pub struct App {
    /// The texts, in the chosen language.
    pub texts: Texts,
    /// The server's address, for the header.
    pub server: String,
    /// Every module, in sidebar order.
    pub modules: Vec<Module>,
    /// The open module, as an index of `modules`.
    pub selected: usize,
    /// Where the arrow keys move.
    pub focus: Focus,
    /// Every screen loaded so far.
    pub pages: HashMap<Module, Page>,
    /// The highlighted line of the panel, among the visible ones.
    pub cursor: usize,
    /// The first visible line of the panel; kept by the view.
    pub offset: usize,
    /// The filter: only lines holding it show.
    pub filter: String,
    /// Whether keys type into the filter.
    pub editing_filter: bool,
    /// Whether the help is open.
    pub help: bool,
    /// The restart waiting for a yes.
    pub dialog: Option<Dialog>,
    /// A message under the panel, and how it looks.
    pub status: Option<(String, Role)>,
    /// Who the server says we are.
    pub who: Option<String>,
    /// Modules being loaded.
    pub loading: Vec<Module>,
    /// Where things were drawn, for the mouse.
    pub hits: HitAreas,
}

impl App {
    /// A new interface on `first`.
    #[must_use]
    pub fn new(texts: Texts, server: String, first: Module) -> App {
        let modules = Module::ALL.to_vec();
        let selected = modules.iter().position(|m| *m == first).unwrap_or(0);
        App {
            texts,
            server,
            modules,
            selected,
            focus: Focus::Sidebar,
            pages: HashMap::new(),
            cursor: 0,
            offset: 0,
            filter: String::new(),
            editing_filter: false,
            help: false,
            dialog: None,
            status: None,
            who: None,
            loading: Vec::new(),
            hits: HitAreas::default(),
        }
    }

    /// What to do first: ask who we are and load the first module.
    pub fn start(&mut self) -> Vec<Effect> {
        let module = self.module();
        self.loading.push(module);
        vec![Effect::Who, Effect::Load(module)]
    }

    /// The open module.
    #[must_use]
    pub fn module(&self) -> Module {
        self.modules[self.selected]
    }

    /// The open module's page, if loaded.
    #[must_use]
    pub fn page(&self) -> Option<&Page> {
        self.pages.get(&self.module())
    }

    /// The lines of the panel after the filter; headings always stay, so a
    /// row keeps its table's title.
    #[must_use]
    pub fn visible(&self) -> Vec<&Line> {
        let Some(page) = self.page() else {
            return Vec::new();
        };
        let needle = self.filter.to_lowercase();
        page.lines
            .iter()
            .filter(|line| {
                needle.is_empty()
                    || line.plain().to_lowercase().contains(&needle)
                    || line.spans.first().is_some_and(|s| s.role == Role::Heading)
            })
            .collect()
    }

    /// The command line that shows what is highlighted.
    #[must_use]
    pub fn equivalent_command(&self) -> String {
        let current = self
            .visible()
            .get(self.cursor)
            .and_then(|line| line.action.clone());
        match current {
            Some(LineAction::Restart { kind, workload }) => {
                format!("paapeos restart {}", Dialog { kind, workload }.cli_target())
            }
            Some(LineAction::Open(module)) => format!("paapeos {}", module_command(module)),
            None => format!("paapeos {}", module_command(self.module())),
        }
    }

    fn select(&mut self, index: usize) -> Vec<Effect> {
        if index == self.selected && self.page().is_some() {
            return Vec::new();
        }
        self.selected = index;
        self.cursor = 0;
        self.offset = 0;
        self.filter.clear();
        if self.page().is_none() {
            self.load(self.module())
        } else {
            Vec::new()
        }
    }

    fn load(&mut self, module: Module) -> Vec<Effect> {
        if self.loading.contains(&module) {
            return Vec::new();
        }
        self.loading.push(module);
        vec![Effect::Load(module)]
    }

    fn step_module(&mut self, forward: bool) -> Vec<Effect> {
        let count = self.modules.len();
        let next = if forward {
            (self.selected + 1) % count
        } else {
            (self.selected + count - 1) % count
        };
        self.select(next)
    }

    fn move_cursor(&mut self, delta: isize) {
        let last = self.visible().len().saturating_sub(1);
        let target = self.cursor.saturating_add_signed(delta);
        self.cursor = target.min(last);
    }

    /// Changes the state for one message, and says what to do.
    pub fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Key(key) => self.key(key),
            Msg::Mouse(mouse) => self.mouse(mouse),
            Msg::Tick => Vec::new(),
            Msg::Refresh => self.load(self.module()),
            Msg::Screen(module, result) => {
                self.loading.retain(|m| *m != module);
                let page = self.pages.entry(module).or_default();
                match result {
                    Ok(screen) => {
                        page.title = clean(&screen.title);
                        page.lines = render::blocks(&screen.blocks);
                        page.loaded_at = Some(Instant::now());
                        page.error = None;
                    }
                    Err(error) => {
                        let text = self.texts.fill("tui.failed", &[("error", &clean(&error))]);
                        page.error = Some(error);
                        self.status = Some((text, Role::Bad));
                    }
                }
                let last = self.visible().len().saturating_sub(1);
                self.cursor = self.cursor.min(last);
                Vec::new()
            }
            Msg::Who(result) => {
                self.who = Some(match result {
                    Ok(me) => match (me.name, me.role) {
                        (Some(name), Some(role)) => format!("{name} · {role}"),
                        (Some(name), None) => name,
                        _ => self.texts.t("cli.anonymous"),
                    },
                    Err(error) => format!("✖ {}", clean(&error)),
                });
                Vec::new()
            }
            Msg::Restarted(dialog, result) => {
                self.status = Some(match result {
                    Ok(outcome) => {
                        let key = format!("cli.outcome.{}", outcome.event.outcome.slug());
                        let mut text = format!("{}: {}", self.texts.t(&key), dialog.target());
                        let role = match &outcome.event.outcome {
                            AuditOutcome::Refused(reason) | AuditOutcome::Failed(reason) => {
                                text = format!("✖ {text} · {}", clean(reason));
                                Role::Bad
                            }
                            _ => {
                                text = format!("● {text}");
                                Role::Good
                            }
                        };
                        (text, role)
                    }
                    Err(error) => (format!("✖ {}", clean(&error)), Role::Bad),
                });
                self.load(self.module())
            }
        }
    }

    fn key(&mut self, key: KeyEvent) -> Vec<Effect> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && matches!(key.code, KeyCode::Char('c' | 'C')) {
            return vec![Effect::Quit];
        }
        if let Some(dialog) = self.dialog.clone() {
            match key.code {
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                    self.dialog = None;
                    let text = self
                        .texts
                        .fill("tui.restarting", &[("target", &dialog.target())]);
                    self.status = Some((text, Role::Muted));
                    return vec![Effect::Restart(dialog)];
                }
                KeyCode::Char('n' | 'N' | 'q') | KeyCode::Esc => {
                    self.dialog = None;
                    self.status = Some((self.texts.t("cli.cancelled"), Role::Muted));
                }
                _ => {}
            }
            return Vec::new();
        }
        if self.help {
            self.help = false;
            return if key.code == KeyCode::Char('q') && !ctrl {
                vec![Effect::Quit]
            } else {
                Vec::new()
            };
        }
        if self.editing_filter {
            match key.code {
                KeyCode::Esc => {
                    self.filter.clear();
                    self.editing_filter = false;
                }
                KeyCode::Enter => self.editing_filter = false,
                KeyCode::Backspace => {
                    self.filter.pop();
                }
                KeyCode::Char(c) if !ctrl && !c.is_control() => self.filter.push(c),
                _ => {}
            }
            self.cursor = 0;
            self.offset = 0;
            return Vec::new();
        }
        match key.code {
            KeyCode::Char('q') => return vec![Effect::Quit],
            KeyCode::Esc => {
                if self.filter.is_empty() {
                    return vec![Effect::Quit];
                }
                self.filter.clear();
                self.cursor = 0;
            }
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('/') => {
                self.editing_filter = true;
                self.focus = Focus::Panel;
            }
            KeyCode::Char('r') => return self.load(self.module()),
            KeyCode::Char('R') => {
                let mut effects = vec![Effect::Who];
                for module in self.modules.clone() {
                    if module == self.module() || self.pages.contains_key(&module) {
                        effects.extend(self.load(module));
                    }
                }
                return effects;
            }
            KeyCode::Char('y') => return vec![Effect::Copy(self.equivalent_command())],
            KeyCode::Tab => return self.step_module(true),
            KeyCode::BackTab => return self.step_module(false),
            KeyCode::Left | KeyCode::Char('h') => self.focus = Focus::Sidebar,
            KeyCode::Right | KeyCode::Char('l') => self.focus = Focus::Panel,
            KeyCode::Up | KeyCode::Char('k') => match self.focus {
                Focus::Sidebar => return self.step_module(false),
                Focus::Panel => self.move_cursor(-1),
            },
            KeyCode::Down | KeyCode::Char('j') => match self.focus {
                Focus::Sidebar => return self.step_module(true),
                Focus::Panel => self.move_cursor(1),
            },
            KeyCode::PageUp => self.move_cursor(-10),
            KeyCode::PageDown => self.move_cursor(10),
            KeyCode::Home | KeyCode::Char('g') => self.cursor = 0,
            KeyCode::End | KeyCode::Char('G') => self.move_cursor(isize::MAX),
            KeyCode::Enter => return self.enter(),
            _ => {}
        }
        Vec::new()
    }

    fn enter(&mut self) -> Vec<Effect> {
        if self.focus == Focus::Sidebar {
            self.focus = Focus::Panel;
            return Vec::new();
        }
        let action = self
            .visible()
            .get(self.cursor)
            .and_then(|line| line.action.clone());
        match action {
            Some(LineAction::Restart { kind, workload }) => {
                self.dialog = Some(Dialog { kind, workload });
                Vec::new()
            }
            Some(LineAction::Open(module)) => {
                let index = self.modules.iter().position(|m| *m == module).unwrap_or(0);
                self.select(index)
            }
            None => Vec::new(),
        }
    }

    fn mouse(&mut self, mouse: MouseEvent) -> Vec<Effect> {
        let at = Position::new(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(sidebar) = self.hits.sidebar.filter(|r| r.contains(at)) {
                    let index = usize::from(at.y - sidebar.y);
                    if index < self.modules.len() {
                        self.focus = Focus::Sidebar;
                        return self.select(index);
                    }
                }
                if let Some(index) = self
                    .hits
                    .tabs
                    .iter()
                    .find(|(rect, _)| rect.contains(at))
                    .map(|(_, index)| *index)
                {
                    return self.select(index);
                }
                if self.hits.panel.contains(at) {
                    self.focus = Focus::Panel;
                    let row = usize::from(at.y - self.hits.panel.y);
                    let last = self.visible().len().saturating_sub(1);
                    self.cursor = (self.offset + row).min(last);
                }
            }
            MouseEventKind::ScrollDown => self.move_cursor(3),
            MouseEventKind::ScrollUp => self.move_cursor(-3),
            _ => {}
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
                            command: Command::RestartWorkload {
                                kind: WorkloadKind::Deployment,
                                namespace: "web".into(),
                                name: "site".into(),
                            },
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
            Module::Infra,
        );
        assert_eq!(app.start(), vec![Effect::Who, Effect::Load(Module::Infra)]);
        app.update(Msg::Screen(Module::Infra, Ok(infra())));
        app
    }

    #[test]
    fn quitting_keys() {
        for code in [KeyCode::Char('q'), KeyCode::Esc] {
            assert_eq!(app().update(key(code)), vec![Effect::Quit]);
        }
        let ctrl_c = Msg::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert_eq!(app().update(ctrl_c), vec![Effect::Quit]);
    }

    #[test]
    fn tab_and_arrows_change_modules_and_load_them_once() {
        let mut app = app();
        assert_eq!(
            app.update(key(KeyCode::Tab)),
            vec![Effect::Load(Module::Storage)]
        );
        assert_eq!(app.module(), Module::Storage);
        assert_eq!(app.update(key(KeyCode::BackTab)), Vec::new());
        assert_eq!(app.module(), Module::Infra);
        assert_eq!(app.update(key(KeyCode::Char('j'))), Vec::new());
        assert_eq!(
            app.module(),
            Module::Storage,
            "still loading, not asked again"
        );
    }

    #[test]
    fn enter_on_a_restart_row_asks_first_and_y_confirms() {
        let mut app = app();
        app.update(key(KeyCode::Enter));
        assert_eq!(app.focus, Focus::Panel);
        // The panel starts with the table's title, then its heading row.
        app.update(key(KeyCode::Down));
        app.update(key(KeyCode::Down));
        assert_eq!(
            app.equivalent_command(),
            "paapeos restart web/deployment/site"
        );
        assert!(app.update(key(KeyCode::Enter)).is_empty());
        let dialog = app.dialog.clone().expect("a dialog");
        assert_eq!(dialog.target(), "Deployment web/site");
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
            kind: WorkloadKind::Deployment,
            workload: WorkloadRef {
                namespace: "web".into(),
                name: "site".into(),
            },
        });
        assert!(app.update(key(KeyCode::Esc)).is_empty());
        assert!(app.dialog.is_none());
    }

    #[test]
    fn the_filter_keeps_matching_rows_and_headings_and_q_types() {
        let mut app = app();
        app.update(key(KeyCode::Char('/')));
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
            vec![Effect::Copy("paapeos infra".into())]
        );
        assert_eq!(
            app.update(key(KeyCode::Char('r'))),
            vec![Effect::Load(Module::Infra)]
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
        app.update(Msg::Screen(Module::Infra, Err("timed out".into())));
        assert!(!app.page().unwrap().lines.is_empty());
        let (text, role) = app.status.clone().unwrap();
        assert!(text.contains("timed out"));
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
}
