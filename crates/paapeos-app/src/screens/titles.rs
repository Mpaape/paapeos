//! Films and series on a phone, a computer and in the portal (ADR 64): what
//! the person was watching presented large, a row for each shelf of their
//! media sources, a library a page at a time, and the page of a film, a
//! series, a season or an episode. Everything is what the source reported;
//! a picture is a path of paapeOS, never an address of the media server, and
//! why a source failed is never written, since that may name one.

use super::{duration, Texts};
use paapeos_core::api::MediaServer;
use paapeos_core::media_catalog::{
    picture_path, HomeShelf, HomeShelfKind, MediaHome, PictureKind, Title, TitleDetail, TitleKind,
    TitlePage,
};
use paapeos_core::model::{Audience, Library, Module};
use paapeos_core::presentation::ui::{
    Block, Card, CardStyle, Cell, Column, Meter, Screen, Target, Tone,
};
use paapeos_core::service::Capability;

mod actions;
pub use actions::{Offers, OpenAt, Players, Watching};

/// The widths asked for, of [`paapeos_core::media_catalog::PICTURE_WIDTHS`]:
/// a poster, a wide picture in a row, and the one at the top of a page.
const POSTER: u32 = 320;
const WIDE: u32 = 480;
const LARGE: u32 = 1280;
/// How many of the episodes that follow are drawn under one.
const FOLLOWING: usize = 12;

/// One page of a library, with its name.
#[derive(Debug, Clone)]
pub struct LibraryView {
    /// The source's service id.
    pub source: String,
    /// The library's id in it.
    pub library: String,
    /// The library's own name.
    pub name: String,
    /// Its titles.
    pub page: TitlePage,
}

/// One title and what its page needs around it.
#[derive(Debug, Clone)]
pub struct TitleView {
    /// The source's service id.
    pub source: String,
    /// The title, its seasons or episodes and the one to watch next.
    pub detail: TitleDetail,
    /// The seasons of the series a season or an episode belongs to; empty
    /// when they could not be read.
    pub seasons: Vec<Title>,
    /// The episodes after this one in its season, in order.
    pub following: Vec<Title>,
    /// What can be done with the title.
    pub offers: Offers,
}

/// Where the card of a library of the media screen leads: its titles, when
/// the server has a catalogue that holds it. It is found by its id, and by its
/// name only when the server gives none.
pub(super) fn library_target(server: &MediaServer, library: &Library) -> Option<Target> {
    let catalog = server.catalog.as_ref()?;
    let found = catalog.libraries.iter().find(|known| match &library.id {
        Some(id) => known.id == *id,
        None => known.title == library.title,
    })?;
    Some(Target::MediaLibrary {
        source: catalog.id.clone(),
        library: found.id.clone(),
        offset: None,
    })
}

fn screen(title: String, blocks: Vec<Block>) -> Screen {
    Screen {
        module: Module::Media,
        title,
        blocks,
    }
}

/// `90` minutes as `1h 30m`, `48` as `48 min`.
fn length(tx: &Texts, minutes: u64) -> String {
    if minutes < 60 {
        tx.t("titles.minutes")
            .replace("{count}", &minutes.to_string())
    } else {
        duration(minutes * 60)
    }
}

/// `1512` seconds as `25:12`, `4320` as `1:12:00`.
fn point(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours == 0 {
        format!("{minutes}:{seconds:02}")
    } else {
        format!("{hours}:{minutes:02}:{seconds:02}")
    }
}

/// The point reached in a title that was begun and not finished.
fn reached(title: &Title) -> Option<u64> {
    title.position_secs.filter(|seconds| *seconds > 0)
}

/// How long a title that was begun still lasts: `23 min left`.
fn left(tx: &Texts, title: &Title) -> Option<String> {
    let minutes = left_minutes(title)?;
    Some(if minutes < 60 {
        tx.count("titles.left_minutes", minutes)
    } else {
        tx.t("titles.left")
            .replace("{time}", &duration(minutes * 60))
    })
}

