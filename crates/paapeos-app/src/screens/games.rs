//! The game libraries' screens (ADR 26, ADR 50): how many games on how
//! many platforms first, then the platforms and the newest games; and what
//! a search found. A game is a poster, with its cover when the library holds
//! one, and leads to the game's page in its library. Below, the gaming
//! computers (ADR 50): off, free or busy, with a button that wakes one, or
//! gives it back, and a
//! link to the page that says what to open to play; and the consoles behind
//! a video converter (ADR 61), each with a button that chooses it and the
//! input to choose on the television. The games are searched by name and
//! narrowed by platform, favourites and what a browser plays, each a form or
//! a link to the library's screen. What was played last comes first. To a
//! reader who may send a game to a television of the house, a game leads to
//! its own page, with a button for each.

use super::Texts;
use paapeos_core::api::actions::OperationState;
use paapeos_core::consoles::{ConverterEntry, ConvertersView, RESOLUTION, SCANLINES};
use paapeos_core::games::{
    cover_path, Game, GameBrowse, GameQuery, GamesView, SentWhat, Television,
};
use paapeos_core::gaming::{
    ComputerEntry, ComputerStatus, ComputersView, GameComputer, GamesToPlay, Reason,
};
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{
    Block, Card, CardStyle, Cell, Choice, Column, Command, Fact, Field, FieldKind, Screen, Target,
    Tone,
};
use paapeos_core::Section;

/// What to add to the configuration for a library.
pub const GAMES_HINT: &str = "[[services]]\nid = \"games\"\nadapter = \"romm\"\nurl = \"http://192.0.2.31:8080\"\ntoken_file = \"/run/secrets/paapeos/romm\"   # a client API token with platforms.read and roms.read";

/// The poster of a game of the library `service`. It opens the game in its
/// library, or its page here when the reader `sends` games to televisions:
/// that page has the same link.
fn poster(service: &str, game: &Game, subtitle: Option<String>, sends: bool) -> Card {
    let page = (sends && !service.is_empty()).then(|| Target::GameSend {
        source: service.to_string(),
        game: Some(game.id),
        app: None,
    });
    Card {
        title: game.name.clone(),
        eyebrow: (!game.platform.is_empty()).then(|| game.platform.clone()),
        subtitle,
        url: game.url.clone().filter(|_| page.is_none()),
        target: page,
        // A server older than covers does not say which library it is.
        image: (game.has_cover && !service.is_empty()).then(|| cover_path(service, game.id)),
        ..Card::default()
    }
}

/// The library's place that answers `query`, from the game `offset` on.
fn library_target(query: &GameQuery, offset: Option<usize>) -> Target {
    let filled = |text: &Option<String>| text.clone().filter(|text| !text.trim().is_empty());
    Target::GameLibrary {
        search: filled(&query.search),
        platform: filled(&query.platform),
        favourites: query.favourites,
        playable: query.playable,
        offset,
    }
}

/// The search over the libraries, and favourites and what a browser plays
/// as two links: each keeps the rest of `query` and starts at the first page.
fn search_blocks(tx: &Texts, query: &GameQuery) -> Vec<Block> {
    let mut search = Field::new("search", tx.t("games.search_label"), FieldKind::Text);
    search.value = query.search.clone().unwrap_or_default();
    let without_search = GameQuery {
        search: None,
        ..query.clone()
    };
    let link = |on: bool, only: &str, all: &str, narrowed: GameQuery| Cell::Open {
        text: tx.t(if on { all } else { only }),
        target: library_target(&narrowed, None),
    };
    let favourites = link(
        query.favourites,
        "games.only_favourites",
        "games.all_favourites",
        GameQuery {
            favourites: !query.favourites,
            ..query.clone()
        },
    );
    let playable = link(
        query.playable,
        "games.only_playable",
        "games.all_playable",
        GameQuery {
            playable: !query.playable,
            ..query.clone()
        },
    );
    vec![
        Block::Form {
            title: String::new(),
            note: None,
            command: Command::Open {
                target: Box::new(library_target(&without_search, None)),
            },
            fields: vec![search],
            submit: tx.t("games.search"),
            error: None,
        },
        Block::Table {
            title: String::new(),
            note: None,
            columns: vec![Column::text(String::new()), Column::text(String::new())],
            rows: vec![vec![favourites, playable]],
        },
    ]
}

/// Where to set the address a game is opened at, when a library's games have
/// no link (a `url` only the server reaches is never one). It is a line of
/// configuration, so it is told only to whoever may act, on whatever device.
fn no_link(tx: &Texts, service: &str, name: &str, games: &[Game]) -> Option<Block> {
    let may_set = tx.caller.is_some_and(|caller| caller.role.may_act());
    let none_opens = !games.is_empty() && games.iter().all(|game| game.url.is_none());
    (may_set && none_opens).then(|| Block::Notice {
        title: name.to_string(),
        tone: Tone::NotConfigured,
        text: tx.t("games.no_link"),
        detail: Some(tx.t("games.no_link_hint").replace("{service}", service)),
        code: Some("[services.options]\npublic_url = \"https://games.example.org\"".to_string()),
    })
}

/// The games each library says were played last: one row that slides, first
/// on the screen, and nothing when there are none.
fn played_blocks(tx: &Texts, view: &GamesView, sends: bool) -> Vec<Block> {
    let mut blocks = Vec::new();
    for entry in &view.libraries {
        match &entry.played {
            Section::Ready(played) if !played.is_empty() => blocks.push(Block::Cards {
                title: tx.t("games.played"),
                style: CardStyle::Shelf,
                cards: played
                    .iter()
                    .map(|game| {
                        let at = game.last_played.as_deref().map(format::timestamp);
                        poster(&entry.id, game, at, sends)
                    })
                    .collect(),
            }),
            // A library that does not answer at all says so once, below.
            Section::Failed(failure) if entry.library.ready().is_some() => {
                blocks.push(tx.failed(tx.t("games.played"), failure));
            }
            _ => {}
        }
    }
    blocks
}

