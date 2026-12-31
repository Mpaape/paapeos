//! The media (ADR 88): what plays or is to go on with, what is arriving, and
//! what was added lately with its real covers. A cover is a path of paapeOS;
//! what has none is a line, never a made one.

use super::inside::sentence;
use super::requests;
use super::states::rows;
use super::titles::{self, left_minutes, poster, still_of};
use super::Texts;
use crate::Media;
use paapeos_core::media_catalog::{
    picture_path, HomeShelfKind, MediaHome, PictureKind, Title, TitleKind,
};
use paapeos_core::media_requests::{Followed, Progress};
use paapeos_core::model::{Download, Health, Module, Playback};
use paapeos_core::presentation::figure::{Arriving, Figure, ARRIVING_MAX};
use paapeos_core::presentation::format;
use paapeos_core::presentation::ui::{
    Action, Block, Card, CardStyle, Fact, Mark, Meter, Screen, Status, Target,
};
use paapeos_core::section::Failure;
use paapeos_core::service::Capability;

/// The most lines a row says of what is behind it.
const LINES: usize = 40;

/// What the media screen is made from, for one reader.
#[derive(Clone, Copy)]
pub struct Shown<'a> {
    /// What the services said.
    pub media: &'a Media,
    /// The requests followed, a list for each request manager in the order
    /// of the media's own; `None` where nothing is followed.
    pub followed: &'a [Option<Vec<Followed>>],
    /// What the media sources hold, when the reader browses it.
    pub home: Option<&'a MediaHome>,
    /// Whether the reader has films and series to open.
    pub titles: bool,
    /// Whether the reader follows requests.
    pub requests: bool,
}

/// What is on the stage.
struct Stage<'a> {
    name: String,
    /// Of a series, which of its episodes.
    episode: Option<String>,
    device: Option<String>,
    found: Option<(&'a str, &'a Title)>,
    plays: bool,
}

/// The media screen: what plays, what arrives, and what each of the services
/// has to say, once.
pub fn media(tx: &Texts, shown: &Shown) -> Screen {
    let blocks = blocks(tx, shown);
    let again = Target::Module {
        module: Module::Media,
    };
    let blocks = tx.settle_failures(blocks, "media.off_what", again);
    tx.screen(Module::Media, blocks)
}

fn bare() -> Figure {
    Figure::Playing {
        title: None,
        picture: None,
        place: None,
        position: None,
        left: None,
        arriving: Vec::new(),
    }
}

fn unconfigured(media: &Media) -> bool {
    media.servers.is_empty()
        && media.downloads.is_empty()
        && media.wanted.is_empty()
        && media.requests.is_empty()
        && media.indexers.is_empty()
        && media.subtitles.is_empty()
}

fn blocks(tx: &Texts, shown: &Shown) -> Vec<Block> {
    let media = shown.media;
    if unconfigured(media) {
        let (none, note) = (tx.t("media.none"), tx.t("media.none_note"));
        let mut blocks = tx.nothing(bare(), none, note, true);
        blocks.push(tx.not_configured(String::new(), tx.hint_for(Capability::Media)));
        return blocks;
    }
    let stage = stage(shown);
    let arriving = arriving(shown);
    let mut blocks = match (&stage, server_off(media)) {
        // Nothing to show for it, and the reason is that it does not answer.
        (None, Some(failure)) if arriving.is_empty() => {
            // What goes on without it, when that is so.
            let others = media.downloads.iter().any(|one| one.data.ready().is_some())
                || media.requests.iter().any(|one| one.data.ready().is_some());
            let said = (tx.t("media.off"), others.then(|| tx.t("media.off_note")));
            let mut blocks = tx.silent(bare(), said, failure, Some(Module::Media));
            // Said in its row too, among the others: once is enough.
            blocks.extend(told(tx, shown, false));
            blocks.extend(lately(tx, shown.home));
            return blocks;
        }
        _ => vec![figure(tx, stage.as_ref(), arriving.clone())],
    };
    blocks.push(answer(tx, stage.as_ref(), &arriving));
    if shown.titles {
        blocks.extend(tx.goes(tx.t("titles.title"), Target::MediaHome));
    }
    if shown.requests {
        blocks.extend(tx.goes(tx.t("requests.title"), Target::MediaRequests));
    }
    blocks.extend(told(tx, shown, true));
    blocks.extend(lately(tx, shown.home));
    blocks
}

