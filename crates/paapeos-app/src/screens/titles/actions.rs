//! What a person can do from the page of a title (ADR 64): tell a player of
//! the house to play it, open it in the media server's own page, and see or
//! ask for its subtitles. A browser does not play it through paapeOS (ADR 48
//! and 62). Nothing here says a title plays unless the watch did.

use super::{known_as, quiet, short_number, Block, Card, CardStyle, Target, Texts, TitleView};
use crate::media_watch::{WatchReason, WatchState, WatchStatus};
use paapeos_core::media_catalog::{Title, TitleKind};
use paapeos_core::media_players::Player;
use paapeos_core::media_subtitles::{Asked, Language, Source};
use paapeos_core::presentation::ui::{
    Action, Cell, Choice, Column, Command, Field, FieldKind, Tone,
};
use serde_json::{json, Map, Value};

/// The kinds of device whose player is a television.
const TELEVISIONS: [&str; 3] = ["tizen", "android-tv", "webos"];

/// What the page of a title offers beside what it says of it.
#[derive(Debug, Clone, Default)]
pub struct Offers {
    /// The title another device may be told to play: the one of the page,
    /// or the episode that comes next.
    pub watch: Option<Watching>,
    /// The title in the source's own web application.
    pub open: Option<OpenAt>,
    /// What each subtitle manager says of the title.
    pub subtitles: Vec<Source>,
}

/// Watching a title on another device.
#[derive(Debug, Clone)]
pub struct Watching {
    /// The film or the episode.
    pub title: Title,
    /// The source's name.
    pub source: String,
    /// What the source's own application is called on a device, when known.
    pub application: Option<String>,
    /// Who it may be sent to.
    pub players: Players,
    /// The newest watch this caller asked for it, while it is kept.
    pub latest: Option<WatchStatus>,
}

/// The players of a source, for one caller.
#[derive(Debug, Clone)]
pub enum Players {
    /// The caller may not name another device.
    NotAllowed,
    /// The source did not say which there are.
    Silent,
    /// Those there now that take commands.
    Listed(Vec<Player>),
}

/// A title's page for a person's browser.
#[derive(Debug, Clone)]
pub struct OpenAt {
    /// The source's name.
    pub name: String,
    /// The address.
    pub url: String,
}

/// The blocks right under the head of a film's and an episode's page.
pub(super) fn actions(tx: &Texts, view: &TitleView) -> Vec<Block> {
    let (mut blocks, after) = sending(tx, view);
    if let Some(open) = &view.offers.open {
        blocks.push(open_in(tx, view, open));
    }
    // After the link, so that the buttons stand together on a computer.
    blocks.extend(after);
    blocks.extend(subtitles(tx, view));
    blocks
}

fn note(text: String) -> Block {
    Block::Notice {
        title: String::new(),
        tone: Tone::Empty,
        text,
        detail: None,
        code: None,
    }
}

/// Blocks, and a sentence that goes under what follows them.
type Sending = (Vec<Block>, Option<Block>);

/// The watching of a series' or a season's next episode.
pub(super) fn watch(tx: &Texts, view: &TitleView) -> Vec<Block> {
    let (mut blocks, after) = sending(tx, view);
    blocks.extend(after);
    blocks
}

/// What came of the caller's latest watch, and where the title may be sent.
/// While the server still looks, and once the title plays, only the first.
fn sending(tx: &Texts, view: &TitleView) -> Sending {
    let Some(watching) = &view.offers.watch else {
        return Sending::default();
    };
    let latest = watching.latest.as_ref();
    let mut blocks: Vec<Block> = latest
        .map(|status| said(tx, watching, status))
        .into_iter()
        .collect();
    let (more, after) = match &watching.players {
        Players::NotAllowed => (vec![note(tx.t("titles.watch.not_allowed"))], None),
        Players::Silent => {
            let line = quiet(tx, "titles.source_silent", &watching.source);
            (vec![line], None)
        }
        Players::Listed(players) => match latest {
            None => send(tx, view, watching, players),
            Some(status) => match status.state {
                WatchState::Waiting | WatchState::Playing => Sending::default(),
                WatchState::Open | WatchState::Failed => again(tx, view, watching, players, status),
            },
        },
    };
    blocks.extend(more);
    (blocks, after)
}

