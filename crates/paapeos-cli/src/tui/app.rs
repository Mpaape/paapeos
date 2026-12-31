//! The terminal interface's state and how it changes. No I/O: every key,
//! answer and tick is a [`Msg`], and [`App::update`] returns the
//! [`Effect`]s the runner carries out. Tests drive it directly.

use crate::args::module_command;
use crate::failure::{told, Told};
use crate::pool::{self, PoolData, TaskData};
use crate::render::{self, Line, LineAction, Role};
use crate::text::clean;
use crate::Texts;
use paapeos_client::{ClientError, RestartOutcome, Version, WhoAmI};
use paapeos_core::api::pool::MachineView;
use paapeos_core::model::{AuditOutcome, Module, WorkloadKind, WorkloadRef};
use paapeos_core::pool::{MachineId, TaskId};
use paapeos_core::presentation::i18n::TextKey;
use paapeos_core::presentation::ui::{Block, Screen, Target};
use paapeos_core::shell::menu::MenuView;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use std::collections::HashMap;
use std::time::Instant;

mod panes;

pub use panes::{Found, Loaded, Search, AREAS};

use super::figures::Answer;
use paapeos_core::presentation::figure::Figure;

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
    /// An installed app, as an index of [`App::apps`]: it opens its first
    /// screen of its own.
    App(u8),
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
    /// The packages and images (ADR 91).
    Packages,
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
        Place::Packages,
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
            Place::Packages => "packages",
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
            Place::Packages => "packages.title",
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
            Place::Packages => "api/v1/packages/ui",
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

    /// The tab of a canonical slug: a module's, or `pool`.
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
        } else if slug == "projects" {
            Some(Tab::Module(Module::Code))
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
            Tab::App(_) => "app",
            Tab::Place(place) => place.slug(),
            Tab::Studio => STUDIO,
            Tab::Settings => SETTINGS,
        }
    }

    /// The text key of its name.
    #[must_use]
    pub fn name_key(self) -> String {
        match self {
            Tab::Module(module) => module.text_key().into(),
            Tab::Pool => "tui.pool".into(),
            Tab::Section(_) => "cli.sections.title".into(),
            Tab::App(_) => "cli.app.title".into(),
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
            Tab::App(index) => View::App(index),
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
    /// An installed app's first screen of its own, as an index of
    /// [`App::apps`].
    App(u8),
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
            View::App(_) => "app",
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
            View::App(_) => "paapeos app screen".into(),
            View::Place(place) => format!("paapeos {}", place.slug()),
            // The interface knows which place; see `equivalent_command`.
            View::Opened(_) => "paapeos open".into(),
        }
    }
}

/// Which pane the arrow keys move in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// The figure of the open screen, or the areas of the overview.
    Figure,
    /// The list: the open screen's blocks.
    Panel,
}