/// Why no media server says what plays, when none of them does.
fn server_off(media: &Media) -> Option<&Failure> {
    let mut failures = media.servers.iter().map(|server| server.playing.failure());
    let first = failures.next()??;
    failures.all(|failure| failure.is_some()).then_some(first)
}

/// Whether `played`, as the media server names it, is the title `title`.
fn is_title(played: &Playback, title: &Title) -> bool {
    let named = |name: &str| played.title.contains(name);
    match &title.series {
        Some(series) => named(series) && named(&title.title),
        // Of an episode the catalogue may only have the series: its picture.
        None if title.kind == TitleKind::Series => played.title.starts_with(&title.title),
        None => played.title == title.title,
    }
}

/// The name of `title`, when it is an episode.
fn episode(title: &Title) -> Option<String> {
    title.series.as_ref().map(|_| title.title.clone())
}

/// What plays; else the first title to go on with.
fn stage<'a>(shown: &Shown<'a>) -> Option<Stage<'a>> {
    let shelves = shown.home.map_or(&[][..], |home| home.shelves.as_slice());
    let begun = || {
        let of = shelves
            .iter()
            .filter(|shelf| shelf.kind == HomeShelfKind::Continue);
        of.flat_map(|shelf| {
            let source = shelf.source.as_str();
            shelf.items.iter().map(move |title| (source, title))
        })
    };
    let known = || {
        let all = shelves.iter().filter(|s| s.kind != HomeShelfKind::Continue);
        all.flat_map(|shelf| {
            let source = shelf.source.as_str();
            shelf.items.iter().map(move |title| (source, title))
        })
    };
    let servers = shown.media.servers.iter();
    let mut playing = servers.filter_map(|server| server.playing.ready()?.first());
    if let Some(played) = playing.next() {
        let found = begun()
            .chain(known())
            .find(|(_, title)| is_title(played, title));
        let episode = found.and_then(|(_, title)| episode(title));
        return Some(Stage {
            // Of an episode the catalogue knows, the series and then itself.
            name: match (&episode, found) {
                (Some(_), Some((_, title))) => titles::known_as(title).to_string(),
                _ => played.title.clone(),
            },
            episode,
            device: played.player.clone(),
            found,
            plays: true,
        });
    }
    begun().next().map(|(source, title)| Stage {
        name: titles::known_as(title).to_string(),
        episode: episode(title),
        device: None,
        found: Some((source, title)),
        plays: false,
    })
}

/// A name as it is compared: its letters and its digits.
fn letters(name: &str) -> String {
    let kept = name.chars().filter(|c| c.is_alphanumeric());
    kept.flat_map(char::to_lowercase).collect()
}

/// The requests that are neither refused nor there yet.
fn on_their_way<'a>(shown: &Shown<'a>) -> Vec<&'a Followed> {
    use Progress::{Approved, Downloading, Searching, Stuck};
    let all = shown.followed.iter().flatten().flatten();
    all.filter(|one| matches!(one.state, Downloading | Stuck | Searching | Approved))
        .collect()
}

/// How many requests are on their way, and behind the row where each is.
fn underway(tx: &Texts, shown: &Shown) -> Option<Card> {
    let asked = on_their_way(shown);
    let line = |one: &&Followed| format!("{} · {}", one.title, requests::state_words(tx, one));
    (!asked.is_empty()).then(|| Card {
        title: tx.count("requests.waiting", asked.len() as u64),
        lines: asked.iter().take(LINES).map(line).collect(),
        mark: Some(Mark::Active),
        target: Some(Target::MediaRequests),
        ..Card::default()
    })
}