/// The libraries' blocks, without the screen around them.
#[must_use]
pub fn games_blocks(tx: &Texts, view: &GamesView, sends: bool) -> Vec<Block> {
    let title = tx.t("games.title");
    if view.libraries.is_empty() {
        return vec![tx.not_configured(title, GAMES_HINT.to_string())];
    }
    let mut blocks = Vec::new();
    for entry in &view.libraries {
        let library = match &entry.library {
            Section::Ready(library) => library,
            Section::NotConfigured => continue,
            Section::Failed(failure) => {
                blocks.push(tx.failed(entry.name.clone(), failure));
                continue;
            }
        };
        blocks.push(Block::Hero {
            eyebrow: entry.name.clone(),
            headline: tx.count("games.count", library.games),
            health: Health::Up,
            facts: vec![
                Fact {
                    value: library.platforms.len().to_string(),
                    label: tx.t("games.platforms"),
                },
                Fact {
                    value: format::bytes(tx.lang, library.bytes()),
                    label: tx.t("games.size"),
                },
            ],
        });
        if library.platforms.is_empty() {
            blocks.push(tx.empty(tx.t("games.platforms_title")));
            continue;
        }
        blocks.push(Block::Table {
            title: tx.t("games.platforms_title"),
            note: None,
            columns: vec![
                Column::text(tx.t("games.col.platform")),
                Column::number(tx.t("games.col.games")),
                Column::number(tx.t("games.size")),
            ],
            rows: library
                .platforms
                .iter()
                .map(|platform| {
                    let its_games = GameQuery {
                        platform: Some(platform.slug.clone()),
                        ..GameQuery::default()
                    };
                    let name = if platform.slug.is_empty() {
                        Cell::text(platform.name.clone())
                    } else {
                        Cell::Open {
                            text: platform.name.clone(),
                            target: library_target(&its_games, None),
                        }
                    };
                    vec![
                        name,
                        Cell::text(platform.games.to_string()),
                        Cell::text(format::bytes(tx.lang, platform.bytes)),
                    ]
                })
                .collect(),
        });
        if !library.recent.is_empty() {
            blocks.push(Block::Cards {
                title: tx.t("games.recent"),
                style: CardStyle::Poster,
                cards: library
                    .recent
                    .iter()
                    .map(|game| {
                        let added = game.added.as_deref().map(format::timestamp);
                        poster(&entry.id, game, added, sends)
                    })
                    .collect(),
            });
            blocks.extend(no_link(tx, &entry.id, &entry.name, &library.recent));
        }
    }
    blocks
}

/// What to add to the configuration for a gaming computer.
pub const COMPUTERS_HINT: &str = "[[services]]\nid = \"tower\"\nadapter = \"sunshine\"\nurl = \"http://192.0.2.40:47989\"\nhealth_path = \"/serverinfo\"\n[services.options]\nmac = \"02:00:5e:10:00:01\"   # without it, the computer cannot be woken\nbroadcast = \"192.0.2.255\"\napps = [\"Desktop\", \"Steam\"]";

/// Where the page that says how to play on `computer` is.
fn play_path(computer: &str, app: Option<usize>) -> String {
    match app {
        Some(app) => format!("/games/computers/{computer}/play?app={app}"),
        None => format!("/games/computers/{computer}/play"),
    }
}

fn status_cell(tx: &Texts, computer: &ComputerEntry) -> Cell {
    let status = |health, key: &str| Cell::Status {
        health,
        label: tx.t(key),
    };
    if computer.waking {
        return status(Health::Degraded, "games.computer.waking");
    }
    match &computer.state {
        Section::Ready(state) => match state.status {
            ComputerStatus::Free => status(Health::Up, "games.computer.free"),
            ComputerStatus::Busy => status(Health::Degraded, "games.computer.busy"),
            _ => status(Health::Unknown, "games.computer.off"),
        },
        Section::Failed(failure) => Cell::Warning {
            text: failure.message.clone(),
        },
        Section::NotConfigured => Cell::Empty,
    }
}

/// Ends what `computer` streams, by its id and its name; `asks` first unless
/// nobody but the reader started it.
fn release_cell(tx: &Texts, id: &str, name: &str, asks: bool) -> Cell {
    let give = |confirm: bool| {
        let mut arguments = serde_json::json!({ "computer": id });
        if confirm {
            arguments["confirm"] = true.into();
        }
        Command::call("gaming_release", arguments)
    };
    let question = tx.t("games.release.ask").replace("{computer}", name);
    Cell::Command {
        label: tx.t("games.release.give_back"),
        command: if asks {
            give(true).confirmed(question)
        } else {
            give(false)
        },
    }
}

/// Wake a computer that does not answer, stop waiting for one, or give back
/// one that streams.
fn wake_cell(tx: &Texts, computer: &ComputerEntry) -> Cell {
    if computer.may_release {
        return release_cell(tx, &computer.id, &computer.name, !computer.yours);
    }
    if !computer.may_wake {
        return Cell::Empty;
    }
    let off = computer
        .state
        .ready()
        .is_some_and(|state| state.status == ComputerStatus::Off);
    let (label, action) = if computer.waking {
        ("games.computer.stop", "gaming_wake_cancel")
    } else if off {
        ("games.computer.wake", "gaming_wake")
    } else {
        return Cell::Empty;
    };
    Cell::Command {
        label: tx.t(label),
        command: Command::call(action, serde_json::json!({ "computer": computer.id })),
    }
}

/// The games of the gaming computers: one poster for each, whichever
/// computers have it, that says where it would be played now. Nothing
/// without one.
#[must_use]
pub fn play_blocks(tx: &Texts, view: &GamesToPlay) -> Vec<Block> {
    if view.games.is_empty() {
        return Vec::new();
    }
    let cards = view.games.iter().map(|game| Card {
        title: game.name.clone(),
        subtitle: Some(game.text.clone()),
        image: game.cover.clone(),
        target: Some(Target::GamePlay {
            game: game.id.clone(),
            computer: None,
        }),
        ..Card::default()
    });
    vec![Block::Cards {
        title: tx.t("games.choice.title"),
        style: CardStyle::Poster,
        cards: cards.collect(),
    }]
}

/// Where a person reads how to pair a device.
const PAIRING_GUIDE: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/blob/main/docs/how-to/play-games.md#pair-each-device-once"
);

