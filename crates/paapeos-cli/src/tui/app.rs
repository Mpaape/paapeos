//! The terminal interface's state and how it changes. No I/O: every key,
//! answer and tick is a [`Msg`], and [`App::update`] returns the
//! [`Effect`]s the runner carries out. Tests drive it directly.

use crate::args::module_command;
use crate::failure::{told, Told};
use crate::pool::{self, PoolData, TaskData};
use crate::render::{self, Line, LineAction, Role};
use crate::text::clean;
use crate::Texts;
use paapeos_client::{ClientError, RestartOutcome, WhoAmI};
use paapeos_core::api::pool::MachineView;
use paapeos_core::model::{AuditOutcome, Module, WorkloadKind, WorkloadRef};
use paapeos_core::pool::{MachineId, TaskId};
use paapeos_core::presentation::ui::{Block, Screen, Target};
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use std::collections::HashMap;
use std::time::Instant;

/// How many chunks of a task's output its view keeps: its end.
pub const OUTPUT_CHUNKS: usize = 200;

/// How many of the newest tasks the Pool tab lists.
pub const POOL_TASKS: usize = 50;

/// A place in the sidebar: a module whose screen the server draws, or the
/// machine pool, drawn here from the pool's JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    /// A module.
    Module(Module),
    /// The machine pool: machines, their load, and tasks.
    Pool,
    /// A declared section, as an index of [`App::sections`]: what it
    /// shows (finance...), then its apps.
    Section(u8),
    /// A place with a screen of its own that is not a module (ADR 26).
    Place(Place),
    /// The Studio (ADR 29): the caller's photos, images, videos and builds.
    Studio,
    /// The settings (ADR 30): every part, one after the other.
    Settings,
}

/// A place with a screen of its own that is not a module: what a declared
/// section shows (ADR 26). Each reads its screen from the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    /// The smart home.
    Home,
    /// The reader's own messages.
    Messages,
    /// The game libraries.
    Games,
    /// The reader's own study decks.
    Study,
    /// The reader's own folders and the shared ones (ADR 36).
    Files,
    /// Updates of the lab (ADR 34).
    Updates,
    /// The projects (ADR 37).
    Projects,
}

impl Place {
    /// Every place, in sidebar order, after the modules.
    pub const ALL: [Place; 7] = [
        Place::Home,
        Place::Messages,
        Place::Games,
        Place::Study,
        Place::Files,
        Place::Updates,
        Place::Projects,
    ];

    /// Its slug, as `paapeos tui` takes it, and its command.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Place::Home => "home",
            Place::Messages => "messages",
            Place::Games => "games",
            Place::Study => "study",
            Place::Files => "files",
            Place::Updates => "updates",
            Place::Projects => "projects",
        }
    }

    /// The text key of its name.
    #[must_use]
    pub fn name_key(self) -> &'static str {
        match self {
            Place::Home => "home.title",
            Place::Messages => "messages.title",
            Place::Games => "games.title",
            Place::Study => "study.title",
            Place::Files => "files.title",
            Place::Updates => "updates.title",
            Place::Projects => "projects.title",
        }
    }

    /// Where the server serves its screen.
    #[must_use]
    pub fn ui_path(self) -> &'static str {
        match self {
            Place::Home => "api/v1/home/ui",
            Place::Messages => "api/v1/messages/ui",
            Place::Games => "api/v1/games/ui",
            Place::Study => "api/v1/study/ui",
            Place::Files => "api/v1/files/ui",
            Place::Updates => "api/v1/updates/ui",
            Place::Projects => "api/v1/projects/ui",
        }
    }
}

impl Tab {
    /// Every tab, in sidebar order: the modules, with the pool where the
    /// navigation lists it, or last when it does not.
    #[must_use]
    pub fn all() -> Vec<Tab> {
        let mut tabs: Vec<Tab> = Module::ALL.iter().map(|module| Tab::of(*module)).collect();
        if !tabs.contains(&Tab::Pool) {
            tabs.push(Tab::Pool);
        }
        tabs.extend(Place::ALL.iter().map(|place| Tab::Place(*place)));
        tabs.push(Tab::Studio);
        tabs.push(Tab::Settings);
        tabs
    }

    /// A module's tab. The pool is drawn here from its JSON, which carries
    /// what the panel needs to open a task or a machine, whether or not the
    /// server draws a screen of its own for it.
    #[must_use]
    pub fn of(module: Module) -> Tab {
        if module.slug() == POOL {
            Tab::Pool
        } else {
            Tab::Module(module)
        }
    }

    /// The tab of a slug: a module's, or `pool`.
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<Tab> {
        if slug == POOL {
            Some(Tab::Pool)
        } else if let Some(place) = Place::ALL.iter().find(|place| place.slug() == slug) {
            Some(Tab::Place(*place))
        } else if slug == STUDIO {
            Some(Tab::Studio)
        } else if slug == SETTINGS {
            Some(Tab::Settings)
        } else {
            Module::from_slug(slug).map(Tab::of)
        }
    }