/// The sentence of a watch: never more than what its state says.
fn said(tx: &Texts, watching: &Watching, status: &WatchStatus) -> Block {
    let sentence = status.sentence(tx.lang);
    let player = status.player.as_ref();
    let (text, detail, tone) = match (status.state, status.reason) {
        (WatchState::Waiting, _) => (sentence, tx.t("titles.watch.wait"), Tone::Empty),
        (WatchState::Playing, _) => {
            let television = match (&watching.players, player) {
                (Players::Listed(players), Some(playing)) => players.iter().any(|one| {
                    one.id == playing.id
                        && one
                            .platform
                            .as_deref()
                            .is_some_and(|kind| TELEVISIONS.contains(&kind))
                }),
                _ => false,
            };
            let pause = if television {
                "titles.watch.pause_tv"
            } else {
                "titles.watch.pause_device"
            };
            (sentence, tx.t(pause), Tone::Good)
        }
        (WatchState::Open, Some(WatchReason::Unconfirmed)) => {
            let stayed = if watching.title.kind == TitleKind::Episode {
                "titles.watch.stayed_episode"
            } else {
                "titles.watch.stayed_film"
            };
            (tx.t(stayed), sentence, Tone::Failed)
        }
        (WatchState::Open, _) => (sentence, tx.t("titles.watch.choose_other"), Tone::Failed),
        (WatchState::Failed, Some(WatchReason::Refused)) if player.is_some() => {
            (sentence, tx.t("titles.watch.refused_next"), Tone::Failed)
        }
        (WatchState::Failed, _) => {
            let next = match player.map(|player| player.product.as_str()) {
                Some("") => tx.t("titles.watch.turn_on_unnamed"),
                Some(application) => tx
                    .t("titles.watch.turn_on")
                    .replace("{application}", application),
                None => tx.t("titles.watch.later"),
            };
            (sentence, next, Tone::Failed)
        }
    };
    Block::Notice {
        title: String::new(),
        tone,
        text,
        detail: Some(detail),
        code: None,
    }
}

/// After a watch that did not play: the same command once more, for the same
/// device while it is there and from the same point, and the way to another
/// one.
fn again(
    tx: &Texts,
    view: &TitleView,
    watching: &Watching,
    players: &[Player],
    status: &WatchStatus,
) -> Sending {
    let same = status
        .player
        .as_ref()
        .and_then(|sent| players.iter().find(|player| player.id == sent.id));
    let Some(same) = same else {
        return send(tx, view, watching, players);
    };
    let mut blocks = vec![button(
        view,
        watching,
        &same.id,
        status.resume,
        tx.t("titles.watch.again"),
    )];
    if status.resume && watching.title.position_secs.is_some_and(|point| point > 0) {
        let label = tx.t("titles.watch.from_start");
        blocks.push(button(view, watching, &same.id, false, label));
    }
    let after = if players.len() > 1 {
        blocks.push(choose(tx, view, watching, players));
        None
    } else {
        Some(other_device(tx, watching, "titles.watch.other_device"))
    };
    (blocks, after)
}

/// A sentence about what to open: the source's application, by the name a
/// device has it under. Only where nobody knows that, by the source's own.
fn other_device(tx: &Texts, watching: &Watching, key: &str) -> Block {
    let application = watching.application.as_ref().unwrap_or(&watching.source);
    note(tx.t(key).replace("{application}", application))
}

/// One player is one button; several are chosen from, since none is guessed;
/// none is a sentence that says what to open.
fn send(tx: &Texts, view: &TitleView, watching: &Watching, players: &[Player]) -> Sending {
    let [one] = players else {
        let block = if players.is_empty() {
            other_device(tx, watching, "titles.watch.no_player")
        } else {
            choose(tx, view, watching, players)
        };
        return (vec![block], None);
    };
    // Which episode: said when it is not the title of the page.
    let number =
        short_number(tx, &watching.title).filter(|_| watching.title.id != view.detail.title.id);
    let verb = match number {
        Some(number) => tx.t("titles.watch.button_of").replace("{episode}", &number),
        None => tx.t("titles.watch.button"),
    };
    let label = format!("{verb}\n{}", one.name);
    let mut blocks = vec![button(view, watching, &one.id, true, label)];
    if watching.title.position_secs.is_some_and(|point| point > 0) {
        let label = tx.t("titles.watch.from_start");
        blocks.push(button(view, watching, &one.id, false, label));
    }
    let after = other_device(tx, watching, "titles.watch.other_device");
    (blocks, Some(after))
}