/// One game of the gaming computers (`Target::GamePlay`): where it is played
/// and why, playing it, giving the computer back, a button for each
/// television, and the other computers that have it.
#[must_use]
pub fn game_play(tx: &Texts, page: &crate::play::PlayPage) -> Screen {
    let tile = &page.tile;
    let about = tile
        .computer
        .as_ref()
        .and_then(|id| tile.computers.iter().find(|one| one.id == *id));
    let name = about.map_or("", |one| one.name.as_str());
    let fill = |key: &str| {
        tx.t(key)
            .replace("{computer}", name)
            .replace("{program}", &page.program)
            .replace("{app}", &page.app)
    };
    let place = |computer: Option<String>| Target::GamePlay {
        game: tile.id.clone(),
        computer,
    };
    let notice = |tone, text: String, detail| Block::Notice {
        title: String::new(),
        tone,
        text,
        detail,
        code: None,
    };
    let mut blocks = Vec::new();
    if let Some((state, detail)) = &page.latest {
        blocks.push(sent_notice(*state, detail));
    }
    blocks.push(if page.asleep {
        notice(Tone::Failed, fill("games.choice.asleep"), None)
    } else if page.ready {
        notice(Tone::Good, tile.text.clone(), Some(fill("games.play.app")))
    } else if tile.reason.takes() {
        notice(Tone::Empty, tile.text.clone(), None)
    } else {
        notice(Tone::Failed, tile.text.clone(), None)
    });
    let mut rows = Vec::new();
    let mut row = |text: &str, cell| rows.push(vec![Cell::text(fill(text)), cell]);
    if let Some(computer) = about {
        if page.ready {
            let open = Cell::Link {
                text: fill("games.choice.open"),
                url: play_path(&computer.id, Some(computer.app)),
            };
            row("games.send.here", open);
        } else if tile.reason.takes() && tile.reason != Reason::Waking {
            let arguments = serde_json::json!({ "game": tile.id, "computer": computer.id });
            let play = Cell::Command {
                label: fill(if tile.reason == Reason::Off {
                    "games.choice.wake_and_play"
                } else {
                    "games.choice.play"
                }),
                command: Command::call("gaming_play", arguments)
                    .then(place(Some(computer.id.clone()))),
            };
            row("games.send.here", play);
        }
        if tile.reason == Reason::Waking && page.may_stop {
            let arguments = serde_json::json!({ "computer": computer.id });
            let stop = Cell::Command {
                label: tx.t("games.computer.stop"),
                command: Command::call("gaming_wake_cancel", arguments),
            };
            row("games.computer.sent_note", stop);
        }
        if page.pairing {
            let guide = Cell::Link {
                text: tx.t("games.pairing.guide"),
                url: PAIRING_GUIDE.to_string(),
            };
            row("games.pairing.hint", guide);
        }
        if computer.may_release {
            let give = release_cell(tx, &computer.id, &computer.name, page.asks);
            row("games.release.why", give);
        }
    }
    // Whoever is signed in there may do what the reader may not.
    let mut arguments = serde_json::json!({ "play": tile.id });
    let mut then = place(None);
    if let Some(computer) = about.filter(|_| page.named) {
        arguments["source"] = computer.id.clone().into();
        then = place(Some(computer.id.clone()));
    }
    rows.extend(television_rows(tx, &page.televisions, &arguments, &then));
    if !rows.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("games.send.where"),
            note: (!page.televisions.is_empty()).then(|| tx.t("games.send.note")),
            columns: vec![Column::text(String::new()), Column::text(String::new())],
            rows,
        });
    }
    if tile.computers.len() > 1 {
        blocks.push(change_block(
            tx,
            &tile.computers,
            tile.computer.as_deref(),
            &place,
        ));
    }
    Screen {
        module: Module::Apps,
        title: tile.name.clone(),
        blocks,
    }
}

/// Every computer that has a game, and a way to change to each of the others.
fn change_block(
    tx: &Texts,
    computers: &[GameComputer],
    current: Option<&str>,
    place: &dyn Fn(Option<String>) -> Target,
) -> Block {
    let rows = computers.iter().map(|one| {
        vec![
            Cell::text(one.name.clone()),
            Cell::text(one.text.clone()),
            if Some(one.id.as_str()) == current {
                Cell::text(tx.t("games.choice.this_one"))
            } else if !one.reason.takes() {
                // What is in use is not offered, but to who may end it.
                if one.may_release {
                    release_cell(tx, &one.id, &one.name, true)
                } else {
                    Cell::Empty
                }
            } else {
                Cell::Open {
                    text: tx.t("games.choice.use").replace("{computer}", &one.name),
                    target: place(Some(one.id.clone())),
                }
            },
        ]
    });
    Block::Table {
        title: tx.t("games.choice.change"),
        note: None,
        columns: vec![
            Column::text(tx.t("games.col.computer")),
            Column::text(tx.t("games.col.state")),
            Column::text(String::new()),
        ],
        rows: rows.collect(),
    }
}

/// What became of the last time something was sent to a television.
fn sent_notice(state: OperationState, detail: &str) -> Block {
    Block::Notice {
        title: String::new(),
        tone: match state {
            OperationState::Succeeded => Tone::Good,
            OperationState::Requested | OperationState::Running => Tone::Empty,
            _ => Tone::Failed,
        },
        text: detail.to_string(),
        detail: None,
        code: None,
    }
}

/// A button for each television: `arguments` of `games_send` say what is
/// sent, and `then` is the page that tells what became of it.
fn television_rows(
    tx: &Texts,
    televisions: &[Television],
    arguments: &serde_json::Value,
    then: &Target,
) -> Vec<Vec<Cell>> {
    let row = |television: &Television| {
        let mut arguments = arguments.clone();
        arguments["television"] = television.id.clone().into();
        // Two televisions may have one name: when each was used tells them
        // apart.
        let used = tx
            .t("games.send.last_used")
            .replace("{when}", &format::timestamp(&television.last_used_at));
        vec![
            Cell::text(used),
            Cell::Command {
                label: tx
                    .t("games.send.play_on")
                    .replace("{television}", &television.name),
                command: Command::call("games_send", arguments).then(then.clone()),
            },
        ]
    };
    televisions.iter().map(row).collect()
}

/// The computers' block: one row per app of each, with a way to a
/// television when the reader `sends` games there. Nothing without a
/// computer.
#[must_use]
pub fn computers_blocks(tx: &Texts, view: &ComputersView, sends: bool) -> Vec<Block> {
    if view.computers.is_empty() {
        return Vec::new();
    }
    let mut rows = Vec::new();
    for computer in &view.computers {
        let mut plays: Vec<(Option<usize>, Cell)> = computer
            .apps
            .iter()
            .enumerate()
            .map(|(place, app)| {
                let play = Cell::Link {
                    text: tx.t("games.computer.play_app").replace("{app}", app),
                    url: play_path(&computer.id, Some(place)),
                };
                (Some(place), play)
            })
            .collect();
        if plays.is_empty() {
            let play = Cell::Link {
                text: tx.t("games.computer.play"),
                url: play_path(&computer.id, None),
            };
            plays.push((None, play));
        }
        for (app, play) in plays {
            let first = app.unwrap_or(0) == 0;
            let mut row = vec![
                Cell::text(computer.name.clone()),
                if first {
                    status_cell(tx, computer)
                } else {
                    Cell::Empty
                },
                play,
                if first {
                    wake_cell(tx, computer)
                } else {
                    Cell::Empty
                },
            ];
            if sends {
                row.push(Cell::Open {
                    text: tx.t("games.send.open"),
                    target: Target::GameSend {
                        source: computer.id.clone(),
                        game: None,
                        app,
                    },
                });
            }
            rows.push(row);
        }
    }
    let mut columns = vec![
        Column::text(tx.t("games.col.computer")),
        Column::text(tx.t("games.col.state")),
        Column::text(tx.t("games.col.play")),
        Column::text(tx.t("games.col.wake")),
    ];
    if sends {
        columns.push(Column::text(tx.t("games.col.television")));
    }
    vec![Block::Table {
        title: tx.t("games.computers"),
        note: view
            .computers
            .iter()
            .any(|computer| computer.waking)
            .then(|| tx.t("games.computer.sent_note")),
        columns,
        rows,
    }]
}

