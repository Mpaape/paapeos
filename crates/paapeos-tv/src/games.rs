//! The games of the house on a television (ADR 50): what the server's games
//! screens become, what choosing a thing there does on each kind of
//! television, and the sentence of each step. Nothing is added: a row is
//! there only when the server's screen has it.

use crate::draw::{Band, Hero};
use crate::page::{Item, Leads, Page, Part, PictureRef, Row, Shape};
use crate::watch::{Mark, Screen as Told};
use crate::words::Tr;
use paapeos_core::api::actions::{CallAnswer, ErrorBody, Operation, OperationState};
use paapeos_core::consoles::ConvertersView;
use paapeos_core::gaming::{ComputerStatus, ComputersView, GameComputer, GameTile, Reason};
use paapeos_core::model::Health;
use paapeos_core::presentation::ui::{Block, Card, CardStyle, Cell, Command, Screen, Target, Tone};
use paapeos_core::Section;

/// How many games the row of the home screen shows.
pub const ON_HOME: usize = 8;

/// How many games of the library are asked for at a time.
pub const PAGE: usize = 60;

/// How many the row of the library holds at most: past them a game is found
/// by its name, sooner than by walking.
pub const SHELF: usize = 180;

/// How many a search shows.
pub const FOUND: usize = 12;

/// How far from the end of the row focus is when more of it is asked for.
pub const AHEAD: usize = 12;

/// The action of the server's catalogue that wakes a computer (ADR 50).
pub const WAKE: &str = "gaming_wake";

/// The action that plays a game on the computer it chooses, waking it.
pub const PLAY: &str = "gaming_play";

/// The action that ends what a computer streams.
pub const RELEASE: &str = "gaming_release";

/// The action that stops waiting for one: its button says one is waking.
const STOP: &str = "gaming_wake_cancel";

/// Where the page that says how to play on a computer begins.
const PLAY_PAGE: &str = "/games/computers/";

/// What runs this application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    /// A Samsung television.
    Tizen,
    /// An Android television, through its host application.
    Android,
    /// Neither: a browser.
    Browser,
}

/// Something of the games that can be chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Play {
    /// A gaming computer.
    Computer(Computer),
    /// A game of the gaming computers, whichever of them has it.
    Game(Game),
    /// Give this computer back: what it streams is ended.
    GiveBack(Computer),
    /// A game of a library.
    Title(Title),
    /// A console on a video converter.
    Console(crate::consoles::Console),
}

/// A game of the gaming computers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    /// What the server knows it by.
    pub id: String,
    /// Its name.
    pub name: String,
}

/// A gaming computer, as the server's screen has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Computer {
    /// Its id, which the wake-up takes.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// What it is doing.
    pub power: Power,
    /// Whether the screen offers this caller its wake-up.
    pub may_wake: bool,
    /// The game chosen, when one was and not the computer alone.
    pub game: Option<String>,
}

/// What a computer is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    /// Nothing answers: off, asleep or out of reach.
    Off,
    /// It answers, and streams or not.
    On,
    /// A wake-up is being waited for.
    Waking,
    /// The server could not tell.
    Unknown,
}

/// A game of a library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Title {
    /// Its name.
    pub name: String,
    /// Its page in the library, where it is played.
    pub address: Option<String>,
}

/// The picture a card names, when it is the cover of a game
/// (`/api/v1/games/{service}/{id}/cover`).
///
/// # Examples
///
/// ```
/// use paapeos_tv::games::cover;
///
/// let picture = cover("/api/v1/games/library/7/cover").unwrap();
/// assert_eq!((picture.source.as_str(), picture.item.as_str()), ("library", "7"));
/// assert_eq!(cover("/api/v1/games/library/seven/cover"), None);
/// ```
#[must_use]
pub fn cover(path: &str) -> Option<PictureRef> {
    let (source, id) = path
        .strip_prefix("/api/v1/games/")?
        .strip_suffix("/cover")?
        .split_once('/')?;
    let number = !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
    (number && !source.is_empty()).then(|| PictureRef {
        source: source.to_owned(),
        item: id.to_owned(),
        kind: "cover",
        width: 0,
    })
}

/// The computer a row of the server's table leads to the page of.
fn played_on(cells: &[Cell]) -> Option<&str> {
    cells.iter().find_map(|cell| match cell {
        Cell::Link { url, .. } => url
            .strip_prefix(PLAY_PAGE)?
            .split_once("/play")
            .map(|(id, _)| id),
        _ => None,
    })
}

/// The computers of a games screen: the table whose cells lead to the page
/// that says how to play on each, one row for each app of each.
#[must_use]
pub fn computers(screen: &Screen) -> Vec<(Computer, String)> {
    let mut found: Vec<(Computer, String)> = Vec::new();
    for block in &screen.blocks {
        let Block::Table { rows, .. } = block else {
            continue;
        };
        for cells in rows {
            let Some(id) = played_on(cells) else {
                continue;
            };
            // Further rows of a computer are only its further apps.
            if found.iter().any(|(computer, _)| computer.id == id) {
                continue;
            }
            let Some(Cell::Text { text: name }) = cells.first() else {
                continue;
            };
            let mut power = Power::Unknown;
            let mut state = String::new();
            let mut may_wake = false;
            for cell in cells {
                match cell {
                    Cell::Status { health, label } => {
                        power = match health {
                            Health::Unknown => Power::Off,
                            _ => Power::On,
                        };
                        state.clone_from(label);
                    }
                    Cell::Warning { text } => state.clone_from(text),
                    Cell::Command {
                        command: Command::Call { action, .. },
                        ..
                    } if action == WAKE => may_wake = true,
                    Cell::Command {
                        command: Command::Call { action, .. },
                        ..
                    } if action == STOP => power = Power::Waking,
                    _ => {}
                }
            }
            // The wait's button is after the state it overrides.
            found.push((
                Computer {
                    id: id.to_owned(),
                    name: name.clone(),
                    power,
                    may_wake,
                    game: None,
                },
                state,
            ));
        }
    }
    found
}

fn computer_item((computer, state): (Computer, String), tr: Tr) -> Item {
    let health = match computer.power {
        Power::Off => Health::Unknown,
        Power::On => Health::Up,
        Power::Waking => Health::Degraded,
        Power::Unknown => Health::Down,
    };
    let state = if computer.power == Power::Off && computer.may_wake {
        format!("{state}, {}", tr.wakes_from_here)
    } else {
        state
    };
    Item {
        title: computer.name.clone(),
        status: (!state.is_empty()).then_some((health, state)),
        leads: Leads::Play(Play::Computer(computer)),
        ..Item::default()
    }
}