/// What was asked for and is on its way, then what is downloading that nobody
/// asked for here, each as far as it is.
fn arriving(shown: &Shown) -> Vec<Arriving> {
    let mut asked = on_their_way(shown);
    asked.sort_by_key(|one| std::cmp::Reverse(one.percent));
    let names: Vec<String> = asked.iter().map(|one| letters(&one.title)).collect();
    let asked = asked.into_iter().map(|one| Arriving {
        title: one.title.clone(),
        picture: one.picture.clone(),
        share: f64::from(one.percent.unwrap_or(0)) / 100.0,
        target: Some(match &one.open {
            Some(open) => Target::MediaTitle {
                source: open.source.clone(),
                item: open.item.clone(),
            },
            None => Target::MediaRequests,
        }),
    });
    let items = shown.media.downloads.iter();
    let items = items.filter_map(|source| source.data.ready());
    let others = items.flat_map(|downloads| &downloads.items).filter(|item| {
        let title = letters(&item.title);
        !names
            .iter()
            .any(|name| !name.is_empty() && title.contains(name))
    });
    let others = others.map(|item| Arriving {
        title: item.title.clone(),
        picture: None,
        share: item.progress_percent.unwrap_or(0.0) / 100.0,
        target: None,
    });
    asked.chain(others).take(ARRIVING_MAX).collect()
}

fn figure(tx: &Texts, stage: Option<&Stage>, arriving: Vec<Arriving>) -> Block {
    let found = stage.and_then(|stage| stage.found);
    let summary = match stage {
        Some(stage) => {
            let key = if stage.plays {
                "media.now"
            } else {
                "media.go_on"
            };
            format!("{}: {}.", tx.t(key), stage.name)
        }
        None if arriving.is_empty() => tx.t("media.nothing"),
        None => tx.count("media.arriving", arriving.len() as u64),
    };
    let position = found.and_then(|(_, title)| {
        let whole = title.minutes.filter(|minutes| *minutes > 0)? * 60;
        let at = title.position_secs.filter(|at| *at > 0)?;
        #[allow(clippy::cast_precision_loss)]
        let share = at as f64 / whole as f64;
        Some(share.min(1.0))
    });
    let left = found.and_then(|(_, title)| left_minutes(title));
    Figure::Playing {
        title: stage.map(|stage| stage.name.clone()),
        picture: found.and_then(|(source, title)| still_of(source, title)),
        place: stage.and_then(|stage| stage.device.clone()),
        position,
        left: left.and_then(|left| u32::try_from(left).ok()),
        arriving,
    }
    .block(&summary)
}

fn answer(tx: &Texts, stage: Option<&Stage>, arriving: &[Arriving]) -> Block {
    let Some(stage) = stage else {
        let count = arriving.len() as u64;
        if count == 0 {
            return sentence(
                Health::Up,
                tx.t("media.nothing"),
                tx.t("media.nothing_note"),
            );
        }
        return Block::Hero {
            eyebrow: tx.t("media.nothing_playing"),
            headline: arriving[0].title.clone(),
            health: Health::Up,
            facts: vec![Fact {
                value: count.to_string(),
                label: tx.t("media.arriving_unit"),
            }],
        };
    };
    let left = stage.found.and_then(|(_, title)| left_minutes(title));
    let state = tx.t(if stage.plays {
        "media.now"
    } else {
        "media.go_on"
    });
    let on = stage
        .device
        .as_ref()
        .map(|device| tx.with("media.on", &[("device", device)]));
    let which = stage.episode.clone();
    let (headline, note) = match left {
        Some(left) => (tx.count("media.left", left), [which, Some(state), on]),
        None => (state, [which, None, on]),
    };
    let note: Vec<String> = note.into_iter().flatten().collect();
    Block::Hero {
        eyebrow: note.join(" · "),
        headline,
        health: Health::Up,
        facts: vec![Fact {
            value: stage.name.clone(),
            label: String::new(),
        }],
    }
}