    /// Its slug, as `paapeos tui` takes it.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Tab::Module(module) => module.slug(),
            Tab::Pool => POOL,
            Tab::Section(_) => "sections",
            Tab::Place(place) => place.slug(),
            Tab::Studio => STUDIO,
            Tab::Settings => SETTINGS,
        }
    }

    /// The text key of its name.
    #[must_use]
    pub fn name_key(self) -> String {
        match self {
            Tab::Module(module) => format!("nav.{}", module.slug()),
            Tab::Pool => "tui.pool".into(),
            Tab::Section(_) => "cli.sections.title".into(),
            Tab::Place(place) => place.name_key().into(),
            Tab::Studio => "studio.title".into(),
            Tab::Settings => "settings.title".into(),
        }
    }

    /// What the panel shows when the tab opens.
    #[must_use]
    pub fn view(self) -> View {
        match self {
            Tab::Module(module) => View::Module(module),
            Tab::Pool => View::Pool,
            Tab::Section(index) => View::Section(index),
            Tab::Place(place) => View::Place(place),
            Tab::Studio => View::Studio,
            Tab::Settings => View::Settings,
        }
    }
}

/// The slug of the pool's tab.
const POOL: &str = "pool";
/// The slug of the Studio's tab.
const STUDIO: &str = "studio";
/// The slug of the settings' tab.
const SETTINGS: &str = "settings";

/// What the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    /// A module's screen.
    Module(Module),
    /// The pool: machines and the newest tasks.
    Pool,
    /// The Studio's screen.
    Studio,
    /// The settings' parts.
    Settings,
    /// One task, its attempts, why, and the end of its output.
    Task(TaskId),
    /// One machine of the pool.
    Machine(MachineId),
    /// A declared section, as an index of [`App::sections`].
    Section(u8),
    /// A place's screen.
    Place(Place),
    /// A conversation, a deck or a review opened from a tab, as an index of
    /// [`App::opened`].
    Opened(u8),
}

impl View {
    /// Its name in a report (ADR 60): never which task or machine.
    #[must_use]
    pub fn place(self) -> &'static str {
        match self {
            View::Module(module) => module.slug(),
            View::Pool => POOL,
            View::Studio => STUDIO,
            View::Settings => SETTINGS,
            View::Task(_) => "task",
            View::Machine(_) => "machine",
            View::Section(_) => "section",
            View::Place(place) => place.slug(),
            View::Opened(_) => "opened",
        }
    }

    /// The command line that shows the same.
    #[must_use]
    pub fn command(self) -> String {
        match self {
            View::Module(module) => format!("paapeos {}", module_command(module)),
            View::Pool => "paapeos pool".into(),
            View::Studio => "paapeos studio".into(),
            View::Settings => "paapeos settings show".into(),
            View::Task(id) => format!("paapeos tasks show {id}"),
            View::Machine(id) => format!("paapeos pool show {id}"),
            View::Section(_) => "paapeos sections".into(),
            View::Place(place) => format!("paapeos {}", place.slug()),
            // The interface knows which place; see `equivalent_command`.
            View::Opened(_) => "paapeos open".into(),
        }
    }
}

/// Which pane the arrow keys move in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// The list of modules.
    Sidebar,
    /// The open module's blocks.
    Panel,
}

/// One view's lines, as last loaded.
#[derive(Debug, Clone, Default)]
pub struct Page {
    /// The title.
    pub title: String,
    /// Its blocks, as lines.
    pub lines: Vec<Line>,
    /// When it was loaded.
    pub loaded_at: Option<Instant>,
    /// What the last attempt says, when it failed.
    pub error: Option<Told>,
    /// How `lines` were wrapped, in an opened place; the tabs draw theirs
    /// as they are.
    pub wrapped: Option<Wrapped>,
    /// The places of the app it is a screen of (ADR 87), in order: `1` to
    /// `4` open them.
    pub places: Vec<Target>,
}

/// The lines of an opened place before they were wrapped to the panel, to
/// wrap them again when it is resized.
#[derive(Debug, Clone, Default)]
pub struct Wrapped {
    /// The lines as they arrived.
    whole: Vec<Line>,
    /// Which of them each row is of.
    of: Vec<usize>,
    /// The columns they were wrapped to; 0 before anything was drawn.
    columns: usize,
}

impl Wrapped {
    /// The rows `whole` takes, and how they were made.
    fn new(whole: Vec<Line>, columns: usize) -> (Vec<Line>, Wrapped) {
        let (mut rows, mut of) = (Vec::new(), Vec::new());
        for (index, line) in whole.iter().enumerate() {
            let made = render::wrap(line, columns);
            of.extend(std::iter::repeat_n(index, made.len()));
            rows.extend(made);
        }
        let wrapped = Wrapped { whole, of, columns };
        (rows, wrapped)
    }
}

/// One place of the stack opened over a tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    /// The place.
    pub target: Target,
    /// The highlight, the scroll and the filter of what it was opened from.
    back: (usize, usize, String),
}

