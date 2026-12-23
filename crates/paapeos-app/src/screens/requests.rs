//! What was asked of the request managers, followed to where each request is
//! now, and one search over what the house has and what can be asked for
//! (ADR 64). Everything is what a source reported. Asking is the action
//! `media_request`, on a button only for whom that action lets ask, and
//! always behind its question.

use super::{duration, Texts};
use paapeos_core::media_catalog::{picture_path, PictureKind, TitleKind};
use paapeos_core::media_requests::{
    Availability, Everywhere, Followed, Following, Kind, Match, Progress, Reason,
};
use paapeos_core::model::{Health, Module};
use paapeos_core::presentation::ui::{
    Block, Card, CardStyle, Cell, Column, Command, Field, FieldKind, Meter, Screen, Status, Target,
    Tone,
};
use paapeos_core::service::Capability;
use serde_json::json;

/// The width asked of a poster beside a title of the house.
const POSTER: u32 = 320;
/// The longest summary of a title to ask for, in characters: two lines.
const SUMMARY: usize = 140;

fn screen(title: String, blocks: Vec<Block>) -> Screen {
    Screen {
        module: Module::Media,
        title,
        blocks,
    }
}

/// One quiet line about something that did not answer.
fn quiet(text: String) -> Block {
    Block::Notice {
        title: String::new(),
        tone: Tone::Failed,
        text,
        detail: None,
        code: None,
    }
}

fn sentence(text: String) -> Block {
    Block::Notice {
        title: String::new(),
        tone: Tone::Empty,
        text,
        detail: None,
        code: None,
    }
}

fn rows(title: String, cards: Vec<Card>) -> Block {
    Block::Cards {
        title,
        style: CardStyle::Row,
        cards,
    }
}

/// The search over films and series, holding `q`.
fn search(tx: &Texts, q: &str) -> Block {
    let mut field = Field::new("q", tx.t("requests.search"), FieldKind::Text);
    field.value = q.to_owned();
    Block::Form {
        title: String::new(),
        note: None,
        command: Command::Open {
            target: Box::new(Target::MediaAsk { q: None }),
        },
        fields: vec![field],
        submit: tx.t("requests.search_submit"),
        error: None,
    }
}

/// The three groups of the requests, in the order they are drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Underway,
    Attention,
    Arrived,
}

fn group_of(state: Progress) -> Group {
    match state {
        Progress::Asked | Progress::Approved | Progress::Searching | Progress::Downloading => {
            Group::Underway
        }
        Progress::Stuck | Progress::Declined | Progress::Failed => Group::Attention,
        Progress::Partial | Progress::Available => Group::Arrived,
    }
}

/// The key of a state's words under `requests.state.`.
fn state_key(state: Progress) -> &'static str {
    match state {
        Progress::Asked => "requests.state.asked",
        Progress::Approved => "requests.state.approved",
        Progress::Searching => "requests.state.searching",
        Progress::Downloading => "requests.state.downloading",
        Progress::Stuck => "requests.state.stuck",
        Progress::Partial => "requests.state.partial",
        Progress::Available => "requests.state.available",
        Progress::Declined => "requests.state.declined",
        Progress::Failed => "requests.state.failed",
    }
}

/// What follows from a request that is not moving: the key of its sentence.
pub(crate) fn next_key(state: Progress, reason: Option<Reason>) -> &'static str {
    reason_keys(state, reason).1
}

/// Why a request is not moving, and what follows from it.
fn reason_keys(state: Progress, reason: Option<Reason>) -> (&'static str, &'static str) {
    match reason {
        Some(Reason::Stalled) => ("requests.reason.stalled", "requests.next.stalled"),
        Some(Reason::NoRelease) => ("requests.reason.no_release", "requests.next.no_release"),
        Some(Reason::ImportBlocked) => (
            "requests.reason.import_blocked",
            "requests.next.import_blocked",
        ),
        Some(Reason::ClientError) => ("requests.reason.client_error", "requests.next.client_error"),
        Some(Reason::Declined) => ("requests.reason.declined", "requests.next.declined"),
        Some(Reason::ManagerUnreachable) => (
            "requests.reason.manager_unreachable",
            "requests.next.manager_unreachable",
        ),
        None if state == Progress::Declined => {
            ("requests.reason.declined", "requests.next.declined")
        }
        None => ("requests.reason.failed", "requests.next.failed"),
    }
}