/// One view's lines, as last loaded.
#[derive(Debug, Clone, Default)]
pub struct Page {
    /// The title.
    pub title: String,
    /// Its blocks, as lines: the list.
    pub lines: Vec<Line>,
    /// Its answer in words, drawn over the list.
    pub answer: Option<Answer>,
    /// Its figure.
    pub figure: Option<Figure>,
    /// The figure it had before, while the measures move from it, and which
    /// frame of the way this is.
    before: Option<(Figure, u8)>,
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
    /// The blocks the lines were drawn from, for a countdown that moves.
    blocks: Vec<Block>,
    /// Whether the words of an app's rows and boards were said.
    said: bool,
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
    /// The pane and the thing that were chosen there.
    pane: (Focus, Option<usize>),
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
        Target::Packages {
            repository: None, ..
        } => "paapeos packages".to_string(),
        Target::Packages {
            repository: Some(repository),
            package,
        } => {
            let package = package.iter().map(|one| format!(" {}", word(one)));
            let package: String = package.collect();
            format!("paapeos packages show {}{package}", word(repository))
        }
        Target::PackageWays {
            repository,
            package,
        } => {
            let package = package.iter().map(|one| format!(" {}", word(one)));
            let package: String = package.collect();
            format!("paapeos packages use {}{package}", word(repository))
        }
        Target::Conversation {
            inbox,
            conversation,
        } => format!(
            "paapeos messages show {} {}",
            word(inbox),
            word(conversation)
        ),
        Target::StudyDeck { deck } => format!("paapeos study cards {deck}"),
        Target::StudyDeckManage { deck } => format!("paapeos study cards {deck}"),
        Target::StudyCard { deck, .. } => format!("paapeos study cards {deck}"),
        Target::StudyReview { deck, .. } => format!("paapeos study review {deck}"),
        Target::UpdatesItem { item } => format!("paapeos updates show {}", word(item)),
        Target::Project { project } => format!("paapeos projects show {}", word(project)),
        Target::Converter { .. } => "paapeos games".to_string(),
        Target::Code { .. } => "paapeos code".to_string(),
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

/// Whether `command` grades a study review card with `grade`.
fn is_study_grade(command: &serde_json::Value, grade: &str) -> bool {
    command.get("action").and_then(serde_json::Value::as_str) == Some("call")
        && command.get("id").and_then(serde_json::Value::as_str) == Some("study_review")
        && command
            .get("arguments")
            .and_then(|arguments| arguments.get("grade"))
            .and_then(serde_json::Value::as_str)
            == Some(grade)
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
    /// A frame of what moves ([`App::moving`]).
    Frame,
    /// Time to refresh what the panel shows.
    Refresh,
    /// The screen of the thing chosen in a figure arrived, or failed.
    Beside(Target, Result<Screen, ClientError>),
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
    /// The server and its version.
    Version(Result<Version, ClientError>),
    /// A restart ended.
    Restarted(Dialog, Result<RestartOutcome, String>),
    /// The sections the server lets us see, in the order of the home's
    /// groups, as id and name.
    Sections(Result<Vec<(String, String)>, String>),
    /// The installed apps, with their own screens: id, name and the first
    /// screen of each.
    Apps(Result<Vec<(String, String, String)>, String>),
    /// The person's menu (ADR 92): the order of the tabs, the group of each,
    /// and those that are turned off.
    Menu(MenuView),
    /// A section's screen arrived, or failed.
    SectionScreen(u8, Result<Screen, ClientError>),
    /// An installed app's first screen arrived, or failed.
    AppScreen(u8, Result<Screen, ClientError>),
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
    /// The same for a view that is not open, whose figure the overview
    /// draws: a few at a time.
    Glance(View),
    /// Load the screen of the thing chosen in a figure.
    Beside(Target),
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
    /// The areas of the overview, in order.
    pub areas: Vec<Rect>,
    /// The things of the figure, in order.
    pub things: Vec<Rect>,
    /// The list.
    pub panel: Rect,
}

/// The whole state of the interface.
#[derive(Debug)]
pub struct App {
    /// The texts, in the chosen language.
    pub texts: Texts,
    /// The server's address, for the header.
    pub server: String,
    /// Every tab, in the order of `paapeos tui --module`.
    pub tabs: Vec<Tab>,
    /// The same in the order of the home's groups, as indices of `tabs`.
    order: Vec<usize>,
    /// That order as the sections alone give it, before the person's menu.
    by_sections: Vec<usize>,
    /// The person's menu, once the server said it.
    menu: Option<MenuView>,
    /// The group of the menu each tab stands in, by index of `tabs`.
    groups: HashMap<usize, String>,
    /// The names the server gives them, where it gives one.
    names: HashMap<usize, String>,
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
    /// The chosen area of the overview, as an index of [`App::areas`].
    pub area: Option<usize>,
    /// The thing of the figure the person chose.
    thing: Option<usize>,
    /// What was read of the things chosen last.
    besides: Vec<(Target, Page)>,
    /// The thing asked for last, and for which reading of the figure.
    asked: Option<(Target, Option<Instant>)>,
    /// The search, while it is open.
    pub search: Option<Search>,
    /// The chosen row of the actions, while they are open.
    pub acting: Option<usize>,
    /// Whether a meter moves to its new value.
    pub motion: bool,
    /// The present, seconds since 1970, UTC; kept by the runner.
    pub now: u64,
    /// Where the reader's hours are.
    pub zone: jiff::tz::TimeZone,
    /// Whether the terminal takes pictures, so that the overview leaves
    /// their place.
    pub pictures: bool,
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
    /// A warning that this command is older than the server, when it is.
    pub outdated: Option<String>,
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
    /// The installed apps, as id, name and their first own screen, in the
    /// order the server lists them; [`Tab::App`] holds an index of it.
    pub apps: Vec<(String, String, String)>,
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
            order: (0..tabs.len()).collect(),
            by_sections: (0..tabs.len()).collect(),
            menu: None,
            groups: HashMap::new(),
            names: HashMap::new(),
            tabs,
            selected,
            detail: None,
            opened: Vec::new(),
            focus: Focus::Figure,
            pages: HashMap::new(),
            cursor: 0,
            offset: 0,
            area: None,
            thing: None,
            besides: Vec::new(),
            asked: None,
            search: None,
            acting: None,
            motion: true,
            now: paapeos_core::model::time::now_unix(),
            zone: jiff::tz::TimeZone::UTC,
            pictures: false,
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
            outdated: None,
            who: None,
            loading: Vec::new(),
            columns: 0,
            hits: HitAreas::default(),
            sections: Vec::new(),
            apps: Vec::new(),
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
        if let Some(name) = self.names.get(&index) {
            return name.clone();
        }
        match self.tabs[index] {
            Tab::Section(section) => self
                .sections
                .get(usize::from(section))
                .map(|(_, name)| clean(name))
                .unwrap_or_default(),
            Tab::App(app) => self
                .apps
                .get(usize::from(app))
                .map(|(_, name, _)| clean(name))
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

    /// The id and first screen of the installed app a view shows, when it
    /// shows one.
    #[must_use]
    pub fn app_of(&self, view: View) -> Option<(String, String)> {
        match view {
            View::App(index) => self
                .apps
                .get(usize::from(index))
                .map(|(id, _, screen)| (id.clone(), screen.clone())),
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
            None => match (self.section_id(self.view()), self.app_of(self.view())) {
                (Some(id), _) => format!("paapeos sections {id}"),
                (None, Some((id, screen))) => format!("paapeos app screen {id} {screen}"),
                _ => match self.opened.last() {
                    Some(opened) => place_command(&opened.target),
                    None => self.view().command(),
                },
            },
        }
    }

    fn reset_panel(&mut self) {
        self.cursor = 0;
        self.offset = 0;
        self.thing = None;
        self.filter.clear();
    }

    /// Moves every countdown drawn on a screen to the present.
    fn refresh_countdowns(&mut self) {
        let now = self.now;
        let texts = &self.texts;
        for page in self.pages.values_mut() {
            page.refresh_countdown(texts, now);
        }
    }

    fn select(&mut self, index: usize) -> Vec<Effect> {
        if index == self.selected && self.detail.is_none() && self.page().is_some() {
            return Vec::new();
        }
        self.selected = index;
        self.detail = None;
        self.focus = Focus::Figure;
        self.status = None;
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
        self.focus = Focus::Figure;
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
        let pane = (self.focus, self.thing);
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
            self.opened.push(Opened {
                target,
                back: here,
                pane,
            });
        }
        let view = View::Opened(number);
        self.loading.retain(|v| *v != view);
        let effects = self.open_detail(view);
        if let Some(back) = back {
            self.restore(back);
        }
        effects
    }