/// The command line that shows a place. Its ids come from a provider, so
/// they are cleaned, and quoted when a shell would read them as more than
/// one plain word.
fn place_command(target: &Target) -> String {
    let word = |text: &str| {
        let text = clean(text);
        let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':');
        if !text.is_empty() && text.bytes().all(plain) {
            text
        } else {
            crate::shell::quote(&text)
        }
    };
    match target {
        Target::AppScreen { .. } | Target::Machine { .. } => render::open_command(target),
        Target::Updates => "paapeos updates".to_string(),
        Target::Conversation {
            inbox,
            conversation,
        } => format!(
            "paapeos messages show {} {}",
            word(inbox),
            word(conversation)
        ),
        Target::StudyDeck { deck } => format!("paapeos study cards {deck}"),
        Target::StudyReview { deck, .. } => format!("paapeos study review {deck}"),
        Target::Converter { .. } => "paapeos games".to_string(),
        Target::GamePlay { game, computer } => {
            let mut command = format!("paapeos actions run gaming_play game={}", word(game));
            if let Some(computer) = computer {
                command.push_str(&format!(" computer={}", word(computer)));
            }
            command
        }
        Target::GameSend { source, game, app } => {
            let mut command = format!("paapeos actions run games_send source={source}");
            if let Some(game) = game {
                command.push_str(&format!(" game={game}"));
            }
            if let Some(app) = app {
                command.push_str(&format!(" app={app}"));
            }
            format!("{command} television=ID")
        }
        Target::GameLibrary {
            search,
            platform,
            favourites,
            playable,
            offset,
        } => {
            let mut command = "paapeos games".to_string();
            if let Some(search) = search {
                command.push_str(&format!(" --search {}", word(search)));
            }
            if let Some(platform) = platform {
                command.push_str(&format!(" --platform {}", word(platform)));
            }
            if *favourites {
                command.push_str(" --favourites");
            }
            if *playable {
                command.push_str(" --playable");
            }
            if let Some(offset) = offset.filter(|offset| *offset > 0) {
                command.push_str(&format!(" --offset {offset}"));
            }
            // Without a filter or a page, `paapeos games` is the section.
            if command == "paapeos games" {
                command.push_str(" --offset 0");
            }
            command
        }
        _ => View::Opened(0).command(),
    }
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
    /// `service cluster/web/site`.
    #[must_use]
    pub fn target(&self) -> String {
        format!("{} {}", self.kind, self.workload)
    }

    /// `cluster/web/service/site`, as `paapeos restart` takes it.
    #[must_use]
    pub fn cli_target(&self) -> String {
        crate::args::Target {
            kind: self.kind,
            workload: self.workload.clone(),
        }
        .to_string()
    }
}

/// A call of the action catalog from a screen, waiting for a yes or on
/// its way (ADR 32).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    /// What the button says.
    pub label: String,
    /// The command, in JSON, as the screen gave it.
    pub command: serde_json::Value,
    /// The question to ask first, when it asks one.
    pub confirm: Option<String>,
    /// The tab and the opened place it was pressed on: the place it leads
    /// to opens only while the person is still there.
    pub from: (Tab, Option<Target>),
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
    /// Time to refresh what the panel shows.
    Refresh,
    /// A module's screen arrived, or failed.
    Screen(Module, Result<Screen, ClientError>),
    /// A place's screen arrived, or failed.
    Place(Place, Result<Screen, ClientError>),
    /// The pool's machines and tasks arrived, or failed.
    Pool(Result<PoolData, ClientError>),
    /// The Studio's screen arrived, or failed.
    Studio(Result<Screen, ClientError>),
    /// The settings' screens arrived, or failed.
    Settings(Result<Screen, ClientError>),
    /// A task arrived, or failed.
    Task(TaskId, Result<Box<TaskData>, ClientError>),
    /// A machine arrived, with when it was read (seconds since 1970, by
    /// this computer's clock), or failed.
    Machine(MachineId, Result<(Box<MachineView>, u64), ClientError>),
    /// The server said who we are.
    Who(Result<WhoAmI, String>),
    /// A restart ended.
    Restarted(Dialog, Result<RestartOutcome, String>),
    /// The declared sections the server lets us see, as id and name.
    Sections(Result<Vec<(String, String)>, String>),
    /// A section's screen arrived, or failed.
    SectionScreen(u8, Result<Screen, ClientError>),
    /// A call ended: done, or the sentence the server answered with.
    Called(Call, Result<Option<String>, String>),
    /// The screen of an opened place arrived, or failed: its index in
    /// [`App::opened`] and the place asked for.
    Opened(u8, Target, Result<Screen, ClientError>),
}

/// Something for the runner to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Leave.
    Quit,
    /// Load what a view shows.
    Load(View),
    /// Ask who we are.
    Who,
    /// Ask which declared sections there are.
    Sections,
    /// Restart a workload; the person already said yes.
    Restart(Dialog),
    /// Run a call of the catalog; the person pressed it, and said yes when
    /// it asked.
    Call(Call),
    /// Put this text on the clipboard.
    Copy(String),
    /// Keep the theme of this name.
    SaveTheme(String),
}

