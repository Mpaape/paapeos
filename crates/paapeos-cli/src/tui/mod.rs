//! The interactive terminal interface (`paapeos tui`).
//!
//! Keys: `0` to `9` open an area · `↑↓` `j k` choose · `Enter` open or act ·
//! `Space` shows a review card's answer and `1` to `4` grade it ·
//! `Tab` `←→` `h l` the figure or the list · `[` `]` the thing before or
//! after · `Esc` `Backspace` up one level · `/` search · `f` filter the list ·
//! `x` actions · `PgUp` `PgDn` `g` `G` scroll · `r` refresh · `R` refresh all ·
//! `y` copy the equivalent command · `t` themes · `?` every key · `q` `Ctrl-C`
//! quit. See `docs/explanation/tui-design.md`.
//!
//! The interface never waits on the network: every request runs in its own
//! task and comes back as a message on a channel, and keys are read on a
//! thread of their own.

pub mod app;
pub mod figures;
#[cfg(test)]
mod fixtures;
pub mod picture;
pub mod status;
pub mod theme;
pub mod view;

use crate::themes::{self, Depth};
use crate::{failure, CliError, Texts};
use app::{App, Effect, Msg, Tab, View};
use paapeos_client::reports::{watch, Shelf, Trail, Why};
use paapeos_client::{Client, ClientError};
use paapeos_core::presentation::i18n::Lang;
use picture::{Made, Picture};
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::crossterm::execute;
use ratatui::layout::{Rect, Size};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::sync::Semaphore;

/// Between two frames of what moves; nothing moves at rest.
const FRAME: Duration = Duration::from_millis(80);

/// How the interface starts.
#[derive(Debug, Clone)]
pub struct Options {
    /// The server's address, for the header.
    pub server: String,
    /// Time between refreshes of the open module.
    pub interval: Duration,
    /// Whether to read the mouse.
    pub mouse: bool,
    /// Whether to use colours.
    pub color: bool,
    /// The tab to open first.
    pub first: Tab,
    /// The name of the theme in use.
    pub theme: String,
    /// Whether a meter moves to its new value.
    pub motion: bool,
    /// The configuration file, where a theme chosen here is kept.
    pub config: PathBuf,
    /// Where a report of what fails here waits (`paapeos report`).
    pub state: Option<PathBuf>,
}

/// Whether this terminal can hold the interface: a terminal on both ends,
/// and not `TERM=dumb`.
#[must_use]
pub fn terminal_is_capable() -> bool {
    let dumb = std::env::var("TERM").is_ok_and(|term| term == "dumb");
    !dumb && std::io::stdout().is_terminal() && std::io::stdin().is_terminal()
}

/// Runs the interface until the person leaves.
///
/// # Errors
///
/// [`CliError::Usage`] when the terminal cannot hold it, and
/// [`CliError::Io`] when drawing fails.
pub async fn run(client: Client, texts: Texts, options: Options) -> Result<(), CliError> {
    if !terminal_is_capable() {
        return Err(CliError::Usage(texts.t("tui.no_tty")));
    }
    let trail = Trail::default();
    let shelf = options.state.clone().map(Shelf::new);
    let ended = shelf
        .as_ref()
        .is_some_and(|shelf| shelf.waiting().iter().any(|(why, _)| *why == Why::Ended));
    // Before the terminal is taken: `ratatui` gives it back, then passes a
    // panic on to this.
    if let Some(shelf) = &shelf {
        watch(shelf, &failure::this_app(), &trail);
    }
    let mut terminal = ratatui::try_init()?;
    if options.mouse {
        execute!(std::io::stdout(), event::EnableMouseCapture)?;
    }
    let keeping = Keeping {
        shelf,
        trail,
        ended,
        last: None,
    };
    let result = event_loop(&mut terminal, client, texts, &options, keeping).await;
    if options.mouse {
        let _ = execute!(std::io::stdout(), event::DisableMouseCapture);
    }
    ratatui::restore();
    if options.color && Depth::detect() == Depth::Console {
        let mut out = std::io::stdout();
        let _ = out.write_all(themes::restore_terminal(Depth::Console).as_bytes());
        let _ = out.flush();
    }
    result
}