/// The game of the gaming computers a card leads to.
fn to_play(card: &Card) -> Option<Game> {
    match &card.target {
        Some(Target::GamePlay { game, .. }) => Some(Game {
            id: game.clone(),
            name: card.title.clone(),
        }),
        _ => None,
    }
}

/// The games of the gaming computers, as the server's games screen has them,
/// each with where it would be played now.
#[must_use]
pub fn on_computers(games: &Screen) -> Vec<Item> {
    let cards = games.blocks.iter().filter_map(|block| match block {
        Block::Cards { cards, .. } => Some(cards),
        _ => None,
    });
    cards
        .flatten()
        .filter_map(|card| {
            Some(Item {
                leads: Leads::Play(Play::Game(to_play(card)?)),
                subtitle: card.subtitle.clone(),
                ..title_item(card)
            })
        })
        .collect()
}

fn title_item(card: &Card) -> Item {
    Item {
        title: card.title.clone(),
        subtitle: card.eyebrow.clone(),
        picture: card.own_image().and_then(cover),
        leads: Leads::Play(Play::Title(Title {
            name: card.title.clone(),
            address: card.url.clone(),
        })),
        ..Item::default()
    }
}

/// The games of some screens: the posters of their libraries.
pub fn titles<'a>(screens: impl IntoIterator<Item = &'a Screen>) -> Vec<Item> {
    screens
        .into_iter()
        .flat_map(|screen| &screen.blocks)
        .filter_map(|block| match block {
            Block::Cards {
                style: CardStyle::Poster,
                cards,
                ..
            } => Some(cards),
            _ => None,
        })
        .flatten()
        .filter(|card| to_play(card).is_none())
        .map(title_item)
        .collect()
}

/// The games the house played last, as the server's games screen has them:
/// its one row that slides.
#[must_use]
pub fn played(games: &Screen) -> Vec<Item> {
    let shelves = games.blocks.iter().filter_map(|block| match block {
        Block::Cards {
            style: CardStyle::Shelf,
            cards,
            ..
        } => Some(cards),
        _ => None,
    });
    shelves.flatten().map(title_item).collect()
}

/// The row of them for the home screen; `None` when there are none.
#[must_use]
pub fn played_row(games: &Screen, tr: Tr) -> Option<Band> {
    let mut items = played(games);
    items.truncate(ON_HOME);
    row(tr.continue_playing, Shape::Cover, items)
}

/// The libraries of a screen that did not answer, by name.
#[must_use]
pub fn silent(screen: &Screen) -> Vec<String> {
    screen
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Notice {
                title,
                tone: Tone::Failed,
                ..
            } => Some(title.clone()),
            _ => None,
        })
        .collect()
}

/// What is said of a library that did not answer.
#[must_use]
pub fn is_silent(name: &str, tr: Tr) -> String {
    format!("{name}: {}", tr.it_is_not_answering_now)
}

/// What a search of the libraries of games found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// The games.
    pub titles: Vec<Item>,
    /// The libraries that did not answer.
    pub silent: Vec<String>,
}

impl Found {
    /// What the server's screen of a search says; none in a house without a
    /// library.
    #[must_use]
    pub fn read(screen: &Screen) -> Option<Found> {
        let found = Found {
            titles: titles([screen]),
            silent: silent(screen),
        };
        let answered = screen
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Hero { .. }));
        (answered || found != Found::default()).then_some(found)
    }
}

/// How the row of the library ends after the `held` games of it, the last of
/// them from `page`: where the next page begins while there is room for it,
/// and past that the way to find a game by its name.
#[must_use]
pub fn end(page: Option<&Screen>, held: usize, tr: Tr) -> (Option<usize>, Option<Item>) {
    let next = page
        .into_iter()
        .flat_map(|screen| &screen.blocks)
        .filter_map(|block| match block {
            Block::Table { rows, .. } => Some(rows.iter().flatten()),
            _ => None,
        })
        .flatten()
        .find_map(|cell| match cell {
            Cell::Open {
                target: Target::GameLibrary { offset, .. },
                ..
            } => *offset,
            _ => None,
        });
    match next {
        Some(next) if held < SHELF => (Some(next), None),
        Some(_) => {
            let find = Item {
                title: tr.find_another_game.to_owned(),
                leads: Leads::Search,
                ..Item::default()
            };
            (None, Some(find))
        }
        None => (None, None),
    }
}

/// The band of the library, which is the last of the shelves.
#[must_use]
pub fn shelf(bands: &[Band]) -> Option<usize> {
    bands
        .iter()
        .rposition(|band| matches!(band, Band::Part(Part::Row(row)) if row.shape == Shape::Game))
}

fn row(title: &str, shape: Shape, items: Vec<Item>) -> Option<Band> {
    (!items.is_empty()).then(|| {
        Band::Part(Part::Row(Row {
            title: title.to_owned(),
            note: None,
            shape,
            items,
        }))
    })
}

/// The game presented large, with what this television does with it.
fn hero(eyebrow: &str, item: &Item, device: Device, tr: Tr) -> Band {
    let facts = match device {
        Device::Android => tr.it_opens_in_the_application_this,
        Device::Tizen | Device::Browser => tr.it_does_not_open_on_this,
    };
    let play = Item {
        title: tr.play.to_owned(),
        ..item.clone()
    };
    Band::Hero(Hero {
        eyebrow: eyebrow.to_owned(),
        title: item.title.clone(),
        line: item.subtitle.clone().unwrap_or_default(),
        facts: facts.to_owned(),
        actions: vec![Item {
            picture: None,
            ..play
        }],
        ..Hero::default()
    })
}