/// What was added lately, by its covers.
fn lately(tx: &Texts, home: Option<&MediaHome>) -> Option<Block> {
    let shelves = home.map_or(&[][..], |home| home.shelves.as_slice());
    let mut cards: Vec<Card> = Vec::new();
    for shelf in shelves.iter().filter(|s| s.kind == HomeShelfKind::Recent) {
        let posters = shelf.items.iter();
        cards.extend(posters.map(|title| poster(tx, &shelf.source, title)));
    }
    (!cards.is_empty()).then(|| Block::Cards {
        title: tx.t("titles.arrived"),
        style: CardStyle::Shelf,
        cards,
    })
}

/// One row each for what the services say, and none for what is in order and
/// asks for nothing. `servers`: also for a media server that does not answer.
fn told(tx: &Texts, shown: &Shown, servers: bool) -> Vec<Block> {
    let media = shown.media;
    let mut blocks: Vec<Block> = Vec::new();
    let mut cards: Vec<Card> = Vec::new();
    cards.extend(libraries(tx, shown));
    cards.extend(underway(tx, shown));
    if let Some(row) = rows(String::new(), cards) {
        blocks.push(row);
    }
    if let Some(queue) = downloads(tx, media) {
        blocks.push(queue);
    }
    if let Some(shelf) = missing(tx, shown.home, media) {
        blocks.push(shelf);
    }
    let mut cards: Vec<Card> = Vec::new();
    cards.extend(asked(tx, media));
    cards.extend(indexers(tx, media));
    cards.extend(subtitles(tx, media));
    if let Some(row) = rows(String::new(), cards) {
        blocks.push(row);
    }
    let mut silent: Vec<(&str, &Failure)> = Vec::new();
    if servers {
        let failed = media.servers.iter().filter_map(|server| {
            let failure = server.playing.failure();
            let failure = failure.or_else(|| server.libraries.failure())?;
            Some((server.name.as_str(), failure))
        });
        silent.extend(failed);
    }
    fn of<T>(source: &crate::MediaSource<T>) -> Option<(&str, &Failure)> {
        Some((source.name.as_str(), source.data.failure()?))
    }
    silent.extend(media.downloads.iter().filter_map(of));
    silent.extend(media.wanted.iter().filter_map(of));
    silent.extend(media.requests.iter().filter_map(of));
    silent.extend(media.indexers.iter().filter_map(of));
    silent.extend(media.subtitles.iter().filter_map(of));
    // A program that manages and downloads is asked for both, and is one.
    let mut names: Vec<&str> = Vec::new();
    for (name, failure) in silent {
        if !names.contains(&name) {
            names.push(name);
            blocks.push(tx.failed_source(name, failure));
        }
    }
    blocks
}

/// `72 films · 26 series · 1 anime`, in how many libraries.
fn libraries(tx: &Texts, shown: &Shown) -> Option<Card> {
    let mut all = Vec::new();
    for server in &shown.media.servers {
        let read = server.libraries.ready().map_or(&[][..], Vec::as_slice);
        all.extend(read.iter().map(|library| (server, library)));
    }
    let mut kinds: Vec<(String, u64)> = Vec::new();
    let count = all.len() as u64;
    let mut unread = false;
    for (_, library) in &all {
        let Some(items) = library.items else {
            unread = true;
            continue;
        };
        let kind = tx.known("media.library", &library.kind);
        match kinds.iter_mut().find(|(known, _)| *known == kind) {
            Some((_, sum)) => *sum += items,
            None => kinds.push((kind, items)),
        }
    }
    if count == 0 {
        return None;
    }
    // Of one library alone, its own titles.
    let own = match all.as_slice() {
        [(server, library)] => titles::library_target(server, library),
        _ => None,
    };
    kinds.sort_by_key(|(_, items)| std::cmp::Reverse(*items));
    let said: Vec<String> = kinds
        .iter()
        .map(|(kind, items)| {
            tx.with(
                "media.of_kind",
                &[("kind", kind), ("n", &items.to_string())],
            )
        })
        .collect();
    let whole = tx.count("media.in_libraries", count);
    Some(Card {
        title: if said.is_empty() {
            whole.clone()
        } else {
            said.join(" · ")
        },
        subtitle: match (said.is_empty(), unread) {
            (true, _) => Some(tx.t("common.no_data")),
            (false, true) => Some(format!("{whole} · {}", tx.t("media.uncounted"))),
            (false, false) => Some(whole),
        },
        target: own.or_else(|| shown.titles.then_some(Target::MediaHome)),
        ..Card::default()
    })
}