/// A state in words, with how much of the download is here when known.
pub(super) fn state_words(tx: &Texts, item: &Followed) -> String {
    match (item.state, item.percent) {
        (Progress::Downloading, Some(percent)) => tx
            .t("requests.state.downloading_percent")
            .replace("{percent}", &percent.to_string()),
        (state, _) => tx.t(state_key(state)),
    }
}

/// How long the download still takes: `21 min left`.
fn left(tx: &Texts, item: &Followed) -> Option<String> {
    let minutes = item.eta_secs.filter(|seconds| *seconds > 0)?.div_ceil(60);
    Some(if minutes < 60 {
        tx.count("titles.left_minutes", minutes)
    } else {
        tx.t("titles.left")
            .replace("{time}", &duration(minutes * 60))
    })
}

/// One request. The manager's own sentence is for who operates the lab.
fn request(tx: &Texts, item: &Followed, operator: bool) -> Card {
    let mut card = Card {
        title: item.title.clone(),
        image: item.picture.clone(),
        ..Card::default()
    };
    let asked_by = item
        .asked_by
        .as_deref()
        .map(|name| tx.t("requests.by").replace("{name}", name));
    match group_of(item.state) {
        Group::Underway => {
            card.subtitle = Some(state_words(tx, item));
            let time = left(tx, item);
            match item.percent {
                Some(percent) => {
                    card.meters = vec![Meter {
                        label: time.unwrap_or_default(),
                        percent: Some(f64::from(percent)),
                    }];
                }
                None => card.lines.extend(time),
            }
            if item.reason.is_some() {
                let (why, next) = reason_keys(item.state, item.reason);
                card.lines.extend([tx.t(why), tx.t(next)]);
            }
            card.footer = asked_by;
        }
        Group::Attention => {
            let (why, next) = reason_keys(item.state, item.reason);
            card.status = Some(Status {
                health: Health::Degraded,
                label: tx.t(why),
            });
            let detail = item.detail.clone().filter(|_| operator);
            card.lines = vec![detail.unwrap_or_else(|| tx.t(next))];
        }
        Group::Arrived => {
            card.target = item.open.as_ref().map(|open| Target::MediaTitle {
                source: open.source.clone(),
                item: open.item.clone(),
            });
            // A part that arrived says so whether it opens or not.
            let label = if item.state == Progress::Available && item.open.is_none() {
                tx.t("requests.in_house")
            } else {
                tx.t(state_key(item.state))
            };
            card.status = Some(Status {
                health: Health::Up,
                label,
            });
        }
    }
    card
}

/// What was asked for, in three groups, under the search. `managed` says
/// whether the reader has a request manager to follow, and `name` what a
/// source that did not answer is called.
#[must_use]
pub fn followed(
    tx: &Texts,
    following: &Following,
    managed: bool,
    name: &dyn Fn(&str) -> String,
) -> Screen {
    let operator = tx.caller.is_some_and(|who| who.role.may_act());
    let mut blocks = vec![search(tx, "")];
    let mut silent: Vec<&str> = following
        .errors
        .iter()
        .map(|error| error.source.as_str())
        .collect();
    silent.dedup();
    for source in silent {
        blocks.push(quiet(
            tx.t("requests.silent").replace("{source}", &name(source)),
        ));
    }
    for (group, key) in [
        (Group::Underway, "requests.group.underway"),
        (Group::Attention, "requests.group.attention"),
        (Group::Arrived, "requests.group.arrived"),
    ] {
        let cards: Vec<Card> = following
            .items
            .iter()
            .filter(|item| group_of(item.state) == group)
            .map(|item| request(tx, item, operator))
            .collect();
        if !cards.is_empty() {
            blocks.push(rows(tx.t(key), cards));
        }
    }
    // A manager that did not answer may hold requests: nothing is claimed.
    let unread = following
        .errors
        .iter()
        .any(|error| error.error == crate::media_follow::UNREAD_REQUESTS);
    if !managed && operator {
        blocks.push(tx.not_configured(tx.t("media.requests"), tx.hint_for(Capability::Requests)));
    } else if following.items.is_empty() && !unread {
        blocks.push(sentence(tx.t("requests.none")));
    }
    screen(tx.t("requests.title"), blocks)
}