/// The consoles' blocks: one row per console of each converter, and why a
/// converter does not answer. Nothing without a converter.
#[must_use]
pub fn consoles_blocks(tx: &Texts, view: &ConvertersView) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut rows = Vec::new();
    for converter in &view.converters {
        if let Some(error) = &converter.error {
            blocks.push(Block::Notice {
                title: converter.name.clone(),
                tone: Tone::Failed,
                text: tx.t("games.console.unreachable"),
                detail: Some(error.clone()),
                code: None,
            });
        }
        for entry in &converter.consoles {
            let console = &entry.console;
            rows.push(vec![
                Cell::Open {
                    text: console.name.clone(),
                    target: Target::Converter {
                        converter: converter.id.clone(),
                    },
                },
                if entry.current {
                    Cell::Status {
                        health: Health::Up,
                        label: tx.t("games.console.current"),
                    }
                } else {
                    Cell::Empty
                },
                if converter.may_act && converter.reachable {
                    Cell::Command {
                        label: tx.t("games.console.select"),
                        command: Command::call(
                            "consoles_select",
                            serde_json::json!({
                                "converter": converter.id,
                                "console": console.id,
                            }),
                        ),
                    }
                } else {
                    Cell::Empty
                },
                Cell::text(
                    tx.t("games.console.then")
                        .replace("{input}", &console.input),
                ),
            ]);
        }
    }
    if !rows.is_empty() {
        blocks.push(Block::Table {
            title: tx.t("games.consoles"),
            note: None,
            columns: vec![
                Column::text(tx.t("games.col.console")),
                Column::text(tx.t("games.col.state")),
                Column::text(tx.t("games.col.select")),
                Column::text(tx.t("games.col.input")),
            ],
            rows,
        });
    }
    blocks
}

/// One converter (`Target::Converter`): what it says of itself, a form for
/// the resolution, a button for each thing that is on or off, going back to
/// what the slot was saved with, and its consoles. What the converter would
/// refuse now is not offered, and the page says why.
#[must_use]
pub fn converter(tx: &Texts, entry: &ConverterEntry) -> Screen {
    let changes = entry.may_act && entry.reachable;
    let set = |setting: &str| {
        Command::call(
            "consoles_set",
            serde_json::json!({ "converter": entry.id, "setting": setting }),
        )
    };
    let mut blocks = Vec::new();
    if entry.reachable {
        blocks.push(state_block(tx, entry, changes));
    }
    if changes && entry.state.resolution.is_some() {
        let options = entry
            .resolutions
            .iter()
            .map(|one| Choice::new(one.clone(), tx.known("games.converter.resolution", one)))
            .collect();
        let mut field = Field::new(
            "value",
            tx.t("games.converter.draw_at"),
            FieldKind::Choice { options },
        );
        field.required = true;
        field.value = entry.state.resolution.clone().unwrap_or_default();
        blocks.push(Block::Form {
            title: tx.t("games.converter.resolution"),
            note: Some(tx.t("games.converter.not_kept")),
            command: set(RESOLUTION).confirmed(tx.t("games.converter.ask_resolution")),
            fields: vec![field],
            submit: tx.t("games.converter.change"),
            error: None,
        });
    } else if changes {
        blocks.push(Block::Notice {
            title: tx.t("games.converter.resolution"),
            tone: Tone::Empty,
            text: tx.t("games.converter.no_picture_why"),
            detail: None,
            code: None,
        });
    }
    if changes {
        blocks.push(Block::Form {
            title: tx.t("games.converter.restore_title"),
            note: Some(tx.t("games.converter.restore_note")),
            command: Command::call(
                "consoles_restore",
                serde_json::json!({ "converter": entry.id }),
            )
            .confirmed(tx.t("games.converter.ask_restore")),
            fields: Vec::new(),
            submit: tx.t("games.converter.restore"),
            error: None,
        });
    } else if entry.reachable {
        blocks.push(Block::Notice {
            title: tx.t("games.converter.settings"),
            tone: Tone::Empty,
            text: tx.t("games.converter.operator_only"),
            detail: None,
            code: None,
        });
    }
    // Why it does not answer comes with them.
    blocks.extend(consoles_blocks(
        tx,
        &ConvertersView {
            converters: vec![entry.clone()],
        },
    ));
    Screen {
        module: Module::Apps,
        title: entry.name.clone(),
        blocks,
    }
}

/// What a converter says of itself, with a button beside each thing that is
/// on or off when `changes`.
fn state_block(tx: &Texts, entry: &ConverterEntry, changes: bool) -> Block {
    let state = &entry.state;
    let resolution = state.resolution.as_ref().map_or_else(
        || tx.t("games.converter.no_picture"),
        |one| tx.known("games.converter.resolution", one),
    );
    let slot = state.slot.clone().unwrap_or_else(|| "–".to_string());
    let chosen: Vec<&str> = entry
        .consoles
        .iter()
        .filter(|one| one.current)
        .map(|one| one.console.name.as_str())
        .collect();
    let slot = if chosen.is_empty() {
        slot
    } else {
        format!("{slot} · {}", chosen.join(", "))
    };
    let mut rows = vec![
        vec![
            Cell::text(tx.t("games.converter.slot")),
            Cell::text(slot),
            Cell::Empty,
        ],
        vec![
            Cell::text(tx.t("games.converter.resolution")),
            Cell::text(resolution),
            Cell::Empty,
        ],
    ];
    let filters = state.filters.iter().map(|one| (one.id.as_str(), one.on));
    for (id, on) in std::iter::once((SCANLINES, state.scanlines)).chain(filters) {
        let name = tx.known("games.converter.setting", id);
        let (now, turn, question, value) = if on {
            ("on", "turn_off", "ask_off", "off")
        } else {
            ("off", "turn_on", "ask_on", "on")
        };
        let text = |key: &str| tx.t(&format!("games.converter.{key}"));
        rows.push(vec![
            Cell::text(name.clone()),
            Cell::text(text(now)),
            if changes {
                Cell::Command {
                    label: text(turn),
                    command: Command::call(
                        "consoles_set",
                        serde_json::json!({
                            "converter": entry.id,
                            "setting": id,
                            "value": value,
                        }),
                    )
                    .confirmed(text(question).replace("{setting}", &name)),
                }
            } else {
                Cell::Empty
            },
        ]);
    }
    Block::Table {
        title: tx.t("games.converter.now"),
        note: None,
        columns: vec![
            Column::text(tx.t("games.converter.setting")),
            Column::text(tx.t("games.col.state")),
            Column::text(tx.t("games.converter.change")),
        ],
        rows,
    }
}