/// Where things were drawn last, for the mouse.
#[derive(Debug, Clone, Default)]
pub struct HitAreas {
    /// The tab list, inside its border; one row per tab.
    pub sidebar: Option<Rect>,
    /// Each tab and its index.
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
    /// Every tab, in sidebar order.
    pub tabs: Vec<Tab>,
    /// The open tab, as an index of `tabs`.
    pub selected: usize,
    /// A task or a machine opened from the Pool tab, or the last of
    /// [`App::opened`], shown instead of the tab.
    pub detail: Option<View>,
    /// The places opened over the tab, the one shown last.
    pub opened: Vec<Opened>,
    /// Where the arrow keys move.
    pub focus: Focus,
    /// Every view loaded so far.
    pub pages: HashMap<View, Page>,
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
    /// Whether what failed is open: what to do about it and the cause.
    pub failure: bool,
    /// The restart waiting for a yes.
    pub dialog: Option<Dialog>,
    /// A call that asks a question, waiting for a yes.
    pub asking: Option<Call>,
    /// Whether a call or a restart was sent and has not answered yet: until
    /// it does, no button sends anything.
    pub sending: bool,
    /// Every theme, paapeOS's own look first.
    pub themes: Vec<crate::themes::Entry>,
    /// The theme drawn now, as an index of `themes`.
    pub theme: usize,
    /// The list of themes is open; holds the theme to go back to.
    pub choosing_theme: Option<usize>,
    /// A message under the panel, and how it looks.
    pub status: Option<(String, Role)>,
    /// Who the server says we are.
    pub who: Option<String>,
    /// Views being loaded.
    pub loading: Vec<View>,
    /// The columns the panel has for text, as last drawn; 0 before that.
    columns: usize,
    /// Where things were drawn, for the mouse.
    pub hits: HitAreas,
    /// The declared sections, as id and name, in the order the server
    /// lists them; [`Tab::Section`] holds an index of it.
    pub sections: Vec<(String, String)>,
}

impl App {
    /// A new interface on `first`.
    #[must_use]
    pub fn new(texts: Texts, server: String, first: Tab) -> App {
        let tabs = Tab::all();
        let selected = tabs.iter().position(|tab| *tab == first).unwrap_or(0);
        App {
            texts,
            server,
            tabs,
            selected,
            detail: None,
            opened: Vec::new(),
            focus: Focus::Sidebar,
            pages: HashMap::new(),
            cursor: 0,
            offset: 0,
            filter: String::new(),
            editing_filter: false,
            help: false,
            failure: false,
            dialog: None,
            asking: None,
            sending: false,
            themes: Vec::new(),
            theme: 0,
            choosing_theme: None,
            status: None,
            who: None,
            loading: Vec::new(),
            columns: 0,
            hits: HitAreas::default(),
            sections: Vec::new(),
        }
    }

    /// What to do first: ask who we are and load the first tab.
    pub fn start(&mut self) -> Vec<Effect> {
        let view = self.view();
        self.loading.push(view);
        vec![Effect::Who, Effect::Load(view)]
    }

    /// The open tab.
    #[must_use]
    pub fn tab(&self) -> Tab {
        self.tabs[self.selected]
    }

    /// What the panel shows: a task or machine opened from the Pool tab,
    /// else the open tab.
    #[must_use]
    pub fn view(&self) -> View {
        self.detail.unwrap_or_else(|| self.tab().view())
    }

    /// The name of a tab, translated.
    #[must_use]
    pub fn tab_name(&self, index: usize) -> String {
        match self.tabs[index] {
            Tab::Section(section) => self
                .sections
                .get(usize::from(section))
                .map(|(_, name)| clean(name))
                .unwrap_or_default(),
            tab => self.texts.t(&tab.name_key()),
        }
    }

    /// The id of the section a view shows, when it shows one.
    #[must_use]
    pub fn section_id(&self, view: View) -> Option<String> {
        match view {
            View::Section(index) => self
                .sections
                .get(usize::from(index))
                .map(|(id, _)| id.clone()),
            _ => None,
        }
    }

    /// What the panel shows, if loaded.
    #[must_use]
    pub fn page(&self) -> Option<&Page> {
        self.pages.get(&self.view())
    }

    /// The lines of the panel after the filter; headings always stay, so a
    /// row keeps its table's title.
    #[must_use]
    pub fn visible(&self) -> Vec<&Line> {
        self.shown().map(|(_, line)| line).collect()
    }

    /// The same with the place of each among the page's lines.
    fn shown(&self) -> impl Iterator<Item = (usize, &Line)> {
        let needle = self.filter.to_lowercase();
        let lines = self.page().map_or(&[][..], |page| &page.lines);
        lines.iter().enumerate().filter(move |(_, line)| {
            needle.is_empty()
                || line.plain().to_lowercase().contains(&needle)
                || line.spans.first().is_some_and(|s| s.role == Role::Heading)
        })
    }