/// The place of the games, from the server's games screen and, when it
/// answered them, the searches for the favourites and for the library, a
/// page after another, and its consoles: the game presented large, what was
/// played last, where to play, the favourites and the library.
#[must_use]
pub fn place(
    games: &Screen,
    favourites: Option<&Screen>,
    library: &[Screen],
    consoles: Option<&ConvertersView>,
    device: Device,
    tr: Tr,
) -> Vec<Band> {
    let played = played(games);
    let favourites = titles(favourites);
    let added = titles(Some(games));
    let (_, find) = end(library.last(), titles(library).len(), tr);
    let mut library = titles(library);
    library.extend(find);
    // Without the library's own list, what was added is all that is known.
    let shelf = if library.is_empty() {
        (tr.added_lately, added.clone())
    } else {
        (tr.your_library, library)
    };
    let mut bands = Vec::new();
    if let Some(item) = played.first() {
        bands.push(hero(tr.continue_playing, item, device, tr));
    } else if let Some(item) = favourites.first() {
        bands.push(hero(tr.favourite, item, device, tr));
    } else if let Some(item) = added.first() {
        bands.push(hero(tr.added_lately, item, device, tr));
    }
    bands.extend(row(tr.continue_playing, Shape::Game, played));
    bands.extend(row(
        tr.on_your_gaming_computers,
        Shape::Game,
        on_computers(games),
    ));
    let places = computers(games)
        .into_iter()
        .map(|computer| computer_item(computer, tr))
        .chain(
            consoles
                .into_iter()
                .flat_map(crate::consoles::consoles)
                .map(|console| crate::consoles::tile(console, tr)),
        )
        .collect();
    bands.extend(row(tr.where_to_play, Shape::Computer, places));
    // What else the screen holds: why a library is not there, tiles that
    // are not games, and other tables. The platforms of a library, which come
    // after its count, are left out, and so are the consoles when they are
    // tiles: a tile says itself that its converter does not answer.
    let silent = |title: &str| {
        consoles.is_some_and(|view| {
            view.converters
                .iter()
                .any(|converter| converter.name == title && !converter.consoles.is_empty())
        })
    };
    let mut counted = false;
    let others = Screen {
        blocks: games
            .blocks
            .iter()
            .filter(|block| {
                let platforms = counted;
                counted = matches!(block, Block::Hero { .. });
                match block {
                    Block::Notice { title, .. } => !silent(title),
                    Block::Cards { style, .. } => {
                        !matches!(style, CardStyle::Poster | CardStyle::Shelf)
                    }
                    Block::Table { rows, .. } => {
                        !platforms
                            && !narrows(rows)
                            && !rows.iter().any(|cells| played_on(cells).is_some())
                            && !(consoles.is_some() && of_consoles(rows))
                    }
                    _ => false,
                }
            })
            .cloned()
            .collect(),
        ..games.clone()
    };
    bands.extend(Page::from_screen(&others).parts.into_iter().map(Band::Part));
    bands.extend(row(tr.favourites, Shape::Game, favourites));
    bands.extend(row(shelf.0, Shape::Game, shelf.1));
    bands
}

/// Whether a table only leads to searches of the library, such as the one of
/// the favourites: a television has its own rows for that and would only show
/// the links as words.
fn narrows(rows: &[Vec<Cell>]) -> bool {
    let mut cells = rows.iter().flatten().peekable();
    cells.peek().is_some()
        && cells.all(|cell| {
            matches!(
                cell,
                Cell::Open {
                    target: Target::GameLibrary { .. },
                    ..
                }
            )
        })
}

/// Whether a table is the one of the consoles: each leads to its converter.
fn of_consoles(rows: &[Vec<Cell>]) -> bool {
    rows.iter().flatten().any(|cell| {
        matches!(
            cell,
            Cell::Open {
                target: Target::Converter { .. },
                ..
            }
        )
    })
}

/// Whether the server has nothing of games set up: its screen only says how
/// to configure it, which is not for a television.
#[must_use]
pub fn unset(games: &Screen) -> bool {
    games.blocks.iter().all(|block| {
        matches!(
            block,
            Block::Notice {
                tone: Tone::NotConfigured,
                ..
            }
        )
    })
}

/// The row of the home screen: the games of the computers and the first the
/// library can play, then the computers; `None` when the server has neither.
#[must_use]
pub fn home_row(games: &Screen, playable: Option<&Screen>, tr: Tr) -> Option<Band> {
    let mut items = on_computers(games);
    items.extend(titles(playable));
    items.truncate(ON_HOME);
    items.extend(
        computers(games)
            .into_iter()
            .map(|computer| computer_item(computer, tr)),
    );
    row(tr.games, Shape::Cover, items)
}

/// The address to open a game with, or why it does not open here.
///
/// # Errors
///
/// The sentence to show on a television that has nothing to open it with.
pub fn open_title(title: &Title, device: Device, tr: Tr) -> Result<&str, String> {
    match (device, &title.address) {
        (Device::Android, Some(address)) => Ok(address),
        (Device::Android, None) | (Device::Tizen | Device::Browser, _) => {
            Err(tr.game_does_not_open_on_this.replace("{game}", &title.name))
        }
    }
}

/// What a television that opens no address says of a link, a video's too.
#[must_use]
pub fn link_refused(tr: Tr) -> &'static str {
    tr.links_and_videos_are_not_available
}

/// What an Android television says once it was asked to open a link:
/// `video` is the name of the video application that took it.
#[must_use]
pub fn link_opened(opened: bool, video: Option<&str>, tr: Tr) -> String {
    match (opened, video) {
        (true, Some(name)) => tr.opening_the_video_in_app.replace("{app}", name),
        (true, None) => tr.opening_another_application.to_owned(),
        (false, _) => tr.no_application_on_this_television_opens.to_owned(),
    }
}

/// What choosing a game of the gaming computers does.
#[derive(Debug, Clone, PartialEq)]
pub enum Chosen {
    /// One computer has it, and it can be played there: go on at once.
    Go(Computer),
    /// There is something to choose, or something to read first.
    Page(Vec<Band>),
}

/// The computer `one`, to play `game` on.
fn played_there(one: &GameComputer, game: &str) -> Computer {
    Computer {
        id: one.id.clone(),
        name: one.name.clone(),
        power: match one.reason {
            Reason::Waking => Power::Waking,
            Reason::Off | Reason::MayNotWake | Reason::CannotWake => Power::Off,
            Reason::Unread => Power::Unknown,
            _ => Power::On,
        },
        may_wake: one.reason == Reason::Off,
        game: Some(game.to_owned()),
    }
}