/// How many minutes a title that was begun still lasts.
pub(super) fn left_minutes(title: &Title) -> Option<u64> {
    let whole = title.minutes?.checked_mul(60)?;
    let left = whole
        .checked_sub(reached(title)?)
        .filter(|seconds| *seconds > 0)?;
    Some(left.div_ceil(60))
}

/// The wide picture of a title, for the stage of the media.
pub(super) fn still_of(source: &str, title: &Title) -> Option<String> {
    wide(source, title, LARGE)
}

/// How much of a title that was begun was watched, with `label` beside it.
fn progress(title: &Title, label: String) -> Vec<Meter> {
    let part = |seconds: u64| {
        let whole = title.minutes.filter(|minutes| *minutes > 0)? * 60;
        #[allow(clippy::cast_precision_loss)]
        let percent = seconds as f64 * 100.0 / whole as f64;
        Some(percent.min(100.0))
    };
    reached(title)
        .and_then(part)
        .map(|percent| Meter {
            label,
            percent: Some(percent),
            ..Meter::default()
        })
        .into_iter()
        .collect()
}

/// `S2 E5`, when both numbers are known.
fn short_number(tx: &Texts, title: &Title) -> Option<String> {
    Some(
        tx.t("titles.season_episode")
            .replace("{season}", &title.season?.to_string())
            .replace("{episode}", &title.episode?.to_string()),
    )
}

/// `Season 2, episode 5`, when both numbers are known.
fn long_number(tx: &Texts, title: &Title) -> Option<String> {
    Some(
        tx.t("titles.season_episode_long")
            .replace("{season}", &title.season?.to_string())
            .replace("{episode}", &title.episode?.to_string()),
    )
}

/// `Season 2`; the specials keep the name their source gives them.
fn season_name(tx: &Texts, title: &Title) -> String {
    match title.season {
        Some(season) if season > 0 => tx
            .t("titles.season")
            .replace("{season}", &season.to_string()),
        _ => title.title.clone(),
    }
}

/// What a person calls a title in a row of several: an episode or a season
/// goes by its series.
pub(super) fn known_as(title: &Title) -> &str {
    title.series.as_deref().unwrap_or(&title.title)
}