fn command(view: &TitleView, watching: &Watching) -> Command {
    let arguments = json!({ "source": view.source, "item": watching.title.id });
    Command::call("media_watch", arguments).then(Target::MediaTitle {
        source: view.source.clone(),
        item: view.detail.title.id.clone(),
    })
}

fn hidden(name: &str, value: &str) -> Field {
    let mut field = Field::new(name, "", FieldKind::Hidden);
    value.clone_into(&mut field.value);
    field
}

/// A button that sends the title to `player`.
fn button(
    view: &TitleView,
    watching: &Watching,
    player: &str,
    resume: bool,
    submit: String,
) -> Block {
    Block::Form {
        title: String::new(),
        note: None,
        command: command(view, watching),
        fields: vec![
            hidden("player", player),
            hidden("resume", if resume { "true" } else { "false" }),
        ],
        submit,
        error: None,
    }
}

/// The form that chooses the player, and where to start.
fn choose(tx: &Texts, view: &TitleView, watching: &Watching, players: &[Player]) -> Block {
    let shared = |name: &str| players.iter().filter(|one| one.name == name).count() > 1;
    let options = players
        .iter()
        .map(|player| {
            let label = if shared(&player.name) && !player.product.is_empty() {
                format!("{} ({})", player.name, player.product)
            } else {
                player.name.clone()
            };
            Choice::new(player.id.clone(), label)
        })
        .collect();
    let mut player = Field::new(
        "player",
        tx.t("titles.watch.player"),
        FieldKind::Choice { options },
    );
    player.required = true;
    let resume = match watching.title.position_secs.filter(|point| *point > 0) {
        Some(point) => {
            let from = tx
                .t("titles.watch.resume_at")
                .replace("{point}", &super::point(point));
            let options = vec![
                Choice::new("true", from),
                Choice::new("false", tx.t("titles.watch.from_start")),
            ];
            let mut field = Field::new(
                "resume",
                tx.t("titles.watch.start"),
                FieldKind::Choice { options },
            );
            field.value = "true".into();
            field
        }
        None => hidden("resume", "true"),
    };
    Block::Form {
        title: tx.t("titles.watch.choose"),
        note: None,
        command: command(view, watching),
        fields: vec![player, resume],
        submit: tx.t("titles.watch.there"),
        error: None,
    }
}

/// The row that leads to the title in the media server's own page.
fn open_in(tx: &Texts, view: &TitleView, open: &OpenAt) -> Block {
    let begun = view.detail.title.position_secs.is_some_and(|at| at > 0);
    let card = Card {
        title: tx.t(if begun {
            "titles.watch.continue_here"
        } else {
            "titles.watch.watch_here"
        }),
        action: Some(Action {
            label: tx.t("titles.watch.open_in").replace("{source}", &open.name),
            url: open.url.clone(),
            target: None,
        }),
        ..Card::default()
    };
    Block::Cards {
        title: String::new(),
        style: CardStyle::Panel,
        cards: vec![card],
    }
}

fn language(tx: &Texts, language: &Language) -> String {
    let name = tx.known("media.language", &language.code);
    if name == language.code && !language.name.is_empty() {
        language.name.clone()
    } else {
        name
    }
}

/// The languages of `all` that are whole subtitles, each once.
fn whole(all: &[Language]) -> Vec<&Language> {
    let mut found: Vec<&Language> = Vec::new();
    for language in all.iter().filter(|one| !one.forced) {
        if found.iter().all(|one| one.code != language.code) {
            found.push(language);
        }
    }
    found
}