/// The place of the requests for who may not read them.
#[must_use]
pub fn refused(tx: &Texts) -> Screen {
    screen(
        tx.t("requests.title"),
        vec![sentence(tx.t("requests.refused"))],
    )
}

/// What a search found.
pub enum Found<'a> {
    /// Nothing was typed yet.
    Nothing,
    /// The text is not one a title can be searched by.
    Invalid,
    /// What the sources answered.
    Answer(&'a Everywhere),
}

/// The place of the one search: what the house has first, then what can be
/// asked for. `asks` says whether the reader may ask one request manager.
#[must_use]
pub fn ask(tx: &Texts, q: &str, found: &Found<'_>, asks: &dyn Fn(&str) -> bool) -> Screen {
    let mut blocks = vec![search(tx, q)];
    let title = tx.t("requests.search_submit");
    let answer = match found {
        Found::Nothing => return screen(title, blocks),
        Found::Invalid => {
            blocks.push(sentence(tx.t("requests.invalid_search")));
            return screen(title, blocks);
        }
        Found::Answer(answer) => answer,
    };
    for held in answer.house.iter().filter(|held| held.error.is_some()) {
        blocks.push(quiet(
            tx.t("requests.silent").replace("{source}", &held.name),
        ));
    }
    let several = answer.house.iter().filter(|h| !h.items.is_empty()).count() > 1;
    let house: Vec<Card> = answer
        .house
        .iter()
        .flat_map(|held| held.items.iter().map(move |item| (held, item)))
        .map(|(held, item)| {
            let kind = match item.kind {
                TitleKind::Series => tx.t("media.kind_tv"),
                _ => tx.t("media.kind_movie"),
            };
            let mut about = kind_and_year(kind, &item.year.map(|y| y.to_string()));
            if several {
                about = format!("{about} · {}", held.name);
            }
            let poster = item.pictures.contains(&PictureKind::Poster);
            Card {
                title: item.title.clone(),
                subtitle: Some(about),
                status: Some(Status {
                    health: Health::Up,
                    label: tx.t("requests.state.available"),
                }),
                target: Some(Target::MediaTitle {
                    source: held.source.clone(),
                    item: item.id.clone(),
                }),
                image: poster
                    .then(|| picture_path(&held.source, &item.id, PictureKind::Poster, POSTER))
                    .flatten(),
                ..Card::default()
            }
        })
        .collect();
    let house_is_empty = house.is_empty();
    if !house_is_empty {
        blocks.push(rows(tx.t("requests.house"), house));
    }

    let sources = &answer.ask.sources;
    if sources.iter().any(|source| source.error.is_some()) {
        blocks.push(quiet(tx.t("requests.search_silent")));
    }
    // One sentence in place of the buttons, when there would have been some.
    let closed = sources.iter().any(|source| {
        !asks(&source.id)
            && source
                .items
                .iter()
                .any(|item| item.state == Availability::Missing)
    });
    if closed {
        blocks.push(sentence(tx.t("requests.not_open")));
    }
    let several = sources.iter().filter(|s| !s.items.is_empty()).count() > 1;
    for source in sources.iter().filter(|source| !source.items.is_empty()) {
        let may = asks(&source.id);
        blocks.push(Block::Table {
            title: if several {
                format!("{} · {}", tx.t("requests.to_ask"), source.name)
            } else {
                tx.t("requests.to_ask")
            },
            note: None,
            // Read as a list of titles: the columns have no names.
            columns: std::iter::repeat_n(Column::text(String::new()), 4).collect(),
            rows: source
                .items
                .iter()
                .map(|found| wanted(tx, &source.id, found, may))
                .collect(),
        });
    }

    let nothing = house_is_empty
        && sources.iter().all(|source| source.items.is_empty())
        && sources.iter().all(|source| source.error.is_none())
        && answer.house.iter().all(|held| held.error.is_none());
    if nothing {
        blocks.push(sentence(tx.t("requests.nothing_found")));
    }
    screen(title, blocks)
}