/// How many are arriving, one row for each series or film, the stuck first.
fn downloads(tx: &Texts, media: &Media) -> Option<Block> {
    let all: Vec<_> = media
        .downloads
        .iter()
        .filter_map(|source| source.data.ready().map(|data| (source.name.as_str(), data)))
        .collect();
    let mut items: Vec<(&str, &Download)> = all
        .iter()
        .flat_map(|(source, downloads)| downloads.items.iter().map(move |item| (*source, item)))
        .collect();
    let total: u64 = all.iter().map(|(_, downloads)| downloads.total).sum();
    let total = total.max(items.len() as u64);
    if total == 0 {
        return None;
    }
    items.sort_by_key(|(_, item)| item.issue.is_none());
    let cards = items
        .iter()
        .take(LINES)
        .copied()
        .map(|(source, item)| download(tx, source, item))
        .collect();
    Some(Block::Cards {
        title: tx.count("media.downloading", total),
        style: CardStyle::Row,
        cards,
    })
}

/// What is wrong with one download, in words.
fn download_reason(tx: &Texts, issue: &str, state: &str) -> String {
    let issue = issue.to_lowercase();
    let state = state.to_lowercase();
    let key = if issue.contains("stalled") {
        "media.reason.stalled"
    } else if issue.contains("import") || issue.contains("eligible") || state.contains("import") {
        "media.reason.import"
    } else if issue.contains("missing") {
        "media.reason.missing_files"
    } else if issue.contains("fail") || issue.contains("error") || issue.contains("client") {
        "media.reason.failed"
    } else {
        "media.reason.other"
    };
    tx.t(key)
}

fn download(tx: &Texts, source: &str, item: &Download) -> Card {
    let reason = item
        .issue
        .as_deref()
        .map(|issue| download_reason(tx, issue, &item.state));
    let speed = item
        .download_bytes_per_second
        .map(|rate| super::speed(tx, rate));
    let left = item.eta_seconds.map(|eta| tx.lasting(eta));
    let subtitle = match &reason {
        Some(reason) => Some(reason.clone()),
        None => {
            let said: Vec<String> = [speed, left].into_iter().flatten().collect();
            (!said.is_empty()).then(|| said.join(" · "))
        }
    };
    let action = item
        .url
        .as_ref()
        .filter(|_| !source.is_empty())
        .map(|url| Action {
            label: tx.t("media.open_in").replace("{program}", source),
            url: url.clone(),
            target: None,
        });
    Card {
        title: item.title.clone(),
        subtitle,
        image: item.picture.clone(),
        value: item.progress_percent.map(format::percent),
        mark: item.issue.is_none().then_some(Mark::Active),
        status: item.issue.is_some().then(|| attention(tx)),
        meters: item
            .progress_percent
            .map(|percent| Meter {
                label: tx.t("media.progress"),
                percent: Some(percent),
                ..Meter::default()
            })
            .into_iter()
            .collect(),
        lines: item.issue.clone().into_iter().collect(),
        url: item.url.clone(),
        action,
        ..Card::default()
    }
}

fn attention(tx: &Texts) -> Status {
    Status {
        health: Health::Degraded,
        label: tx.t("figure.attention"),
    }
}

/// One series or film of the missing shelf, with all its missing episodes
/// counted together.
struct Missing {
    title: String,
    series: bool,
    count: u64,
    /// The highest episode number missing in each season, by season.
    last: Vec<(u32, u32)>,
}