/// What was played last, the games of the computers, the libraries, the
/// computers and the consoles, without the screen around them. A house with computers or consoles and no library is not told to
/// configure one.
#[must_use]
pub fn section_blocks(
    tx: &Texts,
    view: &GamesView,
    play: &GamesToPlay,
    computers: &ComputersView,
    consoles: &ConvertersView,
    sends: bool,
) -> Vec<Block> {
    let others = !computers.computers.is_empty() || !consoles.converters.is_empty();
    let mut blocks = if view.libraries.is_empty() && others {
        Vec::new()
    } else {
        games_blocks(tx, view, sends)
    };
    // Without a library there is nothing to search.
    if !view.libraries.is_empty() {
        let mut first = played_blocks(tx, view, sends);
        first.extend(play_blocks(tx, play));
        first.extend(search_blocks(tx, &GameQuery::default()));
        blocks.splice(0..0, first);
    } else {
        blocks.splice(0..0, play_blocks(tx, play));
    }
    blocks.extend(computers_blocks(tx, computers, sends));
    blocks.extend(consoles_blocks(tx, consoles));
    blocks
}

/// The libraries, the computers and the consoles as a screen
/// (`GET /api/v1/games/ui`).
#[must_use]
pub fn games(
    tx: &Texts,
    view: &GamesView,
    play: &GamesToPlay,
    computers: &ComputersView,
    consoles: &ConvertersView,
    sends: bool,
) -> Screen {
    Screen {
        module: Module::Apps,
        title: tx.t("games.title"),
        blocks: section_blocks(tx, view, play, computers, consoles, sends),
    }
}

/// The computers as a screen (`GET /api/v1/games/computers/ui`).
#[must_use]
pub fn computers(tx: &Texts, view: &ComputersView, sends: bool) -> Screen {
    let title = tx.t("games.computers");
    let mut blocks = computers_blocks(tx, view, sends);
    if blocks.is_empty() {
        blocks.push(tx.not_configured(title.clone(), COMPUTERS_HINT.to_string()));
    }
    Screen {
        module: Module::Apps,
        title,
        blocks,
    }
}

/// The page that hands over to the streaming client: it names the program to
/// open and what to choose in it. No address and no command: the program
/// knows the computers paired with it.
#[must_use]
pub fn play(tx: &Texts, play: &crate::gaming::Play) -> Screen {
    let key = if play.app.is_some() {
        "games.play.app"
    } else {
        "games.play.computer"
    };
    let fill = |key: &str| {
        tx.t(key)
            .replace("{program}", &play.program)
            .replace("{computer}", &play.computer)
            .replace("{app}", play.app.as_deref().unwrap_or_default())
    };
    Screen {
        module: Module::Apps,
        title: play.computer.clone(),
        blocks: vec![Block::Notice {
            title: tx.t("games.play.title"),
            tone: Tone::Empty,
            text: fill(key),
            detail: Some(fill("games.play.detail")),
            code: None,
        }],
    }
}

/// One thing to play and where (`Target::GameSend`): what became of it the
/// last time the reader sent it, this device, and a button for each
/// television.
#[must_use]
pub fn game_send(tx: &Texts, page: &crate::games_send::SendPage) -> Screen {
    let mut blocks = Vec::new();
    if let Some((state, detail)) = &page.latest {
        blocks.push(sent_notice(*state, detail));
    }
    let (title, here) = match &page.what {
        SentWhat::Computer { id, name, app } => {
            let title = match app {
                Some(app) => format!("{app} · {name}"),
                None => name.clone(),
            };
            let here = Cell::Link {
                text: tx.t("games.computer.play"),
                url: play_path(id, page.app),
            };
            (title, Some(here))
        }
        SentWhat::Title { name, address } => {
            let here = address.as_ref().map(|url| Cell::Link {
                text: tx.t("games.send.open_library"),
                url: url.clone(),
            });
            (name.clone(), here)
        }
        _ => (String::new(), None),
    };
    // A game without a page people can open is only sent.
    let here = here.map(|here| vec![Cell::text(tx.t("games.send.here")), here]);
    let mut rows: Vec<_> = here.into_iter().collect();
    let mut arguments = serde_json::json!({ "source": page.source });
    if let Some(game) = page.game {
        arguments["game"] = game.into();
    }
    if let Some(app) = page.app {
        arguments["app"] = app.into();
    }
    let then = Target::GameSend {
        source: page.source.clone(),
        game: page.game,
        app: page.app,
    };
    rows.extend(television_rows(tx, &page.televisions, &arguments, &then));
    blocks.push(Block::Table {
        title: tx.t("games.send.where"),
        note: Some(tx.t(if page.televisions.is_empty() {
            "games.send.no_television"
        } else {
            "games.send.note"
        })),
        columns: vec![Column::text(String::new()), Column::text(String::new())],
        rows,
    });
    Screen {
        module: Module::Apps,
        title,
        blocks,
    }
}