fn joined(parts: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    let parts: Vec<String> = parts
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// The picture of the first of `kinds` the title has.
fn image(source: &str, title: &Title, kinds: &[PictureKind], width: u32) -> Option<String> {
    let kind = kinds.iter().find(|kind| title.pictures.contains(kind))?;
    picture_path(source, &title.id, *kind, width)
}

fn opens(source: &str, item: &str) -> Option<Target> {
    Some(Target::MediaTitle {
        source: source.to_owned(),
        item: item.to_owned(),
    })
}

/// One short line that says what a title is: `Film, 2021`, `4 seasons`.
fn what(tx: &Texts, title: &Title) -> Option<String> {
    match title.kind {
        TitleKind::Film => joined([
            Some(tx.t("media.kind_movie")),
            title.year.map(|year| year.to_string()),
        ]),
        TitleKind::Series => Some(match title.children {
            Some(seasons) => tx.count("titles.seasons", seasons.into()),
            None => tx.t("media.kind_tv"),
        }),
        TitleKind::Season => Some(season_name(tx, title)),
        TitleKind::Episode => short_number(tx, title).or_else(|| Some(title.title.clone())),
    }
}

/// A title as a poster of a shelf or of a library.
pub(super) fn poster(tx: &Texts, source: &str, title: &Title) -> Card {
    Card {
        title: known_as(title).to_owned(),
        subtitle: what(tx, title),
        target: opens(source, &title.id),
        image: image(source, title, &[PictureKind::Poster], POSTER),
        ..Card::default()
    }
}

/// A title to go on with, as a frame with the point reached on it.
fn still(tx: &Texts, source: &str, title: &Title) -> Card {
    let number = match title.kind {
        TitleKind::Film => Some(tx.t("media.kind_movie")),
        _ => what(tx, title),
    };
    let time = left(tx, title);
    Card {
        title: known_as(title).to_owned(),
        subtitle: joined([number, time.clone()]),
        meters: progress(title, time.unwrap_or_default()),
        target: opens(source, &title.id),
        image: wide(source, title, WIDE),
        ..Card::default()
    }
}

/// An episode in a row of its own season: `6. Its name`, and how long it is.
fn episode(tx: &Texts, source: &str, title: &Title) -> Card {
    let time = left(tx, title);
    let state = if title.watched == Some(true) && reached(title).is_none() {
        Some(tx.t("titles.watched"))
    } else {
        time.clone()
    };
    Card {
        title: match title.episode {
            Some(number) => format!("{number}. {}", title.title),
            None => title.title.clone(),
        },
        // Always a line, so that the only card without one is a link.
        subtitle: joined([title.minutes.map(|minutes| length(tx, minutes)), state])
            .or_else(|| Some(tx.t("titles.episode"))),
        meters: progress(title, time.unwrap_or_default()),
        target: opens(source, &title.id),
        image: wide(source, title, WIDE),
        ..Card::default()
    }
}

/// The wide picture of a title: its own frame, else what lies behind it,
/// else its poster.
fn wide(source: &str, title: &Title, width: u32) -> Option<String> {
    image(
        source,
        title,
        &[
            PictureKind::Still,
            PictureKind::Backdrop,
            PictureKind::Poster,
        ],
        width,
    )
}

fn feature(card: Card) -> Block {
    Block::Cards {
        title: String::new(),
        style: CardStyle::Feature,
        cards: vec![card],
    }
}

/// The sentence of a house with nothing to watch, or of one that shows this
/// person none of it. Who looks after the lab also reads what to add.
fn nothing(tx: &Texts, configured: bool) -> Block {
    let hint = !configured && Audience::Viewer.admits(tx.caller);
    Block::Notice {
        title: String::new(),
        tone: if configured {
            Tone::Empty
        } else {
            Tone::NotConfigured
        },
        text: tx.t("titles.none"),
        detail: hint.then(|| tx.t("state.not_configured_hint")),
        code: hint.then(|| tx.hint_for(Capability::Media)),
    }
}

/// One quiet line about a source that failed, by its name alone.
fn quiet(tx: &Texts, key: &str, source: &str) -> Block {
    Block::Notice {
        title: String::new(),
        tone: Tone::Failed,
        text: tx.t(key).replace("{source}", source),
        detail: None,
        code: None,
    }
}

/// Films and series: what to go on with, then a row for each shelf.
#[must_use]
pub fn home(tx: &Texts, home: &MediaHome) -> Screen {
    let mut blocks = Vec::new();
    // The shelf the large title came from: it is not repeated there.
    let own = home.hero.as_ref().and_then(|hero| {
        home.shelves.iter().find(|shelf| {
            shelf.kind != HomeShelfKind::Library
                && shelf.source == hero.source
                && shelf.items.iter().any(|title| title.id == hero.title.id)
        })
    });
    let begun = own.is_some_and(|shelf| shelf.kind == HomeShelfKind::Continue);
    if let Some(hero) = &home.hero {
        blocks.push(feature(large(tx, &hero.source, &hero.title, begun)));
    }
    for source in home.sources.iter().filter(|source| source.error.is_some()) {
        let answered = home.shelves.iter().any(|shelf| shelf.source == source.id);
        let key = if answered {
            "titles.source_partly"
        } else {
            "titles.source_silent"
        };
        blocks.push(quiet(tx, key, &source.name));
    }
    let name = |shelf: &HomeShelf| match shelf.kind {
        HomeShelfKind::Continue => tx.t("titles.continue_watching"),
        HomeShelfKind::Recent if own == Some(shelf) => tx.t("titles.also_arrived"),
        HomeShelfKind::Recent => tx.t("titles.arrived"),
        HomeShelfKind::Library => shelf.title.clone().unwrap_or_default(),
    };
    let names: Vec<String> = home.shelves.iter().map(name).collect();
    for (shelf, name) in home.shelves.iter().zip(&names) {
        let shown = shelf.items.iter().filter(|title| {
            own != Some(shelf)
                || home
                    .hero
                    .as_ref()
                    .is_none_or(|hero| hero.title.id != title.id)
        });
        let (style, mut cards): (_, Vec<Card>) = if shelf.kind == HomeShelfKind::Continue {
            let cards = shown.map(|title| still(tx, &shelf.source, title));
            (CardStyle::Still, cards.collect())
        } else {
            let cards = shown.map(|title| poster(tx, &shelf.source, title));
            (CardStyle::Shelf, cards.collect())
        };
        if cards.is_empty() {
            continue;
        }
        // Two sources may have a row of the same name.
        let source = home.sources.iter().find(|source| source.id == shelf.source);
        let title = match source {
            Some(source) if names.iter().filter(|other| *other == name).count() > 1 => {
                format!("{name} · {}", source.name)
            }
            _ => name.clone(),
        };
        if let (true, Some(library)) = (shelf.more, &shelf.library) {
            cards.push(Card {
                title: tx.t("titles.see_all"),
                subtitle: Some(tx.t("titles.in_library").replace("{library}", name)),
                target: Some(Target::MediaLibrary {
                    source: shelf.source.clone(),
                    library: library.clone(),
                    offset: None,
                }),
                ..Card::default()
            });
        }
        blocks.push(Block::Cards {
            title,
            style,
            cards,
        });
    }
    if home.shelves.is_empty() && home.sources.iter().all(|source| source.error.is_none()) {
        blocks.push(nothing(tx, !home.sources.is_empty()));
    }
    screen(tx.t("titles.title"), blocks)
}

/// The title presented large: what the person was watching, or what arrived
/// last while nobody has started anything.
fn large(tx: &Texts, source: &str, title: &Title, begun: bool) -> Card {
    let subtitle = match (title.kind, long_number(tx, title)) {
        (TitleKind::Episode, Some(number)) => Some(format!("{number}: {}", title.title)),
        (TitleKind::Series, _) => joined([Some(tx.t("media.kind_tv")), what(tx, title)])
            .filter(|_| title.children.is_some())
            .or_else(|| what(tx, title)),
        _ => what(tx, title),
    };
    Card {
        title: known_as(title).to_owned(),
        eyebrow: (!begun).then(|| tx.t("titles.arrived")),
        subtitle,
        meters: progress(title, left(tx, title).unwrap_or_default()),
        footer: Some(tx.t(if begun {
            "titles.continue"
        } else {
            "titles.see"
        })),
        target: opens(source, &title.id),
        image: image(
            source,
            title,
            &[
                PictureKind::Backdrop,
                PictureKind::Still,
                PictureKind::Poster,
            ],
            LARGE,
        ),
        ..Card::default()
    }
}

/// One library, a page at a time.
#[must_use]
pub fn library(tx: &Texts, view: &LibraryView) -> Screen {
    let mut cards: Vec<Card> = view
        .page
        .items
        .iter()
        .map(|title| poster(tx, &view.source, title))
        .collect();
    if let Some(offset) = view.page.next_offset {
        cards.push(Card {
            title: tx.t("titles.more"),
            target: Some(Target::MediaLibrary {
                source: view.source.clone(),
                library: view.library.clone(),
                offset: Some(offset),
            }),
            ..Card::default()
        });
    }
    let blocks = if cards.is_empty() {
        vec![tx.empty(String::new())]
    } else {
        vec![Block::Cards {
            title: String::new(),
            style: CardStyle::Poster,
            cards,
        }]
    };
    screen(view.name.clone(), blocks)
}

/// The page of a film, a series, a season or an episode.
#[must_use]
pub fn title(tx: &Texts, view: &TitleView) -> Screen {
    let title = &view.detail.title;
    let source = &view.source;
    let mut card = head(tx, source, title);
    // What came of pressing Watch takes the summary's place.
    let watched = view.offers.watch.as_ref();
    if watched.is_some_and(|watch| watch.latest.is_some()) {
        card.lines.clear();
    }
    let mut blocks = vec![feature(card)];
    match title.kind {
        TitleKind::Film => blocks.extend(actions::actions(tx, view)),
        TitleKind::Episode => {
            blocks.extend(actions::actions(tx, view));
            blocks.extend(following(tx, view));
        }
        TitleKind::Series => {
            blocks.extend(next(tx, view));
            blocks.extend(actions::watch(tx, view));
            blocks.extend(seasons(tx, source, &view.detail.children, None));
        }
        TitleKind::Season => {
            blocks.extend(next(tx, view));
            blocks.extend(actions::watch(tx, view));
            blocks.push(episodes(tx, view));
        }
    }
    if matches!(title.kind, TitleKind::Season | TitleKind::Episode) {
        let around = seasons(
            tx,
            source,
            &view.seasons,
            (title.kind == TitleKind::Season).then_some(title.id.as_str()),
        );
        // Without its seasons, the series itself is still a way on.
        blocks.extend(around.or_else(|| {
            let series = title.series_id.as_deref()?;
            view.seasons.is_empty().then(|| Block::Cards {
                title: tx.t("media.kind_tv"),
                style: CardStyle::Panel,
                cards: vec![Card {
                    title: known_as(title).to_owned(),
                    target: opens(source, series),
                    ..Card::default()
                }],
            })
        }));
    }
    screen(known_as(title).to_owned(), blocks)
}

/// The head of a title's page: its picture, what it is, how far it was
/// watched and its summary.
fn head(tx: &Texts, source: &str, title: &Title) -> Card {
    let minutes = title.minutes.map(|minutes| length(tx, minutes));
    let year = title.year.map(|year| year.to_string());
    let seen = match (title.unwatched, title.children) {
        (Some(unwatched), Some(all)) if unwatched <= all && title.kind == TitleKind::Season => {
            Some(
                tx.t("titles.watched_of")
                    .replace("{seen}", &(all - unwatched).to_string())
                    .replace("{count}", &all.to_string()),
            )
        }
        _ => None,
    };
    let eyebrow = match title.kind {
        TitleKind::Film => joined([what(tx, title), minutes]),
        TitleKind::Series => joined([
            Some(tx.t("media.kind_tv")),
            title
                .children
                .map(|seasons| tx.count("titles.seasons", seasons.into())),
            year,
        ]),
        TitleKind::Season => seen.or_else(|| {
            title
                .children
                .map(|episodes| tx.count("titles.episodes", episodes.into()))
        }),
        TitleKind::Episode => joined([long_number(tx, title), minutes]),
    };
    let stopped = reached(title).map(|seconds| {
        let stopped = tx.t("titles.stopped").replace("{point}", &point(seconds));
        joined([Some(stopped), left(tx, title)]).unwrap_or_default()
    });
    let meters = progress(title, stopped.clone().unwrap_or_default());
    Card {
        title: match title.kind {
            TitleKind::Season => season_name(tx, title),
            _ => title.title.clone(),
        },
        eyebrow,
        subtitle: match &stopped {
            // Without a length there is no bar to write it beside.
            Some(stopped) if meters.is_empty() => Some(stopped.clone()),
            None if title.watched == Some(true) => Some(tx.t("titles.watched")),
            _ => None,
        },
        lines: title.summary.clone().into_iter().collect(),
        meters,
        image: image(
            source,
            title,
            if title.kind == TitleKind::Episode {
                &[
                    PictureKind::Still,
                    PictureKind::Backdrop,
                    PictureKind::Poster,
                ]
            } else {
                &[
                    PictureKind::Backdrop,
                    PictureKind::Poster,
                    PictureKind::Still,
                ]
            },
            LARGE,
        ),
        ..Card::default()
    }
}

/// The episode to watch next, of a series or a season.
fn next(tx: &Texts, view: &TitleView) -> Option<Block> {
    let title = view.detail.next.as_ref()?;
    let mut card = episode(tx, &view.source, title);
    if let Some(number) = short_number(tx, title) {
        card.title = format!("{number} · {}", title.title);
    }
    Some(Block::Cards {
        title: tx.t("titles.up_next"),
        style: CardStyle::Still,
        cards: vec![card],
    })
}

/// The episodes after this one, and the way to all of its season.
fn following(tx: &Texts, view: &TitleView) -> Option<Block> {
    if view.following.is_empty() {
        return None;
    }
    let mut cards: Vec<Card> = view
        .following
        .iter()
        .take(FOLLOWING)
        .map(|title| episode(tx, &view.source, title))
        .collect();
    let number = view.detail.title.season;
    if let Some(season) = view.seasons.iter().find(|season| season.season == number) {
        cards.push(Card {
            title: match season.season {
                Some(number) if number > 0 => tx
                    .t("titles.see_season")
                    .replace("{season}", &number.to_string()),
                _ => season.title.clone(),
            },
            target: opens(&view.source, &season.id),
            ..Card::default()
        });
    }
    Some(Block::Cards {
        title: tx.t("titles.up_next"),
        style: CardStyle::Still,
        cards,
    })
}

/// The seasons of a series, but `current`, with how many episodes are left
/// to watch of each.
fn seasons(tx: &Texts, source: &str, all: &[Title], current: Option<&str>) -> Option<Block> {
    let cards: Vec<Card> = all
        .iter()
        .filter(|season| current != Some(season.id.as_str()))
        .map(|season| {
            let state = match (season.unwatched, season.children) {
                (Some(0), _) => Some(tx.t("titles.watched").to_lowercase()),
                (Some(unwatched), _) => Some(tx.count("titles.to_watch", unwatched.into())),
                (None, Some(episodes)) => Some(tx.count("titles.episodes", episodes.into())),
                (None, None) => None,
            };
            Card {
                subtitle: joined([Some(season_name(tx, season)), state]),
                ..poster(tx, source, season)
            }
        })
        .collect();
    (!cards.is_empty()).then(|| Block::Cards {
        title: tx.t(if current.is_some() {
            "titles.other_seasons"
        } else {
            "titles.all_seasons"
        }),
        style: CardStyle::Shelf,
        cards,
    })
}

/// The episodes of a season, each leading to its page.
fn episodes(tx: &Texts, view: &TitleView) -> Block {
    let heading = tx.t("titles.episodes_title");
    if view.detail.children.is_empty() {
        return tx.empty(heading);
    }
    let rows = view.detail.children.iter().map(|title| {
        let state = match reached(title) {
            Some(seconds) => Cell::text(tx.t("titles.stopped").replace("{point}", &point(seconds))),
            None if title.watched == Some(true) => Cell::text(tx.t("titles.watched")),
            None => Cell::Empty,
        };
        vec![
            Cell::optional(title.episode.map(|number| number.to_string()).as_deref()),
            Cell::Open {
                text: title.title.clone(),
                target: Target::MediaTitle {
                    source: view.source.clone(),
                    item: title.id.clone(),
                },
            },
            Cell::optional(title.minutes.map(|minutes| length(tx, minutes)).as_deref()),
            state,
        ]
    });
    Block::Table {
        title: heading,
        note: None,
        columns: vec![
            Column::text(tx.t("titles.col.number")),
            Column::text(tx.t("titles.episode")),
            Column::number(tx.t("titles.col.length")),
            Column::text(tx.t("titles.watched")),
        ],
        rows: rows.collect(),
    }
}

/// What a person reads who may not browse media at all.
#[must_use]
pub fn not_shown(tx: &Texts) -> Screen {
    let text = tx.note(String::new(), Tone::NotConfigured, "titles.none");
    screen(tx.t("titles.title"), vec![text])
}

/// The page of a title or a library that is not there; the same for one of a
/// source this person is not given.
#[must_use]
pub fn not_found(tx: &Texts) -> Screen {
    let text = tx.note(String::new(), Tone::Failed, "titles.not_found");
    screen(tx.t("titles.title"), vec![text])
}

/// The page of a title or a library whose source did not answer.
#[must_use]
pub fn silent(tx: &Texts, source: &str) -> Screen {
    let text = quiet(tx, "titles.source_silent", source);
    screen(tx.t("titles.title"), vec![text])
}

#[cfg(test)]
mod tests;