    /// Wraps the lines of an opened place to a panel `columns` wide, when
    /// they were wrapped to another. The highlight stays on the line it was
    /// on, and as far down the panel.
    pub fn fit(&mut self, columns: usize) {
        self.columns = columns;
        let view = self.view();
        let Some(page) = self.pages.get(&view) else {
            return;
        };
        let Some(wrapped) = page.wrapped.as_ref().filter(|w| w.columns != columns) else {
            return;
        };
        // The line under the highlight, and which of its rows.
        let here = self.shown().nth(self.cursor).map(|(row, _)| {
            let line = wrapped.of[row];
            let first = wrapped.of.partition_point(|of| *of < line);
            (line, row - first)
        });
        let (lines, wrapped) = Wrapped::new(wrapped.whole.clone(), columns);
        let to = here.map(|(line, nth)| {
            let first = wrapped.of.partition_point(|of| *of < line);
            let after = wrapped.of.partition_point(|of| *of <= line);
            (first + nth).min(after.saturating_sub(1))
        });
        if let Some(page) = self.pages.get_mut(&view) {
            page.lines = lines;
            page.wrapped = Some(wrapped);
        }
        if let Some(to) = to {
            let down = self.cursor.saturating_sub(self.offset);
            // Past what the filter left out, the one before it.
            let kept = self.shown().take_while(|(row, _)| *row <= to).count();
            self.cursor = kept.saturating_sub(1);
            self.offset = self.cursor.saturating_sub(down);
        }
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
            Some(LineAction::Open(module)) => View::Module(module).command(),
            Some(LineAction::Task(id)) => View::Task(id).command(),
            Some(LineAction::Machine(id)) => View::Machine(id).command(),
            Some(LineAction::Place(target)) => place_command(&target),
            Some(LineAction::Call { command, .. }) => {
                let id = command["id"].as_str().unwrap_or_default();
                let arguments = command
                    .get("arguments")
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "{}".into());
                format!("paapeos actions run {id} --arguments '{arguments}'")
            }
            None => match (self.section_id(self.view()), self.opened.last()) {
                (Some(id), _) => format!("paapeos sections {id}"),
                (None, Some(opened)) => place_command(&opened.target),
                (None, None) => self.view().command(),
            },
        }
    }

    fn reset_panel(&mut self) {
        self.cursor = 0;
        self.offset = 0;
        self.filter.clear();
    }

    fn select(&mut self, index: usize) -> Vec<Effect> {
        if index == self.selected && self.detail.is_none() && self.page().is_some() {
            return Vec::new();
        }
        self.selected = index;
        self.detail = None;
        self.drop_places(0);
        self.reset_panel();
        if self.page().is_none() {
            self.load(self.view())
        } else {
            Vec::new()
        }
    }

    /// Opens a task or a machine over the Pool tab, and loads it afresh.
    fn open_detail(&mut self, view: View) -> Vec<Effect> {
        self.detail = Some(view);
        self.focus = Focus::Panel;
        self.reset_panel();
        self.load(view)
    }

    /// The place shown, when one is opened over the tab.
    #[must_use]
    pub fn opened_target(&self, view: View) -> Option<Target> {
        match view {
            View::Opened(index) => self
                .opened
                .get(usize::from(index))
                .map(|opened| opened.target.clone()),
            _ => None,
        }
    }

    /// Forgets the places above the first `keep`, with what they loaded, and
    /// says where the highlight was on the one now on top.
    fn drop_places(&mut self, keep: usize) -> Option<(usize, usize, String)> {
        let back = self.opened.get(keep).map(|opened| opened.back.clone());
        for index in keep..self.opened.len() {
            self.forget(index);
        }
        self.opened.truncate(keep);
        back
    }

    fn forget(&mut self, index: usize) {
        if let Ok(index) = u8::try_from(index) {
            self.pages.remove(&View::Opened(index));
            self.loading.retain(|view| *view != View::Opened(index));
        }
    }

    fn restore(&mut self, (cursor, offset, filter): (usize, usize, String)) {
        self.cursor = cursor;
        self.offset = offset;
        self.filter = filter;
    }

    /// Shows a place and loads it afresh. One already in the stack is gone
    /// back to; the next card of a review takes the card's place; any other
    /// goes on top.
    fn go_to(&mut self, target: Target) -> Vec<Effect> {
        let here = (self.cursor, self.offset, self.filter.clone());
        let found = self.opened.iter().position(|o| o.target == target);
        let next_card = self
            .opened
            .last()
            .is_some_and(|top| match (&top.target, &target) {
                (Target::StudyReview { deck, .. }, Target::StudyReview { deck: next, .. }) => {
                    deck == next
                }
                _ => false,
            });
        let (index, back) = if let Some(index) = found {
            let back = self.drop_places(index + 1);
            // The same place again, as after a call: the highlight stays.
            (index, Some(back.unwrap_or_else(|| here.clone())))
        } else if next_card {
            let index = self.opened.len() - 1;
            self.forget(index);
            self.opened[index].target = target.clone();
            (index, None)
        } else {
            (self.opened.len(), None)
        };
        let Ok(number) = u8::try_from(index) else {
            return Vec::new();
        };
        if index == self.opened.len() {
            self.opened.push(Opened { target, back: here });
        }
        let view = View::Opened(number);
        self.loading.retain(|v| *v != view);
        let effects = self.open_detail(view);
        if let Some(back) = back {
            self.restore(back);
        }
        effects
    }

    /// Shows the `nth` place of the app whose screen is open, in the place
    /// of whatever is open of that app.
    fn turn_to(&mut self, nth: usize) -> Vec<Effect> {
        let Some(target) = self.page().and_then(|page| page.places.get(nth)).cloned() else {
            return Vec::new();
        };
        let of = |target: &Target| match target {
            Target::AppScreen { app, .. } => Some(app.clone()),
            _ => None,
        };
        let same = |opened: &Opened| of(&opened.target) == of(&target);
        let below = self.opened.iter().rev().take_while(|one| same(one)).count();
        let Some(index) = self.opened.len().checked_sub(below.max(1)) else {
            return Vec::new();
        };
        let Ok(number) = u8::try_from(index) else {
            return Vec::new();
        };
        self.drop_places(index + 1);
        self.forget(index);
        self.opened[index].target = target;
        self.open_detail(View::Opened(number))
    }

    /// Keeps an opened place's screen, unless the person has left it.
    fn place_arrived(&mut self, index: u8, target: &Target, result: Result<Screen, ClientError>) {
        let view = View::Opened(index);
        if self.opened_target(view).as_ref() != Some(target) {
            return;
        }
        let known = self.pages.get(&view);
        let first = known.is_none_or(|p| p.loaded_at.is_none());
        // One under another keeps its rows, which the highlight to go back
        // to counts, until it is drawn again.
        let columns = known
            .and_then(|page| page.wrapped.as_ref())
            .map_or(self.columns, |wrapped| wrapped.columns);
        let mut wrapped = None;
        let mut places = Vec::new();
        let result = result.map(|screen| {
            if let Some(Block::Places { places: links, .. }) = screen.blocks.first() {
                places.extend(links.iter().map(|link| link.target.clone()));
            }
            let blocks = render::one_button_a_line(screen.blocks);
            let (rows, how) = Wrapped::new(render::blocks_said(&blocks, &self.texts), columns);
            wrapped = Some(how);
            (clean(&screen.title), rows)
        });
        self.loaded(view, result);
        if let Some(page) = self.pages.get_mut(&view).filter(|_| wrapped.is_some()) {
            page.wrapped = wrapped;
            page.places = places;
        }
        // A card's front, or the end of a review: the highlight starts on
        // the way on. Never on an answer, where it would be on a grade.
        let front = matches!(target, Target::StudyReview { card: None, .. });
        if first && front && self.view() == view {
            let on = self.visible().iter().position(|line| line.action.is_some());
            self.cursor = on.unwrap_or(0);
        }
    }

    /// Back from a task or a machine to the Pool tab, or from an opened
    /// place to the one under it, the highlight where it was.
    fn close_detail(&mut self) -> Vec<Effect> {
        if let Some(View::Opened(index)) = self.detail {
            let back = self.drop_places(usize::from(index));
            self.detail = index.checked_sub(1).map(View::Opened);
            if let Some(back) = back {
                self.restore(back);
            }
            // What was done above may have changed it.
            return self.load(self.view());
        }
        self.detail = None;
        self.reset_panel();
        if self.page().is_none() {
            self.load(self.view())
        } else {
            Vec::new()
        }
    }

    fn load(&mut self, view: View) -> Vec<Effect> {
        if self.loading.contains(&view) {
            return Vec::new();
        }
        self.loading.push(view);
        vec![Effect::Load(view)]
    }

    fn step_tab(&mut self, forward: bool) -> Vec<Effect> {
        let count = self.tabs.len();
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

    /// Keeps what a view loaded, or why it failed (the old lines stay).
    fn loaded(&mut self, view: View, result: Result<(String, Vec<Line>), ClientError>) {
        self.loading.retain(|v| *v != view);
        let shown = self.view() == view;
        let page = self.pages.entry(view).or_default();
        match result {
            Ok((title, lines)) => {
                page.title = title;
                page.lines = lines;
                page.loaded_at = Some(Instant::now());
                // It came back by itself: nothing is wrong any more.
                if page.error.take().is_some() && shown {
                    self.status = None;
                    self.failure = false;
                }
            }
            Err(error) => {
                let told = told(&error, &self.texts);
                let keys = self.texts.t("tui.failure.enter");
                let text = format!("✖ {} · {keys}", told.short());
                page.error = Some(told);
                self.status = Some((text, Role::Bad));
            }
        }
        let last = self.visible().len().saturating_sub(1);
        self.cursor = self.cursor.min(last);
    }

    /// The lines of a task's view: the task, then the end of its output.
    fn task_lines(&self, data: &TaskData) -> Vec<Line> {
        let mut lines = render::blocks(&pool::view::task_blocks(&self.texts, data));
        lines.push(Line::blank());
        lines.push(Line::of(self.texts.t("cli.pool.output"), Role::Heading));
        if data.output.is_empty() {
            lines.push(Line::of(
                format!("○ {}", self.texts.t("cli.pool.no_output")),
                Role::Muted,
            ));
        } else {
            lines.extend(pool::view::output_lines(&self.texts, &data.output));
        }
        lines
    }

    fn here(&self) -> (Tab, Option<Target>) {
        (self.tab(), self.opened.last().map(|o| o.target.clone()))
    }

    /// Changes the state for one message, and says what to do.
    pub fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Key(key) => self.key(key),
            Msg::Mouse(mouse) => self.mouse(mouse),
            Msg::Tick => Vec::new(),
            Msg::Refresh => self.load(self.view()),
            Msg::Screen(module, result) => {
                let result =
                    result.map(|screen| (clean(&screen.title), render::blocks(&screen.blocks)));
                self.loaded(View::Module(module), result);
                Vec::new()
            }
            Msg::Sections(Ok(sections)) => {
                // A section with a tab of its own (the home, the Studio) does
                // not get a second one.
                let others = sections
                    .into_iter()
                    .filter(|(id, _)| Tab::from_slug(id).is_none());
                for (id, name) in others.take(usize::from(u8::MAX)) {
                    if let Ok(index) = u8::try_from(self.sections.len()) {
                        self.sections.push((id, name));
                        self.tabs.push(Tab::Section(index));
                    }
                }
                Vec::new()
            }
            // An older server, or one that cannot be asked now: the tabs of
            // the modules are still there.
            Msg::Sections(Err(_)) => Vec::new(),
            Msg::SectionScreen(index, result) => {
                let result =
                    result.map(|screen| (clean(&screen.title), render::blocks(&screen.blocks)));
                self.loaded(View::Section(index), result);
                Vec::new()
            }
            Msg::Place(place, result) => {
                let result =
                    result.map(|screen| (clean(&screen.title), render::blocks(&screen.blocks)));
                self.loaded(View::Place(place), result);
                Vec::new()
            }
            Msg::Studio(result) => {
                let result =
                    result.map(|screen| (clean(&screen.title), render::blocks(&screen.blocks)));
                self.loaded(View::Studio, result);
                Vec::new()
            }
            Msg::Settings(result) => {
                let result =
                    result.map(|screen| (clean(&screen.title), render::blocks(&screen.blocks)));
                self.loaded(View::Settings, result);
                Vec::new()
            }
            Msg::Pool(result) => {
                let result = result.map(|data| {
                    (
                        self.texts.t("tui.pool"),
                        pool::view::overview_lines(&self.texts, &data),
                    )
                });
                self.loaded(View::Pool, result);
                Vec::new()
            }
            Msg::Task(id, result) => {
                let result = result.map(|data| {
                    let title = clean(&format!("#{id} {}", data.detail.task.name));
                    (title, self.task_lines(&data))
                });
                self.loaded(View::Task(id), result);
                Vec::new()
            }
            Msg::Machine(id, result) => {
                let result = result.map(|(machine, now)| {
                    let blocks = pool::view::machine_blocks(&self.texts, &machine, now);
                    (clean(&machine.machine.name), render::blocks(&blocks))
                });
                self.loaded(View::Machine(id), result);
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
            Msg::Opened(index, target, result) => {
                self.place_arrived(index, &target, result);
                Vec::new()
            }
            Msg::Called(call, result) => {
                self.sending = false;
                // Where the screen said to go once done, when the person
                // has not left the place the call was pressed on.
                let then = matches!(result, Ok(None))
                    .then(|| call.command["then"].clone())
                    .and_then(|then| serde_json::from_value::<Target>(then).ok())
                    .filter(render::opens)
                    .filter(|_| call.from == self.here());
                // One that says nowhere to go did away with what is open, such
                // as a deck: loading that again would only find it missing.
                let gone = result.is_ok()
                    && call.command["then"].is_null()
                    && call.from.1.is_some()
                    && call.from == self.here();
                self.status = Some(match result {
                    Ok(None) => (
                        format!("● {}: {}", self.texts.t("tui.call.done"), call.label),
                        Role::Good,
                    ),
                    Ok(Some(said)) => (format!("● {}: {}", call.label, clean(&said)), Role::Muted),
                    Err(error) => (format!("✖ {}: {}", call.label, clean(&error)), Role::Bad),
                });
                match then {
                    Some(target) => self.go_to(target),
                    None if gone => self.close_detail(),
                    None => self.load(self.view()),
                }
            }
            Msg::Restarted(dialog, result) => {
                self.sending = false;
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
                self.load(self.view())
            }
        }
    }

    fn key(&mut self, key: KeyEvent) -> Vec<Effect> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && matches!(key.code, KeyCode::Char('c' | 'C')) {
            return vec![Effect::Quit];
        }
        if let Some(call) = self.asking.clone() {
            match key.code {
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                    self.asking = None;
                    return self.send(call);
                }
                KeyCode::Char('n' | 'N' | 'q') | KeyCode::Esc => {
                    self.asking = None;
                    self.status = Some((self.texts.t("cli.cancelled"), Role::Muted));
                }
                _ => {}
            }
            return Vec::new();
        }
        if let Some(dialog) = self.dialog.clone() {
            match key.code {
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                    self.dialog = None;
                    let text = self
                        .texts
                        .fill("tui.restarting", &[("target", &dialog.target())]);
                    self.status = Some((text, Role::Muted));
                    self.sending = true;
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
        if self.failure {
            self.failure = false;
            return match key.code {
                KeyCode::Char('r') => self.load(self.view()),
                KeyCode::Char('q') => vec![Effect::Quit],
                _ => Vec::new(),
            };
        }
        if self.help {
            self.help = false;
            return if key.code == KeyCode::Char('q') && !ctrl {
                vec![Effect::Quit]
            } else {
                Vec::new()
            };
        }
        if let Some(before) = self.choosing_theme {
            let last = self.themes.len().saturating_sub(1);
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => self.theme = self.theme.saturating_sub(1),
                KeyCode::Down | KeyCode::Char('j') => self.theme = (self.theme + 1).min(last),
                KeyCode::PageUp => self.theme = self.theme.saturating_sub(10),
                KeyCode::PageDown => self.theme = (self.theme + 10).min(last),
                KeyCode::Enter => {
                    self.choosing_theme = None;
                    if let Some(entry) = self.themes.get(self.theme) {
                        return vec![Effect::SaveTheme(entry.name.clone())];
                    }
                }
                KeyCode::Esc | KeyCode::Char('q' | 't') => {
                    self.choosing_theme = None;
                    self.theme = before;
                }
                _ => {}
            }
            return Vec::new();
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
                if !self.filter.is_empty() {
                    self.filter.clear();
                    self.cursor = 0;
                } else if self.detail.is_some() {
                    return self.close_detail();
                } else {
                    return vec![Effect::Quit];
                }
            }
            KeyCode::Backspace if self.detail.is_some() => return self.close_detail(),
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('t') if !self.themes.is_empty() => {
                self.choosing_theme = Some(self.theme);
            }
            KeyCode::Char('/') => {
                self.editing_filter = true;
                self.focus = Focus::Panel;
            }
            KeyCode::Char('r') => return self.load(self.view()),
            KeyCode::Char('R') => {
                let mut effects = vec![Effect::Who];
                let mut views: Vec<View> = self.pages.keys().copied().collect();
                views.push(self.view());
                views.sort_by_key(|view| format!("{view:?}"));
                views.dedup();
                for view in views {
                    effects.extend(self.load(view));
                }
                return effects;
            }
            KeyCode::Char('y') => return vec![Effect::Copy(self.equivalent_command())],
            KeyCode::Tab => return self.step_tab(true),
            KeyCode::BackTab => return self.step_tab(false),
            KeyCode::Left | KeyCode::Char('h') => self.focus = Focus::Sidebar,
            KeyCode::Right | KeyCode::Char('l') => self.focus = Focus::Panel,
            KeyCode::Up | KeyCode::Char('k') => match self.focus {
                Focus::Sidebar => return self.step_tab(false),
                Focus::Panel => self.move_cursor(-1),
            },
            KeyCode::Down | KeyCode::Char('j') => match self.focus {
                Focus::Sidebar => return self.step_tab(true),
                Focus::Panel => self.move_cursor(1),
            },
            KeyCode::PageUp => self.move_cursor(-10),
            KeyCode::PageDown => self.move_cursor(10),
            KeyCode::Home | KeyCode::Char('g') => self.cursor = 0,
            KeyCode::End | KeyCode::Char('G') => self.move_cursor(isize::MAX),
            KeyCode::Enter => return self.enter(),
            KeyCode::Char(digit @ '1'..='4') => {
                return self.turn_to(usize::from(digit as u8 - b'1'));
            }
            _ => {}
        }
        Vec::new()
    }

    /// What failed, when what is shown could not be loaded and the
    /// highlighted line does nothing of its own.
    fn failed_here(&self) -> bool {
        let acts = self.focus == Focus::Panel
            && self
                .visible()
                .get(self.cursor)
                .is_some_and(|line| line.action.is_some());
        !acts && self.page().is_some_and(|page| page.error.is_some())
    }

    /// Sends a call; no other goes until it answered.
    fn send(&mut self, call: Call) -> Vec<Effect> {
        self.status = Some((format!("{}…", call.label), Role::Muted));
        self.sending = true;
        vec![Effect::Call(call)]
    }

    fn enter(&mut self) -> Vec<Effect> {
        if self.failed_here() {
            self.failure = true;
            return Vec::new();
        }
        if self.focus == Focus::Sidebar {
            self.focus = Focus::Panel;
            return Vec::new();
        }
        let action = self
            .visible()
            .get(self.cursor)
            .and_then(|line| line.action.clone());
        match action {
            // The status line says what is on its way: a second press is of
            // the same button, before the screen could change under it.
            Some(LineAction::Restart { .. } | LineAction::Call { .. }) if self.sending => {
                Vec::new()
            }
            Some(LineAction::Restart { kind, workload }) => {
                self.dialog = Some(Dialog { kind, workload });
                Vec::new()
            }
            Some(LineAction::Open(module)) => {
                let index = self
                    .tabs
                    .iter()
                    .position(|tab| *tab == Tab::Module(module))
                    .unwrap_or(0);
                self.select(index)
            }
            Some(LineAction::Task(id)) => self.open_detail(View::Task(id)),
            Some(LineAction::Machine(id)) => self.open_detail(View::Machine(id)),
            Some(LineAction::Place(target)) => self.go_to(target),
            Some(LineAction::Call {
                label,
                command,
                confirm,
            }) => {
                let call = Call {
                    label,
                    command,
                    confirm,
                    from: self.here(),
                };
                if call.confirm.is_some() {
                    self.asking = Some(call);
                    Vec::new()
                } else {
                    self.send(call)
                }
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
                    if index < self.tabs.len() {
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
mod tests;