/// The reports of what fails while the interface is open.
struct Keeping {
    shelf: Option<Shelf>,
    trail: Trail,
    /// The last time, the interface ended by itself.
    ended: bool,
    /// The place and the code of the last report kept: the same one, met
    /// again at every refresh, is kept once.
    last: Option<(&'static str, String)>,
}

impl Keeping {
    /// Notes where the person is, and keeps a report of what failed there.
    fn note(&mut self, app: &App) {
        let place = app.view().place();
        self.trail.visit(place);
        let error = app.page().and_then(|page| page.error.as_ref());
        let (Some(shelf), Some(told)) = (&self.shelf, error) else {
            return;
        };
        let Some(code) = told.code.clone().filter(|_| told.reportable) else {
            return;
        };
        let this = Some((place, code.clone()));
        if self.last != this {
            // Not keeping it only means there is nothing to send later.
            let _ = shelf.keep(&failure::this_app().report(place, code, &self.trail));
            self.last = this;
        }
    }
}

/// Reads keys, the mouse and resizes on a thread, until `stop` is set.
fn read_input(sender: UnboundedSender<Msg>, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match event::poll(Duration::from_millis(200)) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(_) => break,
            }
            let message = match event::read() {
                Ok(Event::Key(key)) if key.kind != KeyEventKind::Release => Msg::Key(key),
                Ok(Event::Mouse(mouse)) => Msg::Mouse(mouse),
                Ok(Event::Resize(..)) => Msg::Tick,
                Ok(_) => continue,
                Err(_) => break,
            };
            if sender.send(message).is_err() {
                break;
            }
        }
    });
}

/// The Studio in a terminal: its first screen, then every part's screen
/// one after the other, since a terminal scrolls where a page links.
async fn studio(
    client: &Client,
) -> Result<paapeos_core::presentation::ui::Screen, paapeos_client::ClientError> {
    use paapeos_core::presentation::ui::{Block, Target};
    use paapeos_core::studio::StudioPart;
    let mut screen = client.studio_screen().await?;
    // The cards only lead to the parts, which follow in full.
    screen
        .blocks
        .retain(|block| !matches!(block, Block::Cards { .. }));
    for part in StudioPart::ALL {
        let opened = client.open(&Target::Studio { part }).await?;
        screen.blocks.extend(opened.screen.blocks);
    }
    Ok(screen)
}

/// The settings in a terminal: every part's screen, one after the other.
async fn settings(
    client: &Client,
) -> Result<paapeos_core::presentation::ui::Screen, paapeos_client::ClientError> {
    use paapeos_core::presentation::ui::{Block, CardStyle, Screen, Target};
    use paapeos_core::settings::SettingsPart;
    let mut screen: Option<Screen> = None;
    for part in SettingsPart::ALL {
        let opened = client.open(&Target::Settings { part, item: None }).await?;
        let Screen {
            module,
            title,
            blocks: part_blocks,
        } = opened.screen;
        let mut blocks = vec![Block::Cards {
            title: title.clone(),
            style: CardStyle::Panel,
            cards: Vec::new(),
        }];
        blocks.extend(part_blocks);
        match &mut screen {
            None => {
                screen = Some(Screen {
                    module,
                    title,
                    blocks,
                })
            }
            Some(screen) => screen.blocks.extend(blocks),
        }
    }
    screen.ok_or_else(|| paapeos_client::ClientError::Config("no settings".into()))
}

/// How many screens the overview asks for at once.
const GLANCES: usize = 4;

/// The turns of what is only looked at: the screen a person opened never
/// waits behind the twenty of the overview.
#[derive(Debug, Clone)]
struct Turns(Arc<Semaphore>);

impl Default for Turns {
    fn default() -> Turns {
        Turns(Arc::new(Semaphore::new(GLANCES)))
    }
}