/// What choosing `tile` does: the server chose the computer, and says why.
/// With one computer that can be played on there is nothing to ask; else the
/// page has the best one first, the others under it, and giving back what
/// this account left running.
#[must_use]
pub fn chosen(tile: &GameTile, tr: Tr) -> Chosen {
    let best = tile
        .computers
        .iter()
        .find(|one| Some(&one.id) == tile.computer.as_ref());
    if let (Some(best), [_], Reason::Free | Reason::Off | Reason::Waking) =
        (best, tile.computers.as_slice(), tile.reason)
    {
        return Chosen::Go(played_there(best, &tile.id));
    }
    let mut actions = Vec::new();
    if let Some(best) = best {
        actions.push(Item {
            title: if tile.reason == Reason::Yours {
                tr.continue_word
            } else {
                tr.play
            }
            .to_owned(),
            leads: Leads::Play(Play::Computer(played_there(best, &tile.id))),
            ..Item::default()
        });
    }
    let left = |one: &&GameComputer| {
        one.may_release && matches!(one.reason, Reason::Yours | Reason::OtherGame)
    };
    actions.extend(tile.computers.iter().filter(left).map(|one| Item {
        title: tr.give_computer_back.replace("{computer}", &one.name),
        leads: Leads::Play(Play::GiveBack(played_there(one, &tile.id))),
        ..Item::default()
    }));
    if actions.is_empty() {
        actions.push(Item {
            title: tr.return_word.to_owned(),
            leads: Leads::Back,
            ..Item::default()
        });
    }
    let mut bands = vec![Band::Hero(Hero {
        page: true,
        eyebrow: tr.on_your_gaming_computers.to_owned(),
        title: tile.name.clone(),
        line: tile.text.clone(),
        actions,
        ..Hero::default()
    })];
    // The only computer that has it is no change.
    let several = tile.computers.len() > 1;
    let others = tile
        .computers
        .iter()
        .filter(|one| several && Some(&one.id) != tile.computer.as_ref())
        .map(|one| Item {
            title: one.name.clone(),
            // Few words on a tile: choosing it says the whole sentence.
            status: Some(match one.reason {
                Reason::Free => (Health::Up, tr.computer_free.to_owned()),
                Reason::Waking => (Health::Degraded, tr.computer_waking.to_owned()),
                Reason::Off => {
                    let words = format!("{}, {}", tr.computer_off, tr.wakes_from_here);
                    (Health::Unknown, words)
                }
                Reason::MayNotWake | Reason::CannotWake => {
                    (Health::Unknown, tr.computer_off.to_owned())
                }
                Reason::Yours | Reason::Busy | Reason::OtherGame => {
                    (Health::Degraded, tr.computer_in_use.to_owned())
                }
                _ => (Health::Down, one.text.clone()),
            }),
            leads: Leads::Play(Play::Computer(played_there(one, &tile.id))),
            ..Item::default()
        })
        .collect();
    bands.extend(row(tr.change_computer, Shape::Computer, others));
    Chosen::Page(bands)
}

/// What choosing a computer does first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Begin {
    /// Open the streaming application.
    Open,
    /// Ask the server to wake it, then follow.
    Wake,
    /// Somebody asked already: wait with them.
    Follow,
    /// It is off and this television may not wake it.
    NotAllowed,
}

/// `computer` as the computers' own answer has it now. The games screen may
/// be minutes old, and does not say that one is waking to whoever may not
/// wake it.
#[must_use]
pub fn now(view: &ComputersView, computer: Computer) -> Computer {
    let Some(seen) = view.computers.iter().find(|one| one.id == computer.id) else {
        return computer;
    };
    let power = match &seen.state {
        _ if seen.waking => Power::Waking,
        Section::Ready(state) if state.status == ComputerStatus::Off => Power::Off,
        Section::Ready(_) => Power::On,
        _ => Power::Unknown,
    };
    Computer {
        power,
        may_wake: seen.may_wake,
        ..computer
    }
}

/// Where choosing `computer` begins.
#[must_use]
pub fn begin(computer: &Computer) -> Begin {
    match computer.power {
        Power::On | Power::Unknown => Begin::Open,
        Power::Waking => Begin::Follow,
        Power::Off if computer.may_wake => Begin::Wake,
        Power::Off => Begin::NotAllowed,
    }
}

/// Where choosing a computer stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// The wake-up is on its way.
    Waking,
    /// It is off, and may not be woken from here.
    NotAllowed,
    /// The wake-up ended without it answering, and why; empty when nothing
    /// is known that a household can use.
    Asleep(String),
    /// The game is not played there now, and the server says why.
    Refused(String),
    /// The streaming application is being opened.
    Opening(String),
    /// It was opened.
    Opened(String),
    /// It was opened a while ago, and the computer still streams nothing.
    Unused(String),
    /// The package names no streaming application.
    NoApplication,
    /// The one it names is not on this television.
    Absent(String),
    /// It did not open.
    NotOpened(String),
}

impl Step {
    /// Whether nothing else happens by itself after this step.
    #[must_use]
    pub fn is_last(&self) -> bool {
        !matches!(self, Step::Waking | Step::Opening(_))
    }
}

/// The screen of a step of `computer`; `woke` says whether it was woken on
/// the way.
#[must_use]
pub fn told(computer: &Computer, step: &Step, woke: bool, tr: Tr) -> Told {
    let named = |words: &str| words.replace("{computer}", &computer.name);
    // Nobody saw a computer ready that the server could not read.
    let ready = if computer.power == Power::Unknown && !woke {
        computer.name.clone()
    } else {
        named(tr.computer_is_ready)
    };
    let mut steps = Vec::new();
    if woke {
        steps.push((Mark::Done, named(tr.computer_woke_up)));
    }
    let (heading, words) = match step {
        Step::Waking => {
            steps.push((Mark::Doing, tr.waiting_for_it_to_answer.to_owned()));
            (named(tr.waking_computer), String::new())
        }
        Step::NotAllowed => (
            named(tr.computer_is_off),
            tr.this_television_may_not_wake_it.to_owned(),
        ),
        Step::Asleep(why) => (
            named(tr.computer_did_not_wake_up),
            if why.is_empty() {
                tr.try_again_or_turn_it_on.to_owned()
            } else {
                why.clone()
            },
        ),
        Step::Refused(why) => (why.clone(), String::new()),
        Step::Opening(app) => {
            steps.push((Mark::Doing, tr.opening_app.replace("{app}", app)));
            (ready, String::new())
        }
        Step::Opened(app) => {
            steps.push((Mark::Done, tr.app_was_opened.replace("{app}", app)));
            (ready, named(tr.choose_computer_and_your_game_there))
        }
        Step::Unused(app) => {
            steps.push((Mark::Done, tr.app_was_opened.replace("{app}", app)));
            (ready, tr.pair_this_television_once.to_owned())
        }
        Step::NoApplication => (ready, tr.no_streaming_application_is_set_for.to_owned()),
        // These begin with the application's name, which may be "the
        // streaming application".
        Step::Absent(app) => (
            ready,
            sentence(&tr.app_is_not_installed_on_this.replace("{app}", app)),
        ),
        Step::NotOpened(app) => (ready, sentence(&tr.app_did_not_open.replace("{app}", app))),
    };
    Told {
        heading,
        title: words,
        steps,
        leave: if step.is_last() {
            String::new()
        } else {
            tr.return_stays_in_paapeos.to_owned()
        },
        ..Told::default()
    }
}

/// The words with their first letter large.
fn sentence(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// What became of a wake-up, so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wake {
    /// Still waited for: ask about this operation.
    Following(String),
    /// The computer answered.
    Woken,
    /// It did not, and why.
    Failed(String),
}