    /// Opens the `nth` place of the screen: a tab of a module opens over it,
    /// and a place of an opened app takes the place of what is open of it.
    fn choose_place(&mut self, nth: usize) -> Vec<Effect> {
        if matches!(self.view(), View::Opened(_)) {
            return self.turn_to(nth);
        }
        let Some(target) = self.page().and_then(|page| page.places.get(nth)).cloned() else {
            return Vec::new();
        };
        self.go_to(target)
    }

    /// Shows the `nth` place of the app whose screen is open, in the place
    /// of whatever is open of that app.
    fn turn_to(&mut self, nth: usize) -> Vec<Effect> {
        let Some(target) = self.page().and_then(|page| page.places.get(nth)).cloned() else {
            return Vec::new();
        };
        let of = |target: &Target| match target {
            Target::AppScreen { app, .. } => Some(("app", app.clone())),
            Target::Code { tab, .. } => Some(("code", tab.slug().to_string())),
            Target::Network { tab } => Some(("network", tab.slug().to_string())),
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
        let result = result.map(|mut screen| {
            if let Some(Block::Places { places: links, .. }) = screen.blocks.first() {
                places.extend(links.iter().map(|link| link.target.clone()));
            }
            screen.blocks = render::one_button_a_line(screen.blocks);
            let mut loaded = Loaded::of(&screen, Some(&self.texts));
            let (rows, how) = Wrapped::new(loaded.lines, columns);
            loaded.lines = rows;
            wrapped = Some(how);
            loaded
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
            let pane = self.opened.get(usize::from(index)).map(|one| one.pane);
            let back = self.drop_places(usize::from(index));
            self.detail = index.checked_sub(1).map(View::Opened);
            if let Some(back) = back {
                self.restore(back);
            }
            if let Some(pane) = pane {
                (self.focus, self.thing) = pane;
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
        // In the order of the person's menu once the server said it, and
        // past what they turned off.
        let ring: Vec<usize> = match self.menu {
            Some(_) => self.order.clone(),
            None => (0..self.tabs.len()).collect(),
        };
        let count = ring.len();
        let next = match ring.iter().position(|tab| *tab == self.selected) {
            Some(at) if forward => (at + 1) % count,
            Some(at) => (at + count - 1) % count,
            None => 0,
        };
        match ring.get(next) {
            Some(tab) => self.select(*tab),
            None => Vec::new(),
        }
    }

    /// The group of the person's menu the tab `index` stands in, once the
    /// server said it.
    #[must_use]
    pub fn group_of(&self, index: usize) -> Option<&str> {
        self.groups.get(&index).map(String::as_str)
    }

    /// The tab a menu place, place key or stands-for slug names, when this
    /// terminal has a screen for it.
    fn tab_of(&self, key: &str) -> Option<usize> {
        let own = if let Some(id) = key.strip_prefix("app:") {
            let at = self.apps.iter().position(|(one, _, _)| one == id)?;
            Some(Tab::App(u8::try_from(at).ok()?))
        } else if let Some(id) = key.strip_prefix("s:") {
            let at = self.sections.iter().position(|(one, _)| one == id)?;
            Some(Tab::Section(u8::try_from(at).ok()?))
        } else {
            let slug = key.strip_prefix("m:").unwrap_or(key);
            Tab::from_slug(slug).or_else(|| {
                let at = self.sections.iter().position(|(id, _)| id == slug)?;
                u8::try_from(at).ok().map(Tab::Section)
            })
        }?;
        self.tabs.iter().position(|tab| *tab == own)
    }

    /// Puts the tabs in the order of the person's menu (ADR 92): the
    /// overview, where the terminal begins, then each place that is on, by
    /// its group, then what the menu does not name. A tab of what they turned
    /// off is in no list.
    fn arrange(&mut self) {
        let Some(menu) = self.menu.clone() else {
            return;
        };
        let off_keys: Vec<String> = menu
            .groups
            .iter()
            .flat_map(|group| &group.places)
            .filter(|place| !place.on)
            .flat_map(|place| {
                std::iter::once(place.key.clone()).chain(place.stands_for.iter().cloned())
            })
            .collect();
        let mut off: Vec<usize> = menu
            .off()
            .into_iter()
            .filter_map(|slug| self.tab_of(slug))
            .collect();
        off.extend(off_keys.iter().filter_map(|key| self.tab_of(key)));
        off.sort_unstable();
        off.dedup();
        let overview = Tab::Module(Module::Overview);
        let mut order: Vec<usize> = Vec::new();
        order.extend(self.tabs.iter().position(|tab| *tab == overview));
        let mut groups = HashMap::new();
        for (group, place) in menu.shown() {
            let mut named = Vec::new();
            if let Some(at) = self.tab_of(&place.key) {
                named.push(at);
            }
            if !place.key.starts_with("app:") && !place.key.starts_with("s:") {
                for slug in &place.stands_for {
                    if let Some(at) = self.tab_of(slug) {
                        named.push(at);
                    }
                }
            }
            for at in named {
                if !order.contains(&at) && !off.contains(&at) {
                    order.push(at);
                    groups.insert(at, clean(&group.name));
                }
            }
        }
        let rest = self.by_sections.iter().copied();
        let rest: Vec<usize> = rest
            .filter(|at| !order.contains(at) && !off.contains(at))
            .collect();
        order.extend(rest);
        self.order = order;
        self.groups = groups;
    }

    fn move_cursor(&mut self, delta: isize) {
        let last = self.visible().len().saturating_sub(1);
        let target = self.cursor.saturating_add_signed(delta);
        self.cursor = target.min(last);
    }

    /// Keeps what a view loaded, or why it failed (the old lines stay).
    fn loaded(&mut self, view: View, result: Result<Loaded, ClientError>) {
        self.loading.retain(|v| *v != view);
        let shown = self.view() == view;
        // One the overview only looked at is asked for again when it is
        // opened, and says then what is wrong.
        if !shown && result.is_err() && !self.pages.contains_key(&view) {
            return;
        }
        let motion = self.motion;
        let page = self.pages.entry(view).or_default();
        match result {
            Ok(loaded) => {
                page.take(loaded, motion);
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
                if shown {
                    self.status = Some((text, Role::Bad));
                }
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
        let mut effects = self.change(msg);
        effects.extend(self.ask_beside());
        effects
    }

    fn change(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Key(key) => self.key(key),
            Msg::Mouse(mouse) => self.mouse(mouse),
            Msg::Tick => {
                self.refresh_countdowns();
                Vec::new()
            }
            Msg::Frame => {
                self.step();
                Vec::new()
            }
            Msg::Refresh => {
                let mut effects = self.load(self.view());
                if self.on_overview() {
                    effects.extend(self.glances(true));
                }
                effects
            }
            Msg::Beside(target, result) => {
                self.beside_arrived(&target, result);
                Vec::new()
            }
            Msg::Screen(module, result) => {
                let read = result.is_ok();
                let places = result
                    .as_ref()
                    .ok()
                    .and_then(|screen| match screen.blocks.first() {
                        Some(Block::Places { places, .. }) => {
                            Some(places.iter().map(|link| link.target.clone()).collect())
                        }
                        _ => None,
                    })
                    .unwrap_or_default();
                self.loaded(
                    View::Module(module),
                    result.map(|screen| Loaded::of(&screen, None)),
                );
                if let Some(page) = self.pages.get_mut(&View::Module(module)) {
                    page.places = places;
                }
                if read && module == Module::Overview && self.on_overview() {
                    self.glances(false)
                } else {
                    Vec::new()
                }
            }
            Msg::Sections(Ok(sections)) => {
                let mut order = Vec::new();
                for (id, name) in sections {
                    // One with a tab of its own (a module, the home, the
                    // Studio) does not get a second one.
                    if let Some(own) = Tab::from_slug(&id) {
                        if let Some(at) = self.tabs.iter().position(|tab| *tab == own) {
                            self.names.insert(at, clean(&name));
                            order.push(at);
                        }
                    } else if let Ok(index) = u8::try_from(self.sections.len()) {
                        self.sections.push((id, name));
                        order.push(self.tabs.len());
                        self.tabs.push(Tab::Section(index));
                    }
                }
                // What is no group of the home comes after them.
                let rest: Vec<usize> = (0..self.tabs.len())
                    .filter(|index| !order.contains(index))
                    .collect();
                order.extend(rest);
                self.by_sections.clone_from(&order);
                self.order = order;
                self.arrange();
                if self.on_overview() && self.page().is_some() {
                    self.glances(false)
                } else {
                    Vec::new()
                }
            }
            // An older server, or one that cannot be asked now: the tabs of
            // the modules are still there.
            Msg::Sections(Err(_)) => Vec::new(),
            Msg::Apps(Ok(apps)) => {
                for (id, name, screen) in apps {
                    if let Ok(index) = u8::try_from(self.apps.len()) {
                        self.apps.push((id, name, screen));
                        let at = self.tabs.len();
                        self.tabs.push(Tab::App(index));
                        if !self.by_sections.contains(&at) {
                            self.by_sections.push(at);
                        }
                    }
                }
                self.order.clone_from(&self.by_sections);
                self.arrange();
                Vec::new()
            }
            Msg::Apps(Err(_)) => Vec::new(),
            Msg::Menu(menu) => {
                self.menu = Some(menu);
                self.arrange();
                Vec::new()
            }
            Msg::SectionScreen(index, result) => {
                let result = result.map(|screen| Loaded::of(&screen, None));
                self.loaded(View::Section(index), result);
                Vec::new()
            }
            Msg::AppScreen(index, result) => {
                let result = result.map(|screen| Loaded::of(&screen, None));
                self.loaded(View::App(index), result);
                Vec::new()
            }
            Msg::Place(place, result) => {
                let result = result.map(|screen| Loaded::of(&screen, None));
                self.loaded(View::Place(place), result);
                Vec::new()
            }
            Msg::Studio(result) => {
                let result = result.map(|screen| Loaded::of(&screen, None));
                self.loaded(View::Studio, result);
                Vec::new()
            }
            Msg::Settings(result) => {
                let title = self.texts.t("settings.title");
                let result = result.map(|screen| {
                    let mut loaded = Loaded::of(&screen, None);
                    loaded.title = title;
                    loaded
                });
                self.loaded(View::Settings, result);
                Vec::new()
            }
            Msg::Pool(result) => {
                let result = result.map(|data| Loaded {
                    title: self.texts.t("tui.pool"),
                    lines: pool::view::overview_lines(&self.texts, &data),
                    answer: Answer::of(&data.screen),
                    figure: super::figures::of(&data.screen),
                    ..Loaded::default()
                });
                self.loaded(View::Pool, result);
                Vec::new()
            }
            Msg::Task(id, result) => {
                let result = result.map(|data| Loaded {
                    title: clean(&format!("#{id} {}", data.detail.task.name)),
                    lines: self.task_lines(&data),
                    ..Loaded::default()
                });
                self.loaded(View::Task(id), result);
                Vec::new()
            }
            Msg::Machine(id, result) => {
                let result = result.map(|(machine, now)| {
                    let blocks = pool::view::machine_blocks(&self.texts, &machine, now);
                    Loaded {
                        title: clean(&machine.machine.name),
                        lines: render::blocks(&blocks),
                        ..Loaded::default()
                    }
                });
                self.loaded(View::Machine(id), result);
                Vec::new()
            }
            Msg::Version(Ok(server)) => {
                self.outdated = crate::outdated_notice(&self.texts, &server.version);
                Vec::new()
            }
            Msg::Version(Err(_)) => Vec::new(),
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
        if self.search.is_some() {
            return self.search_key(key);
        }
        if let Some(at) = self.acting {
            let actions = self.actions();
            let last = actions.len().saturating_sub(1);
            match key.code {
                KeyCode::Up | KeyCode::Char('k') => self.acting = Some(at.saturating_sub(1)),
                KeyCode::Down | KeyCode::Char('j') => self.acting = Some((at + 1).min(last)),
                KeyCode::Enter => {
                    self.acting = None;
                    if let Some((_, action)) = actions.into_iter().nth(at) {
                        return self.act(action);
                    }
                }
                KeyCode::Esc | KeyCode::Char('q' | 'x') => self.acting = None,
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
        if matches!(
            self.opened_target(self.view()),
            Some(Target::StudyReview { .. })
        ) {
            if let Some(effects) = self.review_key(key.code) {
                return effects;
            }
        }
        match key.code {
            KeyCode::Char('q') => return vec![Effect::Quit],
            KeyCode::Esc => {
                if !self.filter.is_empty() {
                    self.filter.clear();
                    self.cursor = 0;
                } else if self.detail.is_some() {
                    if self.focus == Focus::Panel {
                        self.focus = Focus::Figure;
                        if !self.listing() {
                            return Vec::new();
                        }
                    }
                    return self.close_detail();
                } else {
                    return self.up().unwrap_or_else(|| vec![Effect::Quit]);
                }
            }
            KeyCode::Backspace if self.detail.is_some() => return self.close_detail(),
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('t') if !self.themes.is_empty() => {
                self.choosing_theme = Some(self.theme);
            }
            KeyCode::Char('/') => self.search = Some(Search::default()),
            KeyCode::Char('f') => {
                self.editing_filter = true;
                self.focus = Focus::Panel;
            }
            KeyCode::Char('x') => {
                if self.actions().is_empty() {
                    self.status = Some((self.texts.t("tui.actions.none"), Role::Muted));
                } else {
                    self.acting = Some(0);
                }
            }
            KeyCode::Char('[') => return self.next(false),
            KeyCode::Char(']') => return self.next(true),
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
            KeyCode::Tab | KeyCode::BackTab => {
                self.focus = match self.focus {
                    Focus::Figure => Focus::Panel,
                    Focus::Panel => Focus::Figure,
                };
            }
            KeyCode::Left | KeyCode::Char('h') => self.focus = Focus::Figure,
            KeyCode::Right | KeyCode::Char('l') => self.focus = Focus::Panel,
            KeyCode::Up | KeyCode::Char('k') if self.listing() => self.move_cursor(-1),
            KeyCode::Down | KeyCode::Char('j') if self.listing() => self.move_cursor(1),
            KeyCode::Up | KeyCode::Char('k') => self.choose(-1),
            KeyCode::Down | KeyCode::Char('j') => self.choose(1),
            KeyCode::PageUp => self.move_cursor(-10),
            KeyCode::PageDown => self.move_cursor(10),
            KeyCode::Home | KeyCode::Char('g') => self.cursor = 0,
            KeyCode::End | KeyCode::Char('G') => self.move_cursor(isize::MAX),
            KeyCode::Enter => return self.enter(),
            // The screens with places have their numbers; elsewhere the areas.
            KeyCode::Char(digit @ '0'..='9') => {
                if self.page().is_some_and(|page| !page.places.is_empty()) {
                    let nth = usize::from(digit as u8 - b'0').checked_sub(1);
                    return nth.map_or_else(Vec::new, |nth| self.choose_place(nth));
                }
                return self.open_number(digit);
            }
            _ => {}
        }
        Vec::new()
    }

    /// Space shows a review card's answer, and `1` to `4` grade it, pressing
    /// the line of the command that does it. `None` for any other key.
    fn review_key(&mut self, code: KeyCode) -> Option<Vec<Effect>> {
        let action = match code {
            KeyCode::Char(' ') => self.visible().iter().find_map(|line| {
                let action = line.action.as_ref()?;
                match action {
                    LineAction::Place(Target::StudyReview { card: Some(_), .. }) => {
                        Some(action.clone())
                    }
                    _ => None,
                }
            }),
            KeyCode::Char(digit @ '1'..='4') => {
                let grade = match digit {
                    '1' => "again",
                    '2' => "hard",
                    '3' => "good",
                    '4' => "easy",
                    _ => return None,
                };
                self.visible().iter().find_map(|line| {
                    let action = line.action.as_ref()?;
                    match action {
                        LineAction::Call { command, .. } if is_study_grade(command, grade) => {
                            Some(action.clone())
                        }
                        _ => None,
                    }
                })
            }
            _ => return None,
        };
        Some(match action {
            Some(action) => self.act(action),
            None => Vec::new(),
        })
    }

    /// What failed, when what is shown could not be loaded and the
    /// highlighted line does nothing of its own.
    fn failed_here(&self) -> bool {
        let acts = self.listing()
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
        if !self.listing() {
            return self.enter_figure();
        }
        let line = self.visible().get(self.cursor).copied().cloned();
        match line.and_then(|line| line.action) {
            Some(action) => self.act(action),
            None => Vec::new(),
        }
    }

    /// Does what a line leads to.
    fn act(&mut self, action: LineAction) -> Vec<Effect> {
        match action {
            // The status line says what is on its way: a second press is of
            // the same button, before the screen could change under it.
            LineAction::Restart { .. } | LineAction::Call { .. } if self.sending => Vec::new(),
            LineAction::Restart { kind, workload } => {
                self.dialog = Some(Dialog { kind, workload });
                Vec::new()
            }
            LineAction::Open(module) => {
                let index = self
                    .tabs
                    .iter()
                    .position(|tab| *tab == Tab::of(module))
                    .unwrap_or(0);
                self.select(index)
            }
            LineAction::Task(id) => self.open_detail(View::Task(id)),
            LineAction::Machine(id) => self.open_detail(View::Machine(id)),
            LineAction::Place(target) => self.go_to(target),
            LineAction::Call {
                label,
                command,
                confirm,
            } => {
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
        }
    }

    /// A key while the search is open.
    fn search_key(&mut self, key: KeyEvent) -> Vec<Effect> {
        let found = self.found();
        let Some(search) = &mut self.search else {
            return Vec::new();
        };
        let last = found.len().saturating_sub(1);
        match key.code {
            KeyCode::Esc => self.search = None,
            KeyCode::Up | KeyCode::BackTab => search.at = search.at.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => search.at = (search.at + 1).min(last),
            KeyCode::PageUp => search.at = search.at.saturating_sub(10),
            KeyCode::PageDown => search.at = (search.at + 10).min(last),
            KeyCode::Backspace => {
                search.text.pop();
                search.at = 0;
            }
            KeyCode::Enter => {
                let one = found.into_iter().nth(search.at);
                self.search = None;
                return one.map_or_else(Vec::new, |one| self.open_found(one));
            }
            KeyCode::Char(c)
                if !c.is_control() && !key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                search.text.push(c);
                search.at = 0;
            }
            _ => {}
        }
        Vec::new()
    }

    fn mouse(&mut self, mouse: MouseEvent) -> Vec<Effect> {
        let at = Position::new(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let hit = |all: &[Rect]| all.iter().position(|rect| rect.contains(at));
                if let Some(area) = hit(&self.hits.areas) {
                    if let Some(index) = self.areas().get(area).copied() {
                        return self.select(index);
                    }
                }
                if let Some(thing) = hit(&self.hits.things) {
                    self.focus = Focus::Figure;
                    self.thing = Some(thing);
                    return Vec::new();
                }
                if self.hits.panel.contains(at) {
                    self.focus = Focus::Panel;
                    let row = usize::from(at.y - self.hits.panel.y);
                    let last = self.visible().len().saturating_sub(1);
                    self.cursor = (self.offset + row).min(last);
                }
            }
            MouseEventKind::ScrollDown if self.listing() => self.move_cursor(3),
            MouseEventKind::ScrollUp if self.listing() => self.move_cursor(-3),
            _ => {}
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests;