/// The season and episode of `S02E06 · Title` (a missing episode).
fn season_episode(detail: &str) -> Option<(u32, u32)> {
    let bytes = detail.as_bytes();
    if bytes.first() != Some(&b'S') {
        return None;
    }
    let digits = |at: usize| -> Option<(u32, usize)> {
        let end = bytes[at..]
            .iter()
            .position(|b| !b.is_ascii_digit())
            .map_or(bytes.len(), |n| at + n);
        if end == at {
            return None;
        }
        let value = detail.get(at..end)?.parse::<u32>().ok()?;
        Some((value, end))
    };
    let (season, at) = digits(1)?;
    if bytes.get(at) != Some(&b'E') {
        return None;
    }
    let (episode, _) = digits(at + 1)?;
    Some((season, episode))
}

/// The matching title in films and series, for its cover and its page.
fn known_title<'a>(
    home: Option<&'a MediaHome>,
    title: &str,
    series: bool,
) -> Option<(&'a str, &'a Title)> {
    let kind = if series {
        TitleKind::Series
    } else {
        TitleKind::Film
    };
    let name = title.trim().to_lowercase();
    home?
        .shelves
        .iter()
        .flat_map(|shelf| {
            shelf
                .items
                .iter()
                .map(move |item| (shelf.source.as_str(), item))
        })
        .find(|(_, item)| item.kind == kind && item.title.trim().to_lowercase() == name)
}

/// The missing series and films as one shelf of covers: one card for each,
/// with how many are missing and how much has already arrived. Its episodes
/// are not listed here; opening the title shows them.
fn missing(tx: &Texts, home: Option<&MediaHome>, media: &Media) -> Option<Block> {
    let mut groups: Vec<Missing> = Vec::new();
    for wanted in media.wanted.iter().filter_map(|source| source.data.ready()) {
        for item in &wanted.items {
            let episode = item.detail.as_deref().and_then(season_episode);
            let series = episode.is_some();
            let key = item.title.trim().to_lowercase();
            let at = groups.iter().position(|group| {
                group.series == series && group.title.trim().to_lowercase() == key
            });
            let group = match at {
                Some(at) => {
                    groups[at].count += 1;
                    &mut groups[at]
                }
                None => {
                    groups.push(Missing {
                        title: item.title.clone(),
                        series,
                        count: 1,
                        last: Vec::new(),
                    });
                    groups.last_mut().expect("the group just pushed")
                }
            };
            if let Some((season, episode)) = episode {
                if let Some(at) = group.last.iter().position(|(one, _)| *one == season) {
                    let last = &mut group.last[at].1;
                    *last = (*last).max(episode);
                } else {
                    group.last.push((season, episode));
                }
            }
        }
    }
    let total: u64 = groups.iter().map(|group| group.count).sum();
    if total == 0 {
        return None;
    }
    let cards = groups
        .iter()
        .map(|group| {
            let found = known_title(home, &group.title, group.series);
            let image = found.and_then(|(source, title)| {
                title
                    .pictures
                    .contains(&PictureKind::Poster)
                    .then(|| picture_path(source, &title.id, PictureKind::Poster, 320))
                    .flatten()
            });
            let missing = if group.series {
                tx.count("media.missing_episodes", group.count)
            } else {
                tx.count("media.missing_films", group.count)
            };
            let total: u64 = (if group.series {
                group.last.iter().map(|(_, last)| u64::from(*last)).sum()
            } else {
                group.count
            })
            .max(group.count);
            let have = total.saturating_sub(group.count);
            #[allow(clippy::cast_precision_loss)]
            let percent = if total > 0 {
                have as f64 * 100.0 / total as f64
            } else {
                0.0
            };
            Card {
                title: group.title.clone(),
                subtitle: Some(missing),
                image,
                target: Some(match found {
                    Some((source, title)) => Target::MediaTitle {
                        source: source.to_string(),
                        item: title.id.clone(),
                    },
                    None => Target::MediaAsk {
                        q: Some(group.title.clone()),
                    },
                }),
                meters: vec![Meter {
                    label: tx
                        .t("media.arrived")
                        .replace("{have}", &have.to_string())
                        .replace("{total}", &total.to_string()),
                    percent: Some(percent),
                    ..Meter::default()
                }],
                ..Card::default()
            }
        })
        .collect();
    Some(Block::Cards {
        title: tx.count("media.wanted", total),
        style: CardStyle::Shelf,
        cards,
    })
}