/// The command that asks `source` for a subtitle of the page's title.
fn ask(tx: &Texts, view: &TitleView, source: &Source, code: &str, name: &str) -> Command {
    let title = &view.detail.title;
    let episode = title.kind == TitleKind::Episode;
    let mut arguments = Map::new();
    let mut put = |key: &str, value: Option<Value>| {
        if let Some(value) = value {
            arguments.insert(key.to_owned(), value);
        }
    };
    put("source", Some(json!(source.id)));
    put(
        "kind",
        Some(json!(if episode { "episode" } else { "film" })),
    );
    put("tmdb", title.ids.tmdb.map(|id| json!(id)));
    put("tvdb", title.ids.tvdb.map(|id| json!(id)));
    put("imdb", title.ids.imdb.as_ref().map(|id| json!(id)));
    let number = |value: Option<u32>| value.filter(|_| episode).map(|value| json!(value));
    put("season", number(title.season));
    put("episode", number(title.episode));
    put("language", Some(json!(code)));
    put("confirm", Some(json!(true)));
    let named = match short_number(tx, title) {
        Some(number) => format!("{} {number}", known_as(title)),
        None => title.title.clone(),
    };
    let question = tx
        .t("titles.subtitles.question")
        .replace("{language}", name)
        .replace("{title}", &named);
    Command::call("media_subtitle", Value::Object(arguments))
        .confirmed(question)
        .then(Target::MediaTitle {
            source: view.source.clone(),
            item: title.id.clone(),
        })
}

/// One line for each subtitle manager: what the title has, what was asked
/// for, and a button for each language it lacks.
fn subtitles(tx: &Texts, view: &TitleView) -> Vec<Block> {
    let sources = &view.offers.subtitles;
    sources
        .iter()
        .map(|source| {
            if source.error.is_some() {
                return quiet(tx, "titles.source_silent", &source.name);
            }
            if !source.subtitled.known {
                return note(tx.t("titles.subtitles.unknown"));
            }
            let cells = line(tx, view, source);
            Block::Table {
                title: String::new(),
                note: None,
                columns: cells.iter().map(|_| Column::text("")).collect(),
                rows: vec![cells],
            }
        })
        .collect()
}

fn line(tx: &Texts, view: &TitleView, source: &Source) -> Vec<Cell> {
    let listed = |languages: &[&Language]| {
        let names: Vec<String> = languages.iter().map(|one| language(tx, one)).collect();
        names.join(", ")
    };
    let has = whole(&source.subtitled.has);
    let missing = whole(&source.subtitled.missing);
    let mut cells = vec![Cell::text(if has.is_empty() {
        tx.t("titles.subtitles.none")
    } else {
        tx.t("titles.subtitles.has")
            .replace("{languages}", &listed(&has))
    })];
    // What was asked for, and may no longer be listed as missing.
    let mut codes: Vec<&str> = missing.iter().map(|one| one.code.as_str()).collect();
    for ask in &source.asks {
        if !codes.contains(&ask.code.as_str()) {
            codes.push(&ask.code);
        }
    }
    let mut cannot: Vec<&Language> = Vec::new();
    for code in codes {
        let listed_as = missing
            .iter()
            .chain(&has)
            .find(|one| one.code == code)
            .map(|one| (*one).clone())
            .unwrap_or_else(|| Language {
                code: code.to_owned(),
                name: String::new(),
                forced: false,
                hi: false,
            });
        let name = language(tx, &listed_as);
        // Newest first: the first of a language is how it stands.
        let state = source.asks.iter().find(|ask| ask.code == code);
        let state = state.map(|ask| ask.state);
        if let Some(state) = state {
            let key = match state {
                Asked::Searching => "titles.subtitles.searching",
                Asked::Found => "titles.subtitles.found",
                Asked::NotFound => "titles.subtitles.not_found",
                Asked::Failed => "titles.subtitles.failed",
            };
            cells.push(Cell::text(tx.t(key).replace("{language}", &name)));
            if matches!(state, Asked::Searching | Asked::Found) {
                continue;
            }
        }
        let Some(wanted) = missing.iter().find(|one| one.code == code) else {
            continue;
        };
        if source.can_ask {
            cells.push(Cell::Command {
                label: tx.t("titles.subtitles.ask").replace("{language}", &name),
                command: ask(tx, view, source, code, &name),
            });
        } else if state.is_none() {
            cannot.push(wanted);
        }
    }
    if !cannot.is_empty() {
        let text = tx.t("titles.subtitles.missing");
        cells.push(Cell::text(text.replace("{languages}", &listed(&cannot))));
    }
    cells
}

#[cfg(test)]
mod tests;