impl Turns {
    async fn wait<T>(&self, work: impl std::future::Future<Output = T>) -> T {
        // Never closed; without a turn the work is done all the same.
        let _turn = self.0.acquire().await;
        work.await
    }
}

/// The sections, in the order of the home's groups, as id and name.
async fn sections(client: &Client, lang: Lang) -> Result<Vec<(String, String)>, String> {
    let list = client.sections().await.map_err(|e| e.to_string())?;
    let named = list.sections.into_iter().map(|section| {
        let name = section.names.get(lang.code()).to_string();
        (section.id.to_string(), name)
    });
    Ok(named.collect())
}

/// The installed apps that have screens of their own, as id, name and the
/// first screen of each.
async fn apps(client: &Client, lang: Lang) -> Result<Vec<(String, String, String)>, String> {
    let list = client.installed_apps().await.map_err(|e| e.to_string())?;
    Ok(list
        .apps
        .into_iter()
        .filter(|app| app.enabled())
        .filter_map(|app| {
            let info = &app.manifest.app;
            let screen = info.places.first()?.as_str().to_string();
            let name = info.names.pick(&info.name, lang.code()).to_string();
            Some((info.id.as_str().to_string(), name, screen))
        })
        .collect())
}

/// Loads what a view shows, as the message that carries it.
async fn fetch(
    client: &Client,
    view: View,
    section: Option<String>,
    app: Option<(String, String)>,
    place: Option<paapeos_core::presentation::ui::Target>,
) -> Msg {
    match view {
        View::Opened(index) => {
            let target = place.unwrap_or(paapeos_core::presentation::ui::Target::Unknown);
            let result = client.open(&target).await.map(|opened| opened.screen);
            Msg::Opened(index, target, result)
        }
        View::Section(index) => Msg::SectionScreen(
            index,
            match section {
                Some(id) => client.section_screen(&id).await.map(|opened| opened.screen),
                None => Err(ClientError::NotFound("no such section".into())),
            },
        ),
        View::App(index) => Msg::AppScreen(
            index,
            match app {
                Some((id, screen)) => client.app_screen(&id, &screen).await,
                None => Err(ClientError::NotFound("no such app".into())),
            },
        ),
        View::Module(module) => Msg::Screen(module, client.screen(module).await),
        View::Place(place) => Msg::Place(
            place,
            client
                .get::<paapeos_core::presentation::ui::Screen>(place.ui_path())
                .await,
        ),
        View::Studio => Msg::Studio(studio(client).await),
        View::Settings => Msg::Settings(settings(client).await),
        View::Pool => Msg::Pool(crate::pool::load_pool(client, app::POOL_TASKS).await),
        View::Task(id) => Msg::Task(
            id,
            crate::pool::load_task(client, id, app::OUTPUT_CHUNKS)
                .await
                .map(Box::new),
        ),
        View::Machine(id) => Msg::Machine(
            id,
            client
                .pool_machine(id)
                .await
                .map(|machine| (Box::new(machine), paapeos_core::model::time::now_unix())),
        ),
    }
}