/// `Series, 2026`; the kind alone when the year is not known.
fn kind_and_year(kind: String, year: &Option<String>) -> String {
    match year.as_deref().filter(|year| !year.is_empty()) {
        Some(year) => format!("{kind}, {year}"),
        None => kind,
    }
}

/// A summary cut at a word to at most [`SUMMARY`] characters.
fn short(summary: &str) -> String {
    if summary.chars().count() <= SUMMARY {
        return summary.to_owned();
    }
    let cut: String = summary.chars().take(SUMMARY).collect();
    let whole = cut
        .rsplit_once(' ')
        .map_or(cut.as_str(), |(whole, _)| whole);
    format!("{}…", whole.trim_end_matches([',', ';', ':', '.']))
}

/// One title of a request manager: what it is and what can be done with it.
fn wanted(tx: &Texts, source: &str, found: &Match, may: bool) -> Vec<Cell> {
    let kind = match found.kind {
        Kind::Movie => tx.t("media.kind_movie"),
        Kind::Tv => tx.t("media.kind_tv"),
    };
    let state = match found.state {
        Availability::Missing if may => Cell::Command {
            label: tx.t("requests.ask"),
            command: ask_command(tx, source, found),
        },
        Availability::Missing => Cell::Empty,
        Availability::Requested => Cell::Open {
            text: tx.t("requests.already"),
            target: Target::MediaRequests,
        },
        Availability::Partial | Availability::Available => {
            let label = |key| tx.t(key);
            match (&found.open, found.state) {
                (Some(open), state) => Cell::Open {
                    text: label(if state == Availability::Partial {
                        "requests.state.partial"
                    } else {
                        "requests.state.available"
                    }),
                    target: Target::MediaTitle {
                        source: open.source.clone(),
                        item: open.item.clone(),
                    },
                },
                (None, Availability::Partial) => Cell::text(label("requests.state.partial")),
                (None, _) => Cell::text(label("requests.in_house")),
            }
        }
    };
    vec![
        Cell::text(found.title.as_str()),
        Cell::Tags {
            tags: vec![kind_and_year(kind, &Some(found.year.clone()))],
        },
        Cell::text(short(&found.summary)),
        state,
    ]
}

/// The button's call, asked first with its consequence.
fn ask_command(tx: &Texts, source: &str, found: &Match) -> Command {
    let series = found.kind == Kind::Tv;
    let mut arguments = json!({
        "source": source,
        "kind": found.kind,
        "id": found.id,
        "confirm": true,
    });
    if series {
        arguments["all_seasons"] = true.into();
    }
    let question = if found.year.is_empty() {
        tx.t("requests.ask_question_no_year")
    } else {
        tx.t("requests.ask_question").replace("{year}", &found.year)
    };
    let question = [
        Some(question.replace("{title}", &found.title)),
        series.then(|| tx.t("requests.ask_series")),
        Some(tx.t("requests.ask_follow")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ");
    Command::call("media_request", arguments)
        .confirmed(question)
        .then(Target::MediaRequests)
}

/// The rows at the end of films and series that lead to the search and, where
/// there is a request manager, to the requests, saying how many are on their
/// way.
#[must_use]
pub fn home_row(tx: &Texts, following: Option<&Following>) -> Block {
    let mut cards = vec![Card {
        title: tx.t("requests.search"),
        target: Some(Target::MediaAsk { q: None }),
        ..Card::default()
    }];
    if let Some(following) = following {
        let waiting = following
            .items
            .iter()
            .filter(|item| group_of(item.state) == Group::Underway)
            .count() as u64;
        cards.push(Card {
            title: tx.t(if waiting > 0 {
                "requests.on_their_way"
            } else {
                "requests.title"
            }),
            subtitle: (waiting > 0).then(|| tx.count("requests.waiting", waiting)),
            target: Some(Target::MediaRequests),
            ..Card::default()
        });
    }
    rows(String::new(), cards)
}

#[cfg(test)]
mod tests;