/// How many requests wait for somebody to approve them.
fn asked(tx: &Texts, media: &Media) -> Option<Card> {
    let read = media.requests.iter();
    let read = read.filter_map(|source| source.data.ready());
    let waiting: u64 = read.map(|requests| requests.pending).sum();
    (waiting > 0).then(|| Card {
        title: tx.count("media.to_approve", waiting),
        mark: Some(Mark::Waiting),
        target: Some(Target::MediaRequests),
        ..Card::default()
    })
}

/// The indexers that fail; nothing while all of them answer.
fn indexers(tx: &Texts, media: &Media) -> Option<Card> {
    let read = media.indexers.iter();
    let read: Vec<_> = read.filter_map(|source| source.data.ready()).collect();
    let mut lines: Vec<String> = Vec::new();
    for one in &read {
        for failure in &one.failing {
            let until = failure.disabled_until.as_deref().map(|at| {
                let at = format::timestamp(at);
                format!(" · {} {at}", tx.t("media.disabled_until").to_lowercase())
            });
            lines.push(format!("{}{}", failure.name, until.unwrap_or_default()));
        }
        lines.extend(one.issues.iter().cloned());
    }
    lines.truncate(LINES);
    let (enabled, total) = read.iter().fold((0, 0), |(enabled, total), one| {
        (enabled + one.enabled, total + one.total)
    });
    (!lines.is_empty()).then(|| Card {
        title: tx.t("media.indexers_failing"),
        subtitle: Some(tx.with(
            "media.indexers_of",
            &[("n", &enabled.to_string()), ("total", &total.to_string())],
        )),
        lines,
        status: Some(attention(tx)),
        ..Card::default()
    })
}

/// The subtitles that are missing, and what is wrong with who looks for them.
fn subtitles(tx: &Texts, media: &Media) -> Option<Card> {
    let read = media.subtitles.iter();
    let read: Vec<_> = read.filter_map(|source| source.data.ready()).collect();
    let sum = |of: fn(&paapeos_core::model::Subtitles) -> u64| -> u64 {
        read.iter().map(|one| of(one)).sum()
    };
    let (episodes, movies) = (sum(|one| one.episodes), sum(|one| one.movies));
    let providers = sum(|one| one.provider_issues);
    let said = [
        ("media.episodes_missing", episodes),
        ("media.movies_missing", movies),
        ("media.subtitle_providers", providers),
    ];
    let said = said.into_iter().filter(|(_, count)| *count > 0);
    let said: Vec<String> = said.map(|(key, count)| tx.count(key, count)).collect();
    let health = read.iter().flat_map(|one| &one.health).filter_map(|issue| {
        let said = [issue.object.clone(), issue.issue.clone()];
        let said: Vec<String> = said.into_iter().flatten().collect();
        (!said.is_empty()).then(|| said.join(": "))
    });
    let health: Vec<String> = health.collect();
    let wanted = read.iter().flat_map(|one| &one.wanted).map(|item| {
        let languages = item.languages.join(", ");
        let said = [
            Some(item.title.clone()),
            item.detail.clone(),
            Some(languages),
        ];
        let said = said.into_iter().flatten().filter(|text| !text.is_empty());
        said.collect::<Vec<_>>().join(" · ")
    });
    let wrong = providers > 0 || !health.is_empty();
    let lines: Vec<String> = health.iter().cloned().chain(wanted).take(LINES).collect();
    if said.is_empty() && lines.is_empty() {
        return None;
    }
    Some(Card {
        title: tx.t("media.subtitles"),
        subtitle: (!said.is_empty()).then(|| said.join(" · ")),
        lines,
        status: wrong.then(|| attention(tx)),
        ..Card::default()
    })
}

#[cfg(test)]
mod tests;