async fn event_loop(
    terminal: &mut ratatui::DefaultTerminal,
    client: Client,
    texts: Texts,
    options: &Options,
    mut keeping: Keeping,
) -> Result<(), CliError> {
    let (sender, mut receiver) = unbounded_channel::<Msg>();
    {
        let (client, sender) = (client.clone(), sender.clone());
        tokio::spawn(async move {
            let _ = sender.send(Msg::Version(client.version().await));
        });
    }
    let stop = Arc::new(AtomicBool::new(false));
    // The terminal answers on the input the keys come from.
    let picker = options.color.then(picture::picker).flatten();
    read_input(sender.clone(), stop.clone());
    let mut app = App::new(texts, options.server.clone(), options.first);
    app.themes = themes::all(&themes::directory(&options.config));
    app.theme = app
        .themes
        .iter()
        .position(|entry| entry.name == options.theme)
        .unwrap_or(0);
    app.motion = options.motion;
    app.zone = jiff::tz::TimeZone::system();
    let turns = Turns::default();
    app.pictures = picker.is_some();
    let (pictures, mut made) = unbounded_channel::<Picture>();
    let mut picture: Option<Picture> = None;
    let mut asked: Option<Made> = None;
    if keeping.ended {
        app.status = Some((app.texts.t("tui.ended"), crate::render::Role::Warn));
    }
    let depth = Depth::detect();
    let mut drawn = None;
    let mut theme = theme::Theme::new(options.color).on(depth);
    let mut pending: Vec<Effect> = app.start();
    // The declared sections become tabs after the modules once they arrive.
    pending.push(Effect::Sections);
    let mut refresh = tokio::time::interval(options.interval);
    refresh.tick().await;
    let mut clock = tokio::time::interval(Duration::from_secs(1));
    let outcome = loop {
        let mut quit = false;
        for effect in pending.drain(..) {
            match effect {
                Effect::Quit => quit = true,
                Effect::Load(view) => {
                    let (client, sender) = (client.clone(), sender.clone());
                    let section = app.section_id(view);
                    let installed = app.app_of(view);
                    let place = app.opened_target(view);
                    tokio::spawn(async move {
                        let _ = sender.send(fetch(&client, view, section, installed, place).await);
                    });
                }
                Effect::Glance(view) => {
                    let (client, sender) = (client.clone(), sender.clone());
                    let (turns, section) = (turns.clone(), app.section_id(view));
                    let installed = app.app_of(view);
                    tokio::spawn(async move {
                        let message = turns
                            .wait(fetch(&client, view, section, installed, None))
                            .await;
                        let _ = sender.send(message);
                    });
                }
                Effect::Beside(target) => {
                    let (client, sender) = (client.clone(), sender.clone());
                    tokio::spawn(async move {
                        let result = client.open(&target).await.map(|opened| opened.screen);
                        let _ = sender.send(Msg::Beside(target, result));
                    });
                }
                Effect::Sections => {
                    let (client, sender) = (client.clone(), sender.clone());
                    let lang = app.texts.lang();
                    tokio::spawn(async move {
                        let _ = sender.send(Msg::Sections(sections(&client, lang).await));
                        let _ = sender.send(Msg::Apps(apps(&client, lang).await));
                        // Then the person's menu, which orders the tabs; a
                        // server from before it leaves them as they are.
                        if let Ok(menu) = client.menu().await {
                            let _ = sender.send(Msg::Menu(menu));
                        }
                    });
                }
                Effect::Who => {
                    let (client, sender) = (client.clone(), sender.clone());
                    let texts = app.texts.clone();
                    tokio::spawn(async move {
                        let result = client.whoami().await.map_err(|e| short(&e, &texts));
                        let _ = sender.send(Msg::Who(result));
                    });
                }
                Effect::Call(call) => {
                    let (client, sender) = (client.clone(), sender.clone());
                    let texts = app.texts.clone();
                    tokio::spawn(async move {
                        let result = match serde_json::from_value::<
                            paapeos_core::presentation::ui::Command,
                        >(call.command.clone())
                        {
                            Err(error) => Err(error.to_string()),
                            Ok(command) => client
                                .run_command(&command, &std::collections::BTreeMap::new())
                                .await
                                .map_err(|e| short(&e, &texts))
                                .and_then(|ran| said(&ran)),
                        };
                        let _ = sender.send(Msg::Called(call, result));
                    });
                }
                Effect::Restart(dialog) => {
                    let (client, sender) = (client.clone(), sender.clone());
                    let texts = app.texts.clone();
                    tokio::spawn(async move {
                        let result = client
                            .restart(dialog.kind, &dialog.workload)
                            .await
                            .map_err(|e| short(&e, &texts));
                        let _ = sender.send(Msg::Restarted(dialog, result));
                    });
                }
                Effect::SaveTheme(name) => {
                    app.status = Some(match themes::save(&options.config, &name) {
                        Ok(()) => (
                            app.texts.fill("cli.theme.used", &[("name", &name)]),
                            crate::render::Role::Good,
                        ),
                        Err(error) => (error.to_string(), crate::render::Role::Bad),
                    });
                }
                Effect::Copy(command) => {
                    let copied = execute!(
                        std::io::stdout(),
                        crossterm::clipboard::CopyToClipboard::to_clipboard_from(command.as_str())
                    );
                    let text = app.texts.fill("tui.copied", &[("command", &command)]);
                    app.status = Some(match copied {
                        Ok(()) => (text, crate::render::Role::Good),
                        Err(_) => (command, crate::render::Role::Plain),
                    });
                }
            }
        }
        if quit {
            break Ok(());
        }
        if options.color && drawn != Some(app.theme) {
            drawn = Some(app.theme);
            let palette = app.themes.get(app.theme).and_then(|entry| entry.palette);
            theme = theme::Theme::of(palette.as_ref(), depth);
            if depth == Depth::Console {
                let text = palette.map_or_else(
                    || themes::restore_terminal(depth).to_string(),
                    |palette| themes::paint_terminal(&palette, depth),
                );
                std::io::stdout().write_all(text.as_bytes())?;
                terminal.clear()?;
            }
        }
        app.now = paapeos_core::model::time::now_unix();
        let size = terminal.size()?;
        let place = view::picture_place(&app, Rect::new(0, 0, size.width, size.height));
        if let (Some(picker), Some(place)) = (&picker, place) {
            let wanted = Made {
                areas: view::area_signs(&app),
                size: Size::new(place.width, place.height),
            };
            if asked.as_ref() != Some(&wanted) {
                asked = Some(wanted.clone());
                let (picker, pictures) = (picker.clone(), pictures.clone());
                tokio::task::spawn_blocking(move || {
                    if let Some(picture) = Picture::make(&picker, wanted) {
                        let _ = pictures.send(picture);
                    }
                });
            }
        }
        let shown = place.filter(|_| !app.covered());
        let drawing = terminal.draw(|frame| {
            view::draw(frame, &mut app, &theme);
            let picture = picture.as_ref();
            if let Some((place, picture)) = shown.zip(picture).filter(|(p, one)| one.fits(*p)) {
                picture.draw(frame, place);
            }
        });
        if let Err(error) = drawing {
            break Err(CliError::from(error));
        }
        let moving = app.moving();
        let message = tokio::select! {
            Some(message) = receiver.recv() => message,
            Some(one) = made.recv() => {
                if one.answers(asked.as_ref()) {
                    picture = Some(one);
                }
                Msg::Tick
            }
            () = tokio::time::sleep(FRAME), if moving => Msg::Frame,
            _ = refresh.tick() => Msg::Refresh,
            _ = clock.tick() => Msg::Tick,
        };
        app.now = paapeos_core::model::time::now_unix();
        pending = app.update(message);
        keeping.note(&app);
    };
    stop.store(true, Ordering::Relaxed);
    outcome
}

/// A failure in one line: what happened and its code.
fn short(error: &ClientError, texts: &Texts) -> String {
    failure::told(error, texts).short()
}

/// What a call's answer says: the action's own sentence when it was done
/// and leads somewhere, the sentence of
/// the screen the server answered with otherwise, an error when it was
/// refused.
fn said(ran: &paapeos_client::Ran) -> Result<Option<String>, String> {
    use paapeos_core::api::commands::CommandAnswer;
    use paapeos_core::presentation::ui::Block;
    let sentence = |screen: &paapeos_core::presentation::ui::Screen| {
        screen.blocks.iter().find_map(|block| match block {
            Block::Notice { text, detail, .. } => Some(match detail {
                Some(detail) => format!("{text} · {detail}"),
                None => text.clone(),
            }),
            _ => None,
        })
    };
    match &ran.answer {
        CommandAnswer::Done { message, .. } => Ok(message.clone()),
        CommandAnswer::Screen { screen } if ran.status < 300 => Ok(sentence(screen)),
        CommandAnswer::Screen { screen } => {
            Err(sentence(screen).unwrap_or_else(|| screen.title.clone()))
        }
        _ => Ok(None),
    }
}