fn of(operation: &Operation) -> Wake {
    match operation.state {
        OperationState::Succeeded => Wake::Woken,
        // Its detail is the server's own words, for whoever looks after it.
        state if state.is_final() => Wake::Failed(String::new()),
        _ => Wake::Following(operation.id.to_string()),
    }
}

/// Reads the server's answer to asking for the wake-up: the operation, or a
/// refusal.
#[must_use]
pub fn asked(body: &str) -> Wake {
    serde_json::from_str::<CallAnswer>(body).map_or_else(
        |_| Wake::Failed(String::new()),
        |answer| of(&answer.operation),
    )
}

/// Why the server refused an action, in its own sentence, which is in the
/// language this application speaks; empty when it said nothing.
#[must_use]
pub fn refused(body: &str) -> String {
    serde_json::from_str::<ErrorBody>(body).map_or_else(|_| String::new(), |error| error.message)
}

/// Whether the computer `id` answers and streams nothing.
#[must_use]
pub fn is_free(view: &ComputersView, id: &str) -> bool {
    let computer = view.computers.iter().find(|one| one.id == id);
    computer.is_some_and(
        |one| matches!(&one.state, Section::Ready(state) if state.status == ComputerStatus::Free),
    )
}

/// Reads an operation asked about again.
#[must_use]
pub fn followed(operation: &Operation) -> Wake {
    of(operation)
}

/// What the computers' own answer says of a wake-up somebody else asked
/// for; `None` while it is still waited for.
#[must_use]
pub fn answering(view: &ComputersView, id: &str, tr: Tr) -> Option<Wake> {
    let computer = view.computers.iter().find(|one| one.id == id);
    let on = computer.is_some_and(
        |one| matches!(&one.state, Section::Ready(state) if state.status != ComputerStatus::Off),
    );
    if on {
        Some(Wake::Woken)
    } else if computer.is_some_and(|one| one.waking) {
        None
    } else {
        Some(Wake::Failed(tr.it_did_not_answer_the_wake.to_owned()))
    }
}

/// The id a streaming client knows the computer `id` by, when it answered.
#[must_use]
pub fn client_id<'a>(view: &'a ComputersView, id: &str) -> Option<&'a str> {
    match &view.computers.iter().find(|one| one.id == id)?.state {
        Section::Ready(state) => state.client_id.as_deref(),
        _ => None,
    }
}

