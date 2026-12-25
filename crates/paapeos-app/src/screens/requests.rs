//! What was asked of the request managers, followed to where each request is
//! now, and one search over what the house has and what can be asked for
//! (ADR 64). Everything is what a source reported. Asking is the action
//! `media_request`, on a button only for whom that action lets ask, and
//! always behind its question.

use super::{duration, Texts};
use paapeos_core::media_catalog::{picture_path, PictureKind, TitleKind};
use paapeos_core::media_requests::{
    Askable, Availability, Everywhere, Followed, Following, Kind, Match, Progress, Reason, Season,
    SubtitleState, Wanted, WantedTitle, WithSubtitle, SEASONS_MAX,
};
use paapeos_core::model::{time, Health, Module};
use paapeos_core::presentation::format::day;
use paapeos_core::presentation::ui::{
    Block, Card, CardCommand, CardStyle, Cell, Choice, Column, Command, Field, FieldKind, Meter,
    Screen, Status, Target, Tone,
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

/// The day a title comes out, or the next episode of a series does, while it
/// is still to come: what the manager says, never a promise.
fn coming(tx: &Texts, kind: Kind, date: Option<&str>, today: &str) -> Option<String> {
    let date = day(tx.lang, date.filter(|date| *date >= today)?)?;
    let key = match kind {
        Kind::Movie => "requests.release",
        Kind::Tv => "requests.next_episode",
    };
    Some(tx.t(key).replace("{date}", &date))
}

/// Today, as the managers write a day.
fn today() -> String {
    time::rfc3339(time::now_unix()).chars().take(10).collect()
}

/// `Season 2`, `Seasons 2, 3 and 5` as far as commas go.
fn seasons_words(tx: &Texts, seasons: &[u32]) -> Option<String> {
    let numbers: Vec<String> = seasons.iter().map(u32::to_string).collect();
    let key = match seasons {
        [] => return None,
        [_] => "requests.season",
        _ => "requests.seasons",
    };
    Some(tx.t(key).replace("{numbers}", &numbers.join(", ")))
}

/// A language in the reader's words, or as its manager calls it.
fn language(tx: &Texts, code: &str, name: Option<&str>) -> String {
    let known = tx.known("media.language", code);
    if known != code {
        return known;
    }
    name.filter(|name| !name.is_empty())
        .map_or_else(|| code.to_uppercase(), str::to_owned)
}

/// How the subtitle asked for with a title goes.
fn subtitle_words(tx: &Texts, subtitle: &WithSubtitle) -> String {
    let key = match subtitle.state {
        SubtitleState::Waiting => "requests.subtitle.waiting",
        SubtitleState::Searching => "requests.subtitle.searching",
        SubtitleState::Found => "requests.subtitle.found",
        SubtitleState::NotFound => "requests.subtitle.not_found",
        SubtitleState::Failed => "requests.subtitle.failed",
    };
    tx.t(key)
        .replace("{language}", &language(tx, &subtitle.code, None))
}

/// The button that takes a request back, behind its question.
fn cancel(tx: &Texts, item: &Followed) -> Option<CardCommand> {
    let arguments = json!({ "request": item.id, "confirm": true });
    item.can_cancel.then(|| CardCommand {
        label: tx.t("requests.cancel"),
        command: Command::call("media_request_cancel", arguments).confirmed(
            tx.t("requests.cancel_question")
                .replace("{title}", &item.title),
        ),
    })
}

/// One request. The manager's own sentence is for who operates the lab.
fn request(tx: &Texts, item: &Followed, operator: bool, today: &str) -> Card {
    let mut card = Card {
        title: item.title.clone(),
        image: item.picture.clone(),
        command: cancel(tx, item),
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
                        ..Meter::default()
                    }];
                }
                None => card.lines.extend(time),
            }
            if item.reason.is_some() {
                let (why, next) = reason_keys(item.state, item.reason);
                card.lines.extend([tx.t(why), tx.t(next)]);
            }
            card.lines
                .extend(coming(tx, item.kind, item.date.as_deref(), today));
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
    if group_of(item.state) != Group::Attention {
        let subtitle = item.subtitle.as_ref();
        card.lines
            .extend(subtitle.map(|subtitle| subtitle_words(tx, subtitle)));
    }
    card.lines.extend(seasons_words(tx, &item.seasons));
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
    let today = today();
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
            .map(|item| request(tx, item, operator, &today))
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
/// asked for. `asks` says whether the reader may ask one request manager, and
/// `subtitles` whether a subtitle can be asked for with a title.
#[must_use]
pub fn ask(
    tx: &Texts,
    q: &str,
    found: &Found<'_>,
    asks: &dyn Fn(&str) -> bool,
    subtitles: bool,
) -> Screen {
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
                .map(|found| {
                    // With something to choose, the button leads to its page.
                    let chooses =
                        may && source.tells_titles && (found.kind == Kind::Tv || subtitles);
                    let place = chooses.then(|| {
                        let item = Wanted {
                            kind: found.kind,
                            id: found.id,
                        };
                        Target::MediaWanted {
                            source: source.id.clone(),
                            item: item.to_string(),
                        }
                    });
                    wanted(tx, &source.id, found, may, place)
                })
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
/// `place` is where the reader chooses what to ask for of it.
fn wanted(tx: &Texts, source: &str, found: &Match, may: bool, place: Option<Target>) -> Vec<Cell> {
    let kind = match found.kind {
        Kind::Movie => tx.t("media.kind_movie"),
        Kind::Tv => tx.t("media.kind_tv"),
    };
    let open = |key: &str, target| Cell::Open {
        text: tx.t(key),
        target,
    };
    let series = found.kind == Kind::Tv;
    let state = match (found.state, place) {
        (Availability::Missing, Some(place)) => open("requests.ask", place),
        // Other seasons of it may be missing.
        (Availability::Requested, Some(place)) if series => open("requests.already", place),
        (Availability::Partial, Some(place)) if series => open("requests.other_seasons", place),
        (state, _) => match state {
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
        },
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

/// A season to choose: its number, how many episodes and the day of the first.
fn season_words(tx: &Texts, season: &Season) -> String {
    let mut words = vec![tx
        .t("requests.season")
        .replace("{numbers}", &season.number.to_string())];
    words.extend(
        season
            .episodes
            .map(|count| tx.count("requests.episodes", count.into())),
    );
    words.extend(season.date.as_deref().and_then(|date| day(tx.lang, date)));
    words.join(" · ")
}

/// The numbers of the seasons of `title` in one of `states`.
fn seasons_in(title: &WantedTitle, states: &[Availability]) -> Vec<u32> {
    title
        .seasons
        .iter()
        .filter(|season| states.contains(&season.state))
        .map(|season| season.number)
        .collect()
}

/// What `title` is, with what the house has of it and what was asked for.
fn about(tx: &Texts, title: &WantedTitle) -> Card {
    let kind = match title.kind {
        Kind::Movie => tx.t("media.kind_movie"),
        Kind::Tv => tx.t("media.kind_tv"),
    };
    let mut lines: Vec<String> = Some(short(&title.summary))
        .filter(|summary| !summary.is_empty())
        .into_iter()
        .collect();
    lines.extend(coming(tx, title.kind, title.date.as_deref(), &today()));
    for (states, key) in [
        (&[Availability::Available][..], "requests.house_has"),
        (&[Availability::Partial][..], "requests.house_has_part"),
        (&[Availability::Requested][..], "requests.already_seasons"),
    ] {
        if let Some(seasons) = seasons_words(tx, &seasons_in(title, states)) {
            lines.push(tx.t(key).replace("{seasons}", &seasons));
        }
    }
    Card {
        title: title.title.clone(),
        subtitle: Some(kind_and_year(kind, &Some(title.year.clone()))),
        lines,
        image: title.picture.clone(),
        ..Card::default()
    }
}

/// The place of one title that may be asked for: what it is, then the seasons
/// that are missing and the language of a subtitle to choose, and the button
/// that asks.
#[must_use]
pub fn choose(tx: &Texts, source: &str, found: &Askable) -> Screen {
    let title = &found.title;
    let mut blocks = vec![rows(String::new(), vec![about(tx, title)])];
    let missing: Vec<&Season> = title
        .seasons
        .iter()
        .filter(|season| season.state == Availability::Missing)
        .collect();
    let some = if title.seasons.is_empty() {
        title.state == Availability::Missing
    } else {
        !missing.is_empty()
    };
    if !some {
        blocks.push(sentence(tx.t("requests.nothing_missing")));
        blocks.push(rows(
            String::new(),
            vec![Card {
                title: tx.t("requests.title"),
                target: Some(Target::MediaRequests),
                ..Card::default()
            }],
        ));
        return screen(tx.t("requests.ask"), blocks);
    }
    if !found.can_request {
        blocks.push(sentence(tx.t("requests.not_open")));
        return screen(tx.t("requests.ask"), blocks);
    }
    let mut arguments = json!({
        "source": source,
        "kind": title.kind,
        "id": title.id,
        "confirm": true,
    });
    let mut fields = Vec::new();
    if (1..=SEASONS_MAX).contains(&missing.len()) {
        let options: Vec<Choice> = missing
            .iter()
            .map(|season| Choice::new(season.number.to_string(), season_words(tx, season)))
            .collect();
        let every: Vec<&str> = options.iter().map(|one| one.value.as_str()).collect();
        let every = every.join(",");
        let label = tx.t("requests.choose_seasons");
        let mut field = Field::new("seasons", label, FieldKind::Many { options });
        field.value = every;
        fields.push(field);
    } else if title.kind == Kind::Tv {
        arguments["all_seasons"] = true.into();
    }
    if !found.subtitles.is_empty() {
        let mut options = vec![Choice::new("", tx.t("requests.no_subtitle"))];
        options.extend(found.subtitles.iter().map(|spoken| {
            Choice::new(
                spoken.code.as_str(),
                language(tx, &spoken.code, Some(&spoken.name)),
            )
        }));
        let label = tx.t("requests.choose_subtitle");
        let mut field = Field::new("subtitle", label, FieldKind::Choice { options });
        field.hint = Some(tx.t("requests.subtitle_hint"));
        fields.push(field);
    }
    blocks.push(Block::Form {
        title: if title.year.is_empty() {
            tx.t("requests.ask_question_no_year")
        } else {
            tx.t("requests.ask_question").replace("{year}", &title.year)
        }
        .replace("{title}", &title.title),
        note: Some(tx.t("requests.ask_follow")),
        command: Command::call("media_request", arguments).then(Target::MediaRequests),
        fields,
        submit: tx.t("requests.ask"),
        error: None,
    });
    screen(tx.t("requests.ask"), blocks)
}

/// The place of a title that cannot be read, saying `why`.
#[must_use]
pub fn unread(tx: &Texts, why: &str) -> Screen {
    screen(tx.t("requests.ask"), vec![sentence(tx.t(why))])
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