/// What a search found, the posters of each library's page (`GET
/// /api/v1/games/library/ui`).
#[must_use]
pub fn games_library(tx: &Texts, view: &GameBrowse, query: &GameQuery, sends: bool) -> Screen {
    let title = tx.t("games.library");
    let mut blocks = Vec::new();
    if view.libraries.is_empty() {
        blocks.push(tx.not_configured(title.clone(), GAMES_HINT.to_string()));
    } else {
        blocks = search_blocks(tx, query);
    }
    // One offset asks every library, so one link goes on for all of them.
    let next = view
        .libraries
        .iter()
        .filter_map(|library| library.page.ready()?.next_offset)
        .min();
    for library in &view.libraries {
        let page = match &library.page {
            Section::Ready(page) => page,
            Section::NotConfigured => continue,
            Section::Failed(failure) => {
                blocks.push(tx.failed(library.name.clone(), failure));
                continue;
            }
        };
        let mut note = vec![tx.count("games.found", page.total)];
        // The library is read with one token, so its favourites are too.
        if query.favourites {
            note.push(tx.t("games.favourites_note"));
        }
        blocks.push(Block::Hero {
            eyebrow: library.name.clone(),
            headline: note.join(" "),
            health: Health::Up,
            facts: Vec::new(),
        });
        if page.games.is_empty() {
            continue;
        }
        blocks.push(Block::Cards {
            title: String::new(),
            style: CardStyle::Poster,
            cards: page
                .games
                .iter()
                .map(|game| {
                    let size = format::bytes(tx.lang, game.bytes);
                    poster(&library.id, game, Some(size), sends)
                })
                .collect(),
        });
        blocks.extend(no_link(tx, &library.id, &library.name, &page.games));
    }
    if let Some(next) = next {
        blocks.push(Block::Table {
            title: String::new(),
            note: None,
            columns: vec![Column::text(String::new())],
            rows: vec![vec![Cell::Open {
                text: tx.t("games.next"),
                target: library_target(query, Some(next)),
            }]],
        });
    }
    Screen {
        module: Module::Apps,
        title,
        blocks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::games::{Game, GamePage, Library, LibraryEntry, LibraryPage, Platform};
    use paapeos_core::model::{Principal, Role};
    use paapeos_core::presentation::i18n::{I18n, Lang};

    #[test]
    fn games_without_a_link_are_explained_only_to_who_may_act() {
        let i18n = I18n::load().unwrap();
        let game = Game {
            id: 7,
            name: "Tetris".into(),
            platform: "Game Boy".into(),
            bytes: 32,
            added: None,
            platform_slug: None,
            favourite: None,
            playable: None,
            url: None,
            has_cover: false,
            last_played: None,
        };
        let view = GameBrowse {
            libraries: vec![LibraryPage {
                id: "romm".into(),
                name: "RomM".into(),
                page: Section::Ready(GamePage {
                    games: vec![game],
                    total: 1,
                    offset: 0,
                    next_offset: None,
                }),
            }],
        };
        let blocks = |role: Role| {
            let caller = Principal {
                name: "ana".into(),
                role,
            };
            let tx = Texts {
                i18n: &i18n,
                lang: Lang::En,
                site: "lab",
                adapters: &[],
                caller: Some(&caller),
                asker: &paapeos_core::people::NOBODY,
            };
            games_library(&tx, &view, &GameQuery::default(), false).blocks
        };
        let told = |blocks: &[Block]| {
            blocks
                .iter()
                .any(|block| matches!(block, Block::Notice { code: Some(code), .. } if code.contains("public_url")))
        };
        let games = |blocks: &[Block]| {
            blocks
                .iter()
                .any(|block| matches!(block, Block::Cards { cards, .. } if cards.len() == 1))
        };
        let operator = blocks(Role::Operator);
        assert!(told(&operator) && games(&operator));
        let member = blocks(Role::Member);
        assert!(!told(&member) && games(&member), "{member:?}");
    }

    #[test]
    fn a_library_leads_with_its_count() {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        assert!(matches!(
            &games_blocks(&tx, &GamesView::default(), false)[0],
            Block::Notice { code: Some(code), .. } if code.contains("romm")
        ));
        let view = GamesView {
            libraries: vec![LibraryEntry {
                id: "games".into(),
                name: "RomM".into(),
                library: Section::Ready(Library {
                    platforms: vec![Platform {
                        id: 1,
                        name: "Game Boy".into(),
                        slug: "gb".into(),
                        games: 3,
                        bytes: 1024,
                    }],
                    games: 3,
                    recent: Vec::new(),
                }),
                played: Section::NotConfigured,
            }],
        };
        let blocks = games_blocks(&tx, &view, false);
        assert!(matches!(&blocks[0], Block::Hero { headline, .. } if headline == "3 games"));
        assert_eq!(blocks.len(), 2);
        // A platform leads to its games.
        let Block::Table { rows, .. } = &blocks[1] else {
            panic!("the platforms: {blocks:?}");
        };
        assert!(matches!(
            &rows[0][0],
            Cell::Open { target: Target::GameLibrary { platform: Some(slug), .. }, .. }
                if slug == "gb"
        ));
    }

    #[test]
    fn a_search_shows_posters_and_says_whose_favourites() {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let view = GameBrowse {
            libraries: vec![LibraryPage {
                id: "romm".into(),
                name: "RomM".into(),
                page: Section::Ready(GamePage {
                    games: vec![Game {
                        id: 7,
                        name: "Tetris".into(),
                        platform: "Game Boy".into(),
                        bytes: 32,
                        added: None,
                        platform_slug: Some("gb".into()),
                        favourite: Some(true),
                        playable: None,
                        url: Some("http://romm.example.org/rom/7".into()),
                        has_cover: true,
                        last_played: None,
                    }],
                    total: 2,
                    offset: 0,
                    next_offset: Some(1),
                }),
            }],
        };
        let query = GameQuery {
            favourites: true,
            ..GameQuery::default()
        };
        let screen = games_library(&tx, &view, &query, false);
        let [Block::Form {
            command, fields, ..
        }, Block::Table { rows: links, .. }, Block::Hero { headline: note, .. }, Block::Cards { style, cards, .. }, Block::Table { rows: more, .. }] =
            screen.blocks.as_slice()
        else {
            panic!("a search, its links, a count, its posters and more: {screen:?}");
        };
        assert!(note.contains("2 games found"), "{note}");
        assert!(note.contains("account that owns"), "{note}");
        // The form keeps what narrows the page; what is typed joins it.
        assert!(matches!(
            command,
            Command::Open { target }
                if matches!(&**target, Target::GameLibrary { favourites: true, search: None, .. })
        ));
        assert_eq!(fields[0].name, "search");
        // Each link turns one narrowing over, and "more" goes on from there.
        assert!(matches!(
            &links[0][0],
            Cell::Open {
                target: Target::GameLibrary {
                    favourites: false,
                    ..
                },
                ..
            }
        ));
        assert!(matches!(
            &links[0][1],
            Cell::Open {
                target: Target::GameLibrary {
                    playable: true,
                    favourites: true,
                    ..
                },
                ..
            }
        ));
        assert!(matches!(
            &more[0][0],
            Cell::Open {
                target: Target::GameLibrary {
                    offset: Some(1),
                    favourites: true,
                    ..
                },
                ..
            }
        ));
        assert_eq!(*style, CardStyle::Poster);
        // Every game links, so nothing says where to set an address.
        assert!(!screen
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Notice { .. })));
        let mut unlinked = view.clone();
        if let Section::Ready(page) = &mut unlinked.libraries[0].page {
            for game in &mut page.games {
                game.url = None;
            }
        }
        let caller = Principal {
            name: "ana".into(),
            role: Role::Operator,
        };
        let operator = Texts {
            caller: Some(&caller),
            ..tx
        };
        let screen = games_library(&operator, &unlinked, &query, false);
        assert!(screen.blocks.iter().any(|block| matches!(
            block,
            Block::Notice { detail: Some(detail), .. } if detail.contains("public_url")
        )));
        assert_eq!(
            cards[0].url.as_deref(),
            Some("http://romm.example.org/rom/7")
        );
        assert_eq!(cards[0].eyebrow.as_deref(), Some("Game Boy"));
        assert_eq!(cards[0].own_image(), Some("/api/v1/games/romm/7/cover"));
    }

    #[test]
    fn a_console_has_select_and_the_input_to_choose() {
        use paapeos_core::consoles::{Console, ConsoleEntry, ConverterEntry, ConverterState};
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let entry = |id: &str, current| ConsoleEntry {
            console: Console {
                id: id.into(),
                name: "Console".into(),
                slot: "B".into(),
                input: "HDMI 2".into(),
            },
            current,
        };
        let mut view = ConvertersView {
            converters: vec![ConverterEntry {
                id: "converter".into(),
                name: "Converter".into(),
                reachable: true,
                state: ConverterState::default(),
                resolutions: Vec::new(),
                consoles: vec![entry("console-1", true), entry("console-2", false)],
                may_act: true,
                error: None,
            }],
        };
        // Consoles and no library: no notice about the library.
        let none = (GamesView::default(), ComputersView::default());
        let play = GamesToPlay::default();
        let blocks = section_blocks(&tx, &none.0, &play, &none.1, &view, false);
        let [Block::Table { rows, .. }] = blocks.as_slice() else {
            panic!("one table: {blocks:?}");
        };
        assert!(matches!(&rows[0][1], Cell::Status { label, .. } if label == "Chosen"));
        assert_eq!(rows[1][1], Cell::Empty);
        let Cell::Command { label, command } = &rows[1][2] else {
            panic!("a button");
        };
        assert_eq!(label, "Select");
        let sent = serde_json::to_value(command).unwrap();
        assert_eq!(sent["arguments"]["console"], "console-2");
        assert_eq!(
            rows[1][3],
            Cell::text("then choose HDMI 2 on the television")
        );
        assert!(matches!(
            &rows[1][0],
            Cell::Open { text, target: Target::Converter { converter } }
                if text == "Console" && converter == "converter"
        ));
        // Whoever may not act sees no button; one that is away says why.
        let one = &mut view.converters[0];
        (one.may_act, one.reachable) = (false, false);
        one.error = Some("timed out".into());
        let blocks = consoles_blocks(&tx, &view);
        assert!(matches!(
            &blocks[0],
            Block::Notice { detail: Some(why), .. } if why == "timed out"
        ));
        assert!(matches!(&blocks[1], Block::Table { rows, .. } if rows[1][2] == Cell::Empty));
    }

    #[test]
    fn a_converter_offers_only_what_it_would_do_now() {
        use paapeos_core::consoles::{
            Console, ConsoleEntry, ConverterCommand, ConverterState, Filter,
        };
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let mut entry = ConverterEntry {
            id: "converter".into(),
            name: "Converter".into(),
            reachable: true,
            state: ConverterState {
                slot: Some("B".into()),
                resolution: Some("1080p".into()),
                scanlines: false,
                filters: vec![
                    Filter {
                        id: "line_filter".into(),
                        on: true,
                    },
                    Filter {
                        id: "of_tomorrow".into(),
                        on: false,
                    },
                ],
            },
            resolutions: vec!["1080p".into(), "downscale".into()],
            consoles: vec![ConsoleEntry {
                console: Console {
                    id: "console-1".into(),
                    name: "Console".into(),
                    slot: "B".into(),
                    input: "HDMI 2".into(),
                },
                current: true,
            }],
            may_act: true,
            error: None,
        };
        let screen = converter(&tx, &entry);
        let [Block::Table { rows, .. }, Block::Form {
            command,
            fields,
            note: Some(_),
            ..
        }, Block::Form {
            command: restore, ..
        }, Block::Table { .. }] = screen.blocks.as_slice()
        else {
            panic!("its state, two forms and its consoles: {screen:?}");
        };
        assert_eq!(rows[0][1], Cell::text("B · Console"));
        assert_eq!(rows[1][1], Cell::text("1080p"));
        let words = |row: &[Cell]| match row {
            [Cell::Text { text: name }, Cell::Text { text: now }, Cell::Command {
                label,
                command:
                    Command::Call {
                        arguments,
                        confirm: Some(_),
                        ..
                    },
            }] => {
                let (setting, value) = (&arguments["setting"], &arguments["value"]);
                // Each is a change the use case takes.
                assert!(ConverterCommand::from_setting(
                    setting.as_str().unwrap(),
                    value.as_str().unwrap()
                )
                .is_ok());
                format!("{name}: {now}, {label} ({setting}={value})")
            }
            other => panic!("a setting and its button: {other:?}"),
        };
        assert_eq!(
            rows[2..].iter().map(|row| words(row)).collect::<Vec<_>>(),
            [
                r#"Scan lines: Off, Turn on ("scanlines"="on")"#,
                r#"Line filter: On, Turn off ("line_filter"="off")"#,
                // One this build has no words for keeps its own name.
                r#"of_tomorrow: Off, Turn on ("of_tomorrow"="on")"#,
            ]
        );
        assert_eq!(command.action_id(), Some("consoles_set"));
        assert_eq!(restore.action_id(), Some("consoles_restore"));
        assert!(matches!(
            &fields[0].kind,
            FieldKind::Choice { options } if options.len() == 2
                && options[1].value == "downscale" && options[1].label != "downscale"
        ));
        assert_eq!(fields[0].value, "1080p");

        // No picture: the resolution is not offered, and why.
        entry.state.resolution = None;
        let screen = converter(&tx, &entry);
        assert!(matches!(
            &screen.blocks[1],
            Block::Notice { tone: Tone::Empty, text, .. } if text.contains("no picture")
        ));

        // Whoever may not change it reads it, and who may.
        entry.may_act = false;
        let screen = converter(&tx, &entry);
        let text = serde_json::to_string(&screen).unwrap();
        assert!(!text.contains("\"action\""), "{text}");
        assert!(text.contains("Only an operator"), "{text}");

        // One that is away says why, and nothing of its state.
        (entry.may_act, entry.reachable) = (true, false);
        entry.error = Some("timed out".into());
        let screen = converter(&tx, &entry);
        assert!(matches!(
            screen.blocks.as_slice(),
            [
                Block::Notice {
                    tone: Tone::Failed,
                    ..
                },
                Block::Table { .. }
            ]
        ));
    }

    fn computer(status: ComputerStatus) -> ComputerEntry {
        ComputerEntry {
            id: "tower".into(),
            name: "Tower".into(),
            address: "192.0.2.40:47989".into(),
            program: "Client".into(),
            apps: vec!["Desktop".into(), "Steam".into()],
            state: Section::Ready(paapeos_core::gaming::ComputerState {
                status,
                ..paapeos_core::gaming::ComputerState::off()
            }),
            may_wake: true,
            waking: false,
            may_release: false,
            yours: false,
        }
    }

    #[test]
    fn the_page_of_a_game_offers_only_what_can_be_done_now() {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let on = |id: &str, reason: Reason, may_release: bool| GameComputer {
            id: id.into(),
            name: id.into(),
            app: 1,
            reason,
            text: format!("{id}: {}", reason.slug()),
            may_release,
        };
        let page = |computers: Vec<GameComputer>| crate::play::PlayPage {
            tile: paapeos_core::gaming::GameTile {
                id: "rally".into(),
                name: "Rally".into(),
                cover: None,
                computer: Some(computers[0].id.clone()),
                reason: computers[0].reason,
                text: computers[0].text.clone(),
                computers,
            },
            named: false,
            program: "Client".into(),
            app: "Rally".into(),
            ready: false,
            pairing: false,
            asleep: false,
            may_stop: false,
            asks: true,
            televisions: Vec::new(),
            latest: None,
        };
        let text = |page| serde_json::to_string(&game_play(&tx, &page)).unwrap();
        // Off: pressing wakes it, and names it. The busy one is no choice,
        // and an operator may end what it streams, asked first.
        let off = page(vec![
            on("attic", Reason::Off, false),
            on("tower", Reason::Busy, true),
            on("cellar", Reason::Busy, false),
            on("den", Reason::Free, false),
        ]);
        let told = text(off.clone());
        assert!(told.contains("Wake attic and play"), "{told}");
        assert!(
            told.contains(r#""computer":"attic","game":"rally""#),
            "{told}"
        );
        assert!(told.contains("Use den") && !told.contains("Use tower"));
        assert!(told.contains("End what tower streams?"), "{told}");
        assert!(!told.contains("Use cellar") && !told.contains("End what cellar"));
        // Ready: only the way to the player; a while later, about pairing.
        let ready = crate::play::PlayPage {
            ready: true,
            ..page(vec![on("attic", Reason::Free, false)])
        };
        let told = text(ready.clone());
        assert!(told.contains("/games/computers/attic/play?app=1"), "{told}");
        assert!(!told.contains("gaming_play") && !told.contains("PIN"));
        assert!(!told.contains("Change computer"), "{told}");
        let unpaired = crate::play::PlayPage {
            pairing: true,
            ..ready
        };
        let told = text(unpaired);
        assert!(told.contains("If it asks for a PIN, pair this device once"));
        assert!(
            told.contains("play-games.md#pair-each-device-once"),
            "{told}"
        );
        // What the reader left running is given back at once.
        let mine = crate::play::PlayPage {
            ready: true,
            asks: false,
            ..page(vec![on("attic", Reason::Yours, true)])
        };
        let told = text(mine);
        assert!(told.contains("gaming_release") && !told.contains("End what"));
        // One that did not wake says so, and is offered again.
        let asleep = crate::play::PlayPage {
            asleep: true,
            ..off
        };
        let told = text(asleep);
        assert!(told.contains("attic did not wake up"), "{told}");
        // Two of one name are still two.
        let mut twins = page(vec![
            on("den", Reason::Free, false),
            on("attic", Reason::Free, false),
        ]);
        twins.tile.computers[1].name = "den".into();
        let told = text(twins);
        assert_eq!(told.matches("This one").count(), 1, "{told}");
        // In use, and nothing else has it: the sentence alone.
        let none = page(vec![on("tower", Reason::Busy, false)]);
        assert_eq!(game_play(&tx, &none).blocks.len(), 1);
    }

    #[test]
    fn a_computer_that_is_off_has_wake_and_a_play_page_names_no_address() {
        let i18n = I18n::load().unwrap();
        let tx = Texts {
            i18n: &i18n,
            lang: Lang::En,
            site: "lab",
            adapters: &[],
            caller: None,
            asker: &paapeos_core::people::NOBODY,
        };
        let view = |entry| ComputersView {
            computers: vec![entry],
        };
        // Computers and no library: no notice about the library.
        let blocks = section_blocks(
            &tx,
            &GamesView::default(),
            &GamesToPlay::default(),
            &view(computer(ComputerStatus::Off)),
            &ConvertersView::default(),
            false,
        );
        let [Block::Table { rows, note, .. }] = blocks.as_slice() else {
            panic!("one table: {blocks:?}");
        };
        assert!(note.is_none() && rows.len() == 2);
        assert!(matches!(
            &rows[0][2],
            Cell::Link { url, .. } if url == "/games/computers/tower/play?app=0"
        ));
        assert!(matches!(&rows[0][3], Cell::Command { label, .. } if label == "Wake"));
        assert!(matches!(&rows[1][3], Cell::Empty));
        // One that answers needs no wake-up; one waited for can be let go.
        let free = computers_blocks(&tx, &view(computer(ComputerStatus::Free)), false);
        assert!(matches!(&free[0], Block::Table { rows, .. } if rows[0][3] == Cell::Empty));
        let mut waking = computer(ComputerStatus::Off);
        waking.waking = true;
        let waking = computers_blocks(&tx, &view(waking), false);
        let Block::Table { rows, note, .. } = &waking[0] else {
            panic!("a table");
        };
        assert!(note.as_deref().unwrap().contains("already sent"));
        assert!(matches!(&rows[0][3], Cell::Command { label, .. } if label == "Stop waiting"));

        let page = play(
            &tx,
            &crate::gaming::Play {
                computer: "Tower".into(),
                program: "Client".into(),
                app: Some("Steam".into()),
            },
        );
        let text = serde_json::to_string(&page).unwrap();
        assert!(text.contains("Open Client on this device"), "{text}");
        assert!(!text.contains("192.0.2"), "{text}");
    }
}