/// The data a Samsung television gives an application it opens on something,
/// naming the computer by the id its streaming client knows: Moonlight for
/// Tizen reads it and shows that computer's apps. Another application leaves
/// it unread.
#[must_use]
pub fn payload(client_id: &str) -> String {
    let values = serde_json::json!({ "serverUid": client_id }).to_string();
    serde_json::json!({ "values": values }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::api::actions::ErrorBody;
    use paapeos_core::presentation::i18n::Lang;
    use serde_json::json;

    const EN: Tr = crate::words::words(Lang::En);
    const PT: Tr = crate::words::words(Lang::Pt);

    fn screen(blocks: serde_json::Value) -> Screen {
        serde_json::from_value(json!({"module": "apps", "title": "Games", "blocks": blocks}))
            .expect("a screen")
    }

    fn play(computer: &str) -> serde_json::Value {
        json!({"type": "link", "text": "Play", "url": format!("/games/computers/{computer}/play?app=0")})
    }

    /// A command cell as the server writes one.
    fn call(action: &str) -> serde_json::Value {
        let cell = Cell::Command {
            label: "Wake".into(),
            command: Command::call(action, json!({"computer": "x"})),
        };
        serde_json::to_value(cell).expect("a cell")
    }

    fn text(text: &str) -> serde_json::Value {
        json!({"type": "text", "text": text})
    }

    fn state(health: &str, label: &str) -> serde_json::Value {
        json!({"type": "status", "health": health, "label": label})
    }

    fn poster(title: &str, id: u64) -> serde_json::Value {
        json!({"title": title, "eyebrow": "Game Boy", "lines": [], "meters": [],
               "url": format!("https://games.example.org/rom/{id}"),
               "image": format!("/api/v1/games/library/{id}/cover")})
    }

    fn house() -> Screen {
        let empty = json!({"type": "empty"});
        screen(json!([
            {"type": "hero", "eyebrow": "Library", "headline": "3 games", "health": "up", "facts": []},
            {"type": "table", "title": "Platforms", "columns": [], "rows": [[text("Game Boy")]]},
            {"type": "cards", "title": "Added lately", "style": "poster",
             "cards": [poster("Newest", 9)]},
            {"type": "table", "title": "Gaming computers", "columns": [], "rows": [
                [text("Tower"), state("unknown", "Off"), play("tower"), call(WAKE)],
                [text("Tower"), empty, play("tower"), empty],
                [text("Attic"), state("unknown", "Off"), play("attic"), empty],
                [text("Den"), state("up", "Free"), play("den"), empty],
                [text("Cellar"), state("degraded", "Waking"), play("cellar"), call(STOP)],
                [text("Shed"), {"type": "warning", "text": "it answered nonsense"}, play("shed"), empty],
            ]},
        ]))
    }

    fn library(titles: &[(&str, u64)]) -> Screen {
        let cards: Vec<_> = titles.iter().map(|(name, id)| poster(name, *id)).collect();
        screen(json!([{"type": "cards", "title": "", "style": "poster", "cards": cards}]))
    }

    fn rows(bands: &[Band]) -> Vec<(&str, Vec<&str>)> {
        bands
            .iter()
            .filter_map(|band| match band {
                Band::Part(Part::Row(row)) => Some((
                    row.title.as_str(),
                    row.items.iter().map(|item| item.title.as_str()).collect(),
                )),
                _ => None,
            })
            .collect()
    }

    fn computer(power: Power, may_wake: bool) -> Computer {
        Computer {
            id: "tower".into(),
            name: "Tower".into(),
            power,
            may_wake,
            game: None,
        }
    }

    #[test]
    fn the_search_of_the_library_is_not_drawn() {
        let link = json!({"type": "open", "text": "Only favourites",
                          "target": {"kind": "game_library", "favourites": true}});
        let mut games = house();
        games.blocks.splice(
            0..0,
            screen(json!([
                {"type": "form", "title": "", "command": {"action": "open",
                 "target": {"kind": "game_library"}}, "fields": [], "submit": "Search"},
                {"type": "table", "title": "", "columns": [], "rows": [[link]]},
            ]))
            .blocks,
        );
        assert_eq!(
            place(&games, None, &[], None, Device::Tizen, EN),
            place(&house(), None, &[], None, Device::Tizen, EN)
        );
    }

    #[test]
    fn a_computer_is_read_from_its_rows() {
        let found = computers(&house());
        let read: Vec<_> = found
            .iter()
            .map(|(one, state)| (one.id.as_str(), one.power, one.may_wake, state.as_str()))
            .collect();
        assert_eq!(
            read,
            [
                ("tower", Power::Off, true, "Off"),
                ("attic", Power::Off, false, "Off"),
                ("den", Power::On, false, "Free"),
                ("cellar", Power::Waking, false, "Waking"),
                ("shed", Power::Unknown, false, "it answered nonsense"),
            ]
        );
        // A command that is not the wake-up offers none.
        assert!(computers(&screen(
            json!([{"type": "table", "title": "", "columns": [], "rows": [
                [text("Tower"), state("unknown", "Off"), play("tower"), call("another_action")]
            ]}])
        ))
        .iter()
        .all(|(one, _)| !one.may_wake));
    }

    #[test]
    fn the_place_has_the_game_large_then_where_to_play_then_the_shelves() {
        let favourites = library(&[("Loved", 1)]);
        let all = library(&[("Alpha", 2), ("Beta", 3)]);
        let bands = place(&house(), Some(&favourites), &[all], None, Device::Tizen, EN);
        let Band::Hero(hero) = &bands[0] else {
            panic!("a game large: {bands:?}");
        };
        assert_eq!(
            (
                hero.eyebrow.as_str(),
                hero.title.as_str(),
                hero.line.as_str()
            ),
            ("Favourite", "Loved", "Game Boy")
        );
        assert_eq!(hero.facts, "It does not open on this television.");
        assert_eq!(hero.actions[0].title, "Play");
        assert_eq!(
            rows(&bands),
            [
                (
                    "Where to play",
                    vec!["Tower", "Attic", "Den", "Cellar", "Shed"]
                ),
                ("Favourites", vec!["Loved"]),
                ("Your library", vec!["Alpha", "Beta"]),
            ]
        );
        let Band::Part(Part::Row(places)) = &bands[1] else {
            panic!("the computers");
        };
        assert_eq!(
            places.items[0].status,
            Some((Health::Unknown, "Off, wakes from here".into()))
        );
        assert_eq!(
            places.items[1].status,
            Some((Health::Unknown, "Off".into()))
        );
        let Band::Part(Part::Row(shelf)) = &bands[3] else {
            panic!("the library");
        };
        assert_eq!(
            shelf.items[0].picture,
            cover("/api/v1/games/library/2/cover")
        );

        // With no favourite and no answer to the search, what was added.
        let bands = place(&house(), None, &[], None, Device::Android, PT);
        assert!(matches!(&bands[0], Band::Hero(hero)
            if hero.title == "Newest" && hero.eyebrow == "Adicionado há pouco"));
        assert_eq!(rows(&bands)[1], ("Adicionado há pouco", vec!["Newest"]));
    }

    #[test]
    fn what_was_played_last_comes_first() {
        let mut games = house();
        let shelf = json!([{"type": "cards", "title": "Continue playing", "style": "shelf",
                            "cards": [poster("Yesterday", 5), poster("Before", 6)]}]);
        games.blocks.splice(0..0, screen(shelf).blocks);
        let favourites = library(&[("Loved", 1)]);
        let bands = place(&games, Some(&favourites), &[], None, Device::Tizen, EN);
        assert!(matches!(&bands[0], Band::Hero(hero)
            if hero.title == "Yesterday" && hero.eyebrow == "Continue playing"));
        assert_eq!(
            rows(&bands)[0],
            ("Continue playing", vec!["Yesterday", "Before"])
        );
        assert_eq!(rows(&bands).len(), 4, "{bands:?}");
        let home = played_row(&games, EN).expect("a row");
        assert_eq!(home.items()[0].title, "Yesterday");
        // Only the server's own row counts as played.
        assert_eq!(played_row(&house(), EN), None);
    }

    #[test]
    fn nothing_the_server_did_not_send_is_drawn() {
        assert!(place(&screen(json!([])), None, &[], None, Device::Tizen, EN).is_empty());
        assert_eq!(home_row(&screen(json!([])), None, EN), None);
        assert!(!unset(&house()));
        let hint = |tone: &str| {
            screen(
                json!([{"type": "notice", "title": "Games", "tone": tone, "text": "",
                "detail": null, "code": null}]),
            )
        };
        assert!(unset(&hint("not_configured")) && !unset(&hint("failed")));
        // The consoles, with the input each is on, are read here.
        let consoles = screen(json!([
            {"type": "table", "title": "Consoles", "columns": [], "rows": [
                [text("Console"), state("up", "Chosen"), {"type": "empty"}, text("choose HDMI 2")]]},
        ]));
        assert!(!unset(&consoles));
        let bands = place(&consoles, None, &[], None, Device::Tizen, EN);
        assert_eq!(rows(&bands), [("Consoles", vec!["Console"])]);
        // Why a library is not there is said; tiles that are not games stay.
        let other = screen(json!([
            {"type": "notice", "title": "Games", "tone": "failed", "text": "It did not answer.",
             "detail": null, "code": null},
            {"type": "cards", "title": "Consoles", "style": "panel",
             "cards": [{"title": "Console", "lines": [], "meters": []}]},
        ]));
        let bands = place(&other, None, &[], None, Device::Tizen, EN);
        assert!(matches!(&bands[0], Band::Part(Part::Notice { .. })));
        assert_eq!(rows(&bands), [("Consoles", vec!["Console"])]);
    }

    #[test]
    fn the_consoles_are_tiles_after_the_computers_and_no_table() {
        let converter = |answers: bool| -> ConvertersView {
            serde_json::from_value(json!({"converters": [{
                "id": "converter", "name": "Converter", "reachable": answers, "slot": null,
                "resolution": null, "scanlines": false, "filters": [], "resolutions": [],
                "may_act": true, "error": null, "consoles": [
                    {"id": "console-1", "name": "Console", "slot": "A", "input": "HDMI 2",
                     "current": false}]}]}))
            .expect("the converters")
        };
        let mut games = house();
        let more = screen(json!([
            {"type": "notice", "title": "Converter", "tone": "failed", "text": "It is away.",
             "detail": null, "code": null},
            {"type": "table", "title": "Consoles", "columns": [], "rows": [
                [{"type": "open", "text": "Console",
                  "target": {"kind": "converter", "converter": "converter"}}]]},
        ]));
        games.blocks.extend(more.blocks);
        for answers in [true, false] {
            let bands = place(
                &games,
                None,
                &[],
                Some(&converter(answers)),
                Device::Tizen,
                EN,
            );
            let rows = rows(&bands);
            assert_eq!(rows[0].0, "Where to play");
            assert_eq!(rows[0].1.last(), Some(&"Console"));
            assert_eq!(rows.len(), 2, "{rows:?}");
            // Its tile says that it does not answer.
            assert!(!bands
                .iter()
                .any(|band| matches!(band, Band::Part(Part::Notice { .. }))));
        }
        // Without the consoles' own answer, what the screen says of them.
        let bands = place(&games, None, &[], None, Device::Tizen, EN);
        assert!(rows(&bands).contains(&("Consoles", vec!["Console"])));
    }

    #[test]
    fn a_library_that_is_silent_is_not_one_without_the_game() {
        let found = |blocks| Found::read(&screen(blocks));
        let notice = |tone: &str| {
            json!({"type": "notice", "title": "Library", "tone": tone, "text": "",
                   "detail": null, "code": null})
        };
        assert_eq!(found(json!([notice("not_configured")])), None);
        assert_eq!(
            found(json!([notice("failed")])),
            Some(Found {
                titles: Vec::new(),
                silent: vec!["Library".into()]
            })
        );
        let count = json!({"type": "hero", "eyebrow": "Library", "headline": "0 games",
                           "health": "up", "facts": []});
        assert_eq!(found(json!([count])), Some(Found::default()));
    }

    #[test]
    fn the_library_goes_on_until_a_search_is_shorter() {
        let mut page = library(&[("Alpha", 2)]);
        assert_eq!(end(Some(&page), 1, EN), (None, None), "all of it is here");
        assert_eq!(end(None, 0, EN), (None, None));
        let more = screen(
            json!([{"type": "table", "title": "", "columns": [], "rows": [
            [{"type": "open", "text": "More games",
              "target": {"kind": "game_library", "offset": 60}}]]}]),
        );
        page.blocks.extend(more.blocks);
        assert_eq!(end(Some(&page), SHELF - 1, EN), (Some(60), None));
        let (next, find) = end(Some(&page), SHELF, EN);
        assert_eq!(next, None);
        assert_eq!(find.expect("a way on").leads, Leads::Search);
        // The pages stand one after another in one row.
        let pages = [page, library(&[("Beta", 3)])];
        let bands = place(&house(), None, &pages, None, Device::Tizen, EN);
        let row = shelf(&bands).expect("the library");
        let names: Vec<_> = bands[row].items().iter().map(|one| &one.title).collect();
        assert_eq!(names, ["Alpha", "Beta"]);
    }

    #[test]
    fn the_home_has_eight_playable_games_and_the_computers() {
        let names: Vec<String> = (1..=10).map(|n| format!("Game {n}")).collect();
        let playable: Vec<(&str, u64)> = names.iter().map(String::as_str).zip(1..).collect();
        let row = home_row(&house(), Some(&library(&playable)), EN).expect("a row");
        let Band::Part(Part::Row(row)) = row else {
            panic!("a row");
        };
        assert_eq!(row.title, "Games");
        assert_eq!(row.items.len(), ON_HOME + 5);
        assert_eq!(row.items[7].title, "Game 8");
        assert_eq!(row.items[8].title, "Tower");
    }

    #[test]
    fn a_game_opens_on_android_and_says_so_elsewhere() {
        let title = Title {
            name: "Tetris".into(),
            address: Some("https://games.example.org/rom/7".into()),
        };
        assert_eq!(
            open_title(&title, Device::Android, EN),
            Ok("https://games.example.org/rom/7")
        );
        for device in [Device::Tizen, Device::Browser] {
            let why = open_title(&title, device, EN).unwrap_err();
            assert!(
                why.starts_with("Tetris does not open on this television."),
                "{why}"
            );
        }
        let nowhere = Title {
            address: None,
            ..title
        };
        assert!(open_title(&nowhere, Device::Android, PT).is_err());
    }

    #[test]
    fn a_link_says_what_this_television_does_with_it() {
        assert!(link_refused(EN).contains("not available on this television"));
        assert_eq!(
            link_opened(true, Some("Videos"), EN),
            "Opening the video in Videos."
        );
        assert_eq!(link_opened(true, None, EN), "Opening another application.");
        assert!(link_opened(false, None, EN).starts_with("No application"));
    }

    #[test]
    fn choosing_a_computer_opens_wakes_waits_or_says_why_not() {
        assert_eq!(begin(&computer(Power::On, false)), Begin::Open);
        assert_eq!(begin(&computer(Power::Unknown, false)), Begin::Open);
        assert_eq!(begin(&computer(Power::Waking, false)), Begin::Follow);
        assert_eq!(begin(&computer(Power::Off, true)), Begin::Wake);
        assert_eq!(begin(&computer(Power::Off, false)), Begin::NotAllowed);
    }

    #[test]
    fn every_step_has_its_sentence() {
        let say = |step: &Step, woke| {
            let told = told(&computer(Power::On, false), step, woke, EN);
            let steps: Vec<String> = told.steps.into_iter().map(|(_, words)| words).collect();
            (told.heading, told.title, steps.join(" / "))
        };
        let words = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
        assert_eq!(
            say(&Step::Waking, false),
            words("Waking Tower…", "", "Waiting for it to answer")
        );
        assert_eq!(
            say(&Step::Opening("Player".into()), true),
            words("Tower is ready", "", "Tower woke up / Opening Player")
        );
        assert_eq!(
            say(&Step::Opened("Player".into()), false),
            words(
                "Tower is ready",
                "Choose Tower and your game there.",
                "Player was opened"
            )
        );
        assert_eq!(say(&Step::NotAllowed, false).0, "Tower is off");
        assert!(say(&Step::NotAllowed, false).1.contains("may not wake it"));
        assert_eq!(
            say(&Step::Asleep("no answer".into()), false),
            words("Tower did not wake up", "no answer", "")
        );
        assert_eq!(
            say(&Step::Asleep(String::new()), false).1,
            "Try again, or turn it on by hand."
        );
        assert!(say(&Step::NoApplication, true)
            .1
            .starts_with("No streaming application"));
        assert_eq!(
            say(&Step::Absent("Player".into()), false).1,
            "Player is not installed on this television."
        );
        assert_eq!(
            say(&Step::NotOpened("Player".into()), false).1,
            "Player did not open. Open it from the television's own menu."
        );
        assert_eq!(
            say(&Step::Absent("the application".into()), false).1,
            "The application is not installed on this television."
        );
        let unread = computer(Power::Unknown, false);
        assert_eq!(
            told(&unread, &Step::NoApplication, false, EN).heading,
            "Tower"
        );
        assert!(!Step::Waking.is_last() && !Step::Opening(String::new()).is_last());
        assert!(Step::NoApplication.is_last());
        assert_eq!(
            told(&computer(Power::Off, true), &Step::Waking, false, PT).heading,
            "Acordando Tower…"
        );
    }

    fn operation(state: &str, detail: &str) -> String {
        json!({"operation": {"id": "op-0000000000000001", "action": WAKE, "actor": "tv",
            "state": state, "detail": detail, "created_unix": 1, "updated_unix": 1}})
        .to_string()
    }

    #[test]
    fn a_wake_up_is_followed_to_its_end() {
        let following = Wake::Following("op-0000000000000001".into());
        assert_eq!(asked(&operation("running", "")), following);
        assert_eq!(asked(&operation("succeeded", "")), Wake::Woken);
        // What the server says of it is not a household's to read.
        let failed = Wake::Failed(String::new());
        assert_eq!(asked(&operation("failed", "nothing answered")), failed);
        let refusal = serde_json::to_string(&ErrorBody::new(
            paapeos_core::api::actions::ErrorKind::Forbidden,
            "only an operator may",
        ))
        .unwrap();
        assert_eq!(asked(&refusal), failed);
        assert_eq!(asked("boom"), failed);
    }

    #[test]
    fn a_wake_up_of_somebody_else_is_waited_for() {
        let view = |status: &str, waking: bool| -> ComputersView {
            serde_json::from_value(json!({"computers": [{"id": "tower", "name": "Tower",
                "address": "192.0.2.40:47989", "program": "Client", "apps": [],
                "state": {"state": "ready", "data": {"status": status, "client_id": "abc"}},
                "may_wake": false, "waking": waking}]}))
            .expect("the computers")
        };
        assert_eq!(answering(&view("off", true), "tower", EN), None);
        assert_eq!(
            answering(&view("free", false), "tower", EN),
            Some(Wake::Woken)
        );
        assert!(matches!(
            answering(&view("off", false), "tower", EN),
            Some(Wake::Failed(_))
        ));
        assert_eq!(client_id(&view("free", false), "tower"), Some("abc"));
        assert_eq!(client_id(&view("free", false), "attic"), None);
        // The screen shows one that is waking as on to whoever may not wake
        // it, and may be old: the computers' own answer says how it is.
        let begins =
            |status: &str, waking| begin(&now(&view(status, waking), computer(Power::On, false)));
        assert_eq!(begins("busy", false), Begin::Open);
        assert_eq!(begins("off", true), Begin::Follow);
        assert_eq!(begins("off", false), Begin::NotAllowed);
        let other = Computer {
            id: "den".into(),
            ..computer(Power::On, false)
        };
        assert_eq!(now(&view("off", true), other.clone()), other);
        assert_eq!(payload("abc"), r#"{"values":"{\"serverUid\":\"abc\"}"}"#);
    }

    /// A game on `computers`, played on `computer` for `reason`.
    fn tile(computers: serde_json::Value, computer: Option<&str>, reason: &str) -> GameTile {
        serde_json::from_value(json!({
            "id": "rally", "name": "Rally", "computers": computers, "computer": computer,
            "reason": reason, "text": "The server's sentence"
        }))
        .expect("a tile")
    }

    fn on(id: &str, reason: &str, may_release: bool) -> serde_json::Value {
        json!({"id": id, "name": id, "app": 0, "reason": reason, "text": format!("{id}: {reason}"),
               "may_release": may_release})
    }

    #[test]
    fn a_game_goes_on_at_once_only_when_there_is_nothing_to_choose() {
        for reason in ["free", "off", "waking"] {
            let alone = tile(json!([on("tower", reason, false)]), Some("tower"), reason);
            let Chosen::Go(computer) = chosen(&alone, EN) else {
                panic!("{reason}: nothing to choose");
            };
            assert_eq!(computer.game.as_deref(), Some("rally"));
            assert_eq!(computer.may_wake, reason == "off");
        }
        let read = |tile: GameTile| {
            let Chosen::Page(bands) = chosen(&tile, EN) else {
                panic!("a page: {tile:?}");
            };
            let titles = |band: &Band| -> Vec<String> {
                band.items().iter().map(|item| item.title.clone()).collect()
            };
            bands.iter().map(titles).collect::<Vec<_>>()
        };
        // The best is under the focus, the others can be changed to.
        let two = json!([on("tower", "busy", false), on("attic", "off", false)]);
        assert_eq!(
            read(tile(two, Some("attic"), "off")),
            [vec!["Play"], vec!["tower"]]
        );
        // What this account left running goes on, or is given back.
        let mine = json!([on("tower", "yours", true)]);
        assert_eq!(
            read(tile(mine, Some("tower"), "yours")),
            [vec!["Continue", "Give tower back"]]
        );
        // None can be taken: only the way back, and why.
        let none = json!([on("tower", "busy", true)]);
        assert_eq!(read(tile(none, None, "busy")), [vec!["Return"]]);
    }

    #[test]
    fn the_games_of_the_computers_have_a_row_before_the_computers() {
        let card = json!({"title": "Rally", "lines": [], "meters": [],
            "subtitle": "On Tower, which is free",
            "target": {"kind": "game_play", "game": "rally"}});
        let games = screen(json!([
            {"type": "cards", "title": "On your gaming computers", "style": "poster",
             "cards": [card]},
            {"type": "table", "title": "Gaming computers", "columns": [],
             "rows": [[text("Tower"), play("tower")]]},
        ]));
        assert!(titles([&games]).is_empty(), "it is no game of a library");
        let bands = place(&games, None, &[], None, Device::Tizen, EN);
        let rows: Vec<_> = bands
            .iter()
            .map(|band| {
                band.items()
                    .iter()
                    .map(|item| item.title.as_str())
                    .collect()
            })
            .collect::<Vec<Vec<_>>>();
        assert_eq!(rows, [["Rally"], ["Tower"]]);
        let home = home_row(&games, None, EN).expect("a row");
        assert_eq!(home.items()[0].title, "Rally");
        assert!(matches!(
            &home.items()[0].leads,
            Leads::Play(Play::Game(Game { id, .. })) if id == "rally"
        ));
    }

    #[test]
    fn a_refusal_is_the_servers_sentence_and_an_unused_computer_speaks_of_pairing() {
        let body = json!({"kind": "conflict", "message": "Tower is in use"}).to_string();
        assert_eq!(refused(&body), "Tower is in use");
        assert_eq!(refused("nothing"), "");
        let tower = computer(Power::On, false);
        let said = told(&tower, &Step::Refused("Tower is in use".into()), false, EN);
        assert_eq!(said.heading, "Tower is in use");
        let said = told(&tower, &Step::Unused("Stream app".into()), false, EN);
        assert!(said.title.contains("PIN"), "{}", said.title);
        assert!(Step::Unused(String::new()).is_last() && Step::Refused(String::new()).is_last());
    }
}
