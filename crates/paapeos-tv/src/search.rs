//! The search: what the house has, opened at once, and under it what can be
//! asked for, from `GET /api/v1/media/search`. The drawing half is
//! `web/requests.rs`.

use crate::catalog::Title;
use crate::draw::Band;
use crate::follow::{wanted, Open};
use crate::games::Found as Games;
use crate::page::{Item, Leads, Part, Row, Shape, Standing};
use crate::words::Tr;
use serde::Deserialize;

/// The answer of `GET /api/v1/media/search`.
#[derive(Debug, Default, Deserialize)]
pub struct Everywhere {
    /// What each catalogue of the house has: none from an older server.
    #[serde(default)]
    pub house: Vec<Group>,
    /// What can be asked for.
    pub ask: Asking,
}

/// What one catalogue of the house found.
#[derive(Debug, Default, Deserialize)]
pub struct Group {
    /// Its identifier.
    pub source: String,
    /// Its name.
    pub name: String,
    /// The films and series.
    #[serde(default)]
    pub items: Vec<Title>,
    /// Why it did not answer.
    #[serde(default)]
    pub error: Option<String>,
}

/// The answer of `GET /api/v1/media/requests/search`, which is all an older
/// server has.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Asking {
    /// Whether this account may ask.
    pub can_request: bool,
    /// What each request manager found.
    pub sources: Vec<Source>,
}

/// What one request manager found.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Source {
    /// Its identifier.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Why it did not answer.
    #[serde(default)]
    pub error: Option<String>,
    /// The titles.
    #[serde(default)]
    pub items: Vec<Found>,
    /// Whether the server reads one title of it before asking
    /// ([`crate::asking`]).
    #[serde(default)]
    pub tells_titles: bool,
}

/// One title that may be asked for.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Found {
    /// The request manager's identifier of it.
    pub id: u64,
    /// `movie` or `tv`.
    pub kind: String,
    /// Name to show.
    pub title: String,
    /// Release year, empty if unknown.
    #[serde(default)]
    pub year: String,
    /// What it is about.
    #[serde(default)]
    pub summary: String,
    /// `available`, `requested`, `partial`, `missing` or `unknown`.
    pub state: String,
    /// Where the server serves its poster.
    #[serde(default)]
    pub picture: Option<String>,
    /// What opens it, when it is in the house and the server knows.
    #[serde(default)]
    pub open: Option<Open>,
}

/// The routes of a search, the newest first: the next is asked when a server
/// does not have one ([`falls_back`]).
#[must_use]
pub fn routes(server: &str, encoded: &str) -> [String; 2] {
    ["media/search", "media/requests/search"]
        .map(|route| format!("{server}/api/v1/{route}?q={encoded}"))
}

/// Whether an answer of `status` says the server does not have the route.
#[must_use]
pub fn falls_back(status: u16) -> bool {
    status == 404
}

/// What is said of a request the server did not take. A session that ended
/// (401) says nothing: the sign-in place opens.
#[must_use]
pub fn refusal(status: Option<u16>, tr: Tr) -> &'static str {
    match status {
        Some(403) => tr.you_may_not_ask,
        Some(429) => tr.wait_and_ask_again,
        _ => tr.it_is_not_known_whether_the,
    }
}

/// Whether what a person asks for may be sent to the house at `server`: over
/// a secure connection, or to this very device.
#[must_use]
pub fn may_ask(server: &str) -> bool {
    let host = |rest: &str| rest.split(['/', ':']).next().unwrap_or_default().to_owned();
    server.starts_with("https://")
        || server
            .strip_prefix("http://")
            .is_some_and(|rest| matches!(host(rest).as_str(), "127.0.0.1" | "localhost"))
}

/// What a house where nothing can be searched answers.
#[must_use]
pub fn no_asking(tr: Tr) -> Band {
    message(String::new(), tr.titles_cannot_be_asked_for_in, false)
}

fn message(title: String, text: &str, wrong: bool) -> Band {
    Band::Message {
        title,
        text: text.to_owned(),
        detail: None,
        wrong,
    }
}

fn row(title: &str, note: Option<String>, shape: Shape, items: Vec<Item>) -> Band {
    Band::Part(Part::Row(Row {
        title: title.to_owned(),
        note,
        shape,
        items,
    }))
}

/// How many titles to ask for are shown: a television is not a list to read.
const ASKED: usize = 6;

/// One title to ask for, or on its way, as a card. One already in the house
/// opens there when the server says what opens it.
fn card(from: &Source, entry: &Found, can_request: bool, tr: Tr) -> Item {
    let source = from.id.as_str();
    let tells = from.tells_titles;
    let known = matches!(&*entry.kind, "movie" | "tv");
    // Other seasons of a series the house has a part of, or asked for.
    let more = can_request
        && tells
        && entry.kind == "tv"
        && matches!(entry.state.as_str(), "partial" | "requested");
    let can = more || can_request && entry.state == "missing" && known;
    let status = match entry.state.as_str() {
        "available" => tr.in_the_house,
        "requested" => tr.on_its_way,
        "partial" => tr.partly_in_the_house,
        "missing" if can => tr.can_be_asked_for,
        "missing" => tr.permission_required,
        _ => tr.unavailable,
    };
    let kind = if entry.kind == "tv" {
        tr.series
    } else {
        tr.film
    };
    let here = matches!(entry.state.as_str(), "available" | "partial");
    let open = entry.open.as_ref().filter(|_| here && !more);
    let mut lines: Vec<String> = Some(entry.summary.clone())
        .filter(|summary| !summary.is_empty())
        .into_iter()
        .collect();
    if here && entry.open.is_none() {
        lines.push(tr.it_is_in_the_house_find.to_owned());
    }
    let meta: Vec<&str> = [kind, &entry.year, status]
        .into_iter()
        .filter(|word| !word.is_empty())
        .collect();
    let then = can.then(|| {
        if entry.kind == "tv" && !tells {
            tr.every_season_is_asked
        } else {
            tr.follow_it_in_requests
        }
    });
    Item {
        title: entry.title.clone(),
        eyebrow: Some(entry.year.clone()).filter(|year| !year.is_empty()),
        subtitle: Some(format!("{kind} · {status}")),
        lines,
        leads: if let Some(open) = open {
            open.page(&entry.title)
        } else if can {
            Leads::Request {
                source: source.to_owned(),
                id: entry.id,
                kind: entry.kind.clone(),
                tells,
            }
        } else {
            Leads::Nowhere
        },
        picture: wanted(source, entry.picture.as_deref(), "poster", 320),
        standing: Some(Box::new(Standing {
            meta: meta.join(" · "),
            button: match open {
                Some(_) => Some(tr.open.to_owned()),
                None if more => Some(tr.other_seasons.to_owned()),
                None => can.then(|| tr.request.to_owned()),
            },
            time: then.map(str::to_owned),
            ..Standing::default()
        })),
        ..Item::default()
    }
}

/// What a search found: what the house has in one row of posters, then the
/// `games` of its libraries when it has any, a card for each title to ask
/// for, and the sources that did not answer.
#[must_use]
pub fn answers(found: &Everywhere, games: Option<Games>, tr: Tr) -> Vec<Band> {
    let mut bands = Vec::new();
    let mut failures = Vec::new();
    let failed = |name: &str| message(name.to_owned(), tr.it_is_not_answering_now, true);
    let no_library = games.is_none();
    let games = games.unwrap_or_default();
    let mut posters = Vec::new();
    for group in &found.house {
        if group.error.is_some() {
            failures.push(failed(&group.name));
            continue;
        }
        posters.extend(
            group
                .items
                .iter()
                .map(|title| title.cover(&group.source, tr)),
        );
    }
    if !posters.is_empty() {
        bands.push(row(tr.in_the_house, None, Shape::Cover, posters));
    }
    if !games.titles.is_empty() {
        bands.push(row(tr.games, None, Shape::Game, games.titles));
    }
    failures.extend(games.silent.iter().map(|name| failed(name)));
    let mut cards = Vec::new();
    for source in &found.ask.sources {
        if source.error.is_some() {
            failures.push(failed(&source.name));
            continue;
        }
        cards.extend(
            source
                .items
                .iter()
                .map(|entry| card(source, entry, found.ask.can_request, tr)),
        );
    }
    // Said once, over the first of them.
    let barred = !found.ask.can_request
        && found
            .ask
            .sources
            .iter()
            .flat_map(|source| &source.items)
            .any(|entry| entry.state == "missing");
    let mut heading = tr.to_ask_for;
    let mut note = barred.then(|| tr.you_cannot_ask_here.to_owned());
    for item in cards.into_iter().take(ASKED) {
        bands.push(row(heading, note.take(), Shape::Best, vec![item]));
        heading = "";
    }
    if bands.is_empty() && failures.is_empty() {
        if no_library && found.house.is_empty() && found.ask.sources.is_empty() {
            return vec![no_asking(tr)];
        }
        let title = tr.nothing_with_that_name.to_owned();
        bands.push(message(title, tr.check_the_name, false));
    }
    bands.extend(failures);
    bands
}

/// Where each band of the answers starts, in rem from the top of the place:
/// they stand beside the letters, one under another.
#[must_use]
pub fn tops(answers: &[Band]) -> Vec<f32> {
    let mut next = 2.0;
    answers
        .iter()
        .map(|band| {
            let top = next;
            next += match band {
                Band::Part(Part::Row(row)) if row.shape == Shape::Cover => 34.0,
                Band::Part(Part::Row(row)) if row.shape == Shape::Game => 26.0,
                Band::Part(Part::Row(row)) if !row.title.is_empty() => {
                    11.2 + if row.note.is_some() { 2.0 } else { 0.0 }
                }
                _ => 8.4,
            };
            top
        })
        .collect()
}

/// The letters of the search, six to a row.
const LETTERS: [&str; 6] = ["abcdef", "ghijkl", "mnopqr", "stuvwx", "yz0123", "456789"];

/// The longest a search gets, in characters.
const LONGEST: usize = 100;

/// The field of the search, the letters under it, and the key that searches.
/// What was written is in the field itself, which the drawing half makes.
#[must_use]
pub fn keyboard(tr: Tr) -> Vec<Band> {
    let key = |title: &str, leads| Item {
        title: title.to_owned(),
        leads,
        ..Item::default()
    };
    let field = key("", Leads::Search);
    let mut bands = vec![row("", None, Shape::Field, vec![field])];
    for letters in LETTERS {
        let keys = letters
            .chars()
            .map(|letter| key(&letter.to_string(), Leads::Type(letter)))
            .collect();
        bands.push(row("", None, Shape::Letters, keys));
    }
    let words = vec![
        key(tr.space, Leads::Type(' ')),
        key(tr.delete, Leads::Erase),
        key(tr.clear, Leads::Clear),
    ];
    bands.push(row("", None, Shape::Words, words));
    let see = key(tr.see_the_results, Leads::Results);
    bands.push(row("", None, Shape::Words, vec![see]));
    bands
}

/// What the search holds after a key of its own; `None` for anything else.
#[must_use]
pub fn typed(query: &str, key: &Leads) -> Option<String> {
    let mut query = query.to_owned();
    match key {
        Leads::Type(' ') if query.is_empty() || query.ends_with(' ') => {}
        Leads::Type(letter) => {
            if query.chars().count() < LONGEST {
                query.push(*letter);
            }
        }
        Leads::Erase => {
            query.pop();
        }
        Leads::Clear => query.clear(),
        _ => return None,
    }
    Some(query)
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::i18n::Lang;
    use serde_json::{json, Value};

    #[allow(non_upper_case_globals)]
    const en: Tr = crate::words::words(Lang::En);

    fn found(house: Value, can_request: bool, sources: Value) -> Vec<Band> {
        let answer = serde_json::from_value(json!({"house": house,
            "ask": {"can_request": can_request, "sources": sources}}))
        .expect("the server's answer");
        answers(&answer, None, en)
    }

    fn entry(id: u64, kind: &str, state: &str, open: Value) -> Value {
        json!({"id": id, "kind": kind, "title": format!("T{id}"), "year": "2024",
               "summary": "About it.", "state": state, "open": open})
    }

    fn asks(items: Vec<Value>) -> Value {
        json!([{"id": "asks", "name": "Requests", "error": null, "items": items}])
    }

    fn films(items: Value) -> Value {
        json!([{"source": "films", "name": "Films", "items": items, "error": null}])
    }

    fn heading(band: &Band) -> (&str, Option<&str>) {
        let Band::Part(Part::Row(row)) = band else {
            panic!("{band:?}");
        };
        (&row.title, row.note.as_deref())
    }

    fn card_of(band: &Band) -> &Item {
        &band.items()[0]
    }

    #[test]
    fn games_stand_between_what_is_here_and_what_to_ask_for() {
        let games = Some(Games {
            titles: vec![Item {
                title: "Orbit".into(),
                ..Item::default()
            }],
            silent: Vec::new(),
        });
        let answer = |house: Value| -> Everywhere {
            let missing = asks(vec![entry(7, "tv", "missing", Value::Null)]);
            serde_json::from_value(json!({"house": house,
                "ask": {"can_request": true, "sources": missing}}))
            .expect("the server's answer")
        };
        let series = films(json!([{"id": "1", "kind": "series", "title": "A Series"}]));
        let bands = answers(&answer(series), games.clone(), en);
        let headings: Vec<_> = bands.iter().map(|band| heading(band).0).collect();
        assert_eq!(headings, ["In the house", "Games", "To ask for"]);
        assert_eq!(tops(&bands), [2.0, 36.0, 62.0]);
        // Only games: nothing says that nothing has the name.
        assert_eq!(answers(&Everywhere::default(), games, en).len(), 1);
        // A library without the game, and one that did not answer.
        let nothing = Everywhere::default();
        let said = |games: Games| match &answers(&nothing, Some(games), en)[..] {
            [Band::Message { title, .. }] => title.clone(),
            other => panic!("one sentence: {other:?}"),
        };
        assert_eq!(said(Games::default()), en.nothing_with_that_name);
        let silent = vec!["Library".to_owned()];
        assert_eq!(
            said(Games {
                silent,
                ..Games::default()
            }),
            "Library"
        );
    }

    #[test]
    fn what_the_house_has_comes_first_and_opens_its_page() {
        let house = films(json!([
            {"id": "1", "kind": "series", "title": "A Series"},
            {"id": "2", "kind": "film", "title": "A Film", "year": 2024, "library": "lib"}]));
        let missing = entry(7, "tv", "missing", Value::Null);
        let bands = found(house, true, asks(vec![missing]));
        assert_eq!(bands.len(), 2);
        assert_eq!(heading(&bands[0]), ("In the house", None));
        assert!(matches!(
            &bands[0].items()[0].leads,
            Leads::Title { source, item, .. } if source == "films" && item == "1"
        ));
        assert!(matches!(bands[0].items()[1].leads, Leads::Media(_)));
        assert_eq!(heading(&bands[1]), ("To ask for", None));
        let card = card_of(&bands[1]);
        assert_eq!(
            card.leads,
            Leads::Request {
                source: "asks".into(),
                id: 7,
                kind: "tv".into(),
                tells: false,
            }
        );
        let standing = card.standing.as_ref().expect("a card");
        assert_eq!(standing.meta, "Series · 2024 · Can be asked for");
        assert_eq!(standing.button.as_deref(), Some("Request"));
        assert_eq!(
            standing.time.as_deref(),
            Some("The request includes every season. Follow it in Requests.")
        );
        assert_eq!(tops(&bands), [2.0, 36.0]);
    }

    #[test]
    fn a_title_to_ask_for_has_the_managers_poster() {
        let mut with = entry(7, "movie", "missing", Value::Null);
        with["picture"] =
            json!("/api/v1/media/requests/asks/picture/movie-7?kind=poster&width=320");
        let without = entry(8, "movie", "missing", Value::Null);
        let bands = found(json!([]), true, asks(vec![with, without]));
        let key = |band| {
            card_of(band)
                .picture
                .as_ref()
                .map(crate::page::PictureRef::key)
        };
        assert_eq!(key(&bands[0]).as_deref(), Some("asks|movie-7|poster|320"));
        assert_eq!(key(&bands[1]), None);
    }

    #[test]
    fn a_title_found_in_the_house_opens_there_when_the_server_says_what_opens_it() {
        let there = json!({"source": "films", "item": "123"});
        for state in ["available", "partial"] {
            let bands = found(
                json!([]),
                true,
                asks(vec![entry(1, "movie", state, there.clone())]),
            );
            let card = card_of(&bands[0]);
            assert_eq!(
                card.leads,
                Leads::Title {
                    source: "films".into(),
                    item: "123".into(),
                    title: "T1".into()
                }
            );
            let button = card.standing.as_ref().expect("a card").button.as_deref();
            assert_eq!(button, Some("Open"));
            // Without what opens it, where to look.
            let bands = found(
                json!([]),
                true,
                asks(vec![entry(1, "movie", state, Value::Null)]),
            );
            let card = card_of(&bands[0]);
            assert_eq!(card.leads, Leads::Nowhere);
            assert_eq!(card.lines[1], "It is in the house: find it in its library.");
        }
    }

    #[test]
    fn who_may_not_ask_is_told_once_and_offered_no_button() {
        let items = vec![
            entry(1, "movie", "missing", Value::Null),
            entry(2, "movie", "missing", Value::Null),
        ];
        let bands = found(json!([]), false, asks(items));
        assert_eq!(
            heading(&bands[0]),
            (
                "To ask for",
                Some("You cannot ask for titles here. Speak to whoever looks after the house.")
            )
        );
        assert_eq!(heading(&bands[1]), ("", None));
        assert_eq!(card_of(&bands[0]).leads, Leads::Nowhere);
        assert_eq!(tops(&bands), [2.0, 15.2]);
    }

    #[test]
    fn a_house_without_a_request_manager_shows_what_it_has_alone() {
        let house = films(json!([{"id": "1", "kind": "series", "title": "A Series"}]));
        let bands = found(house, false, json!([]));
        assert_eq!(bands.len(), 1);
        assert_eq!(heading(&bands[0]).0, "In the house");
    }

    #[test]
    fn what_did_not_answer_is_named_and_the_rest_stays() {
        let house = json!([{"source": "films", "name": "Films", "items": [],
                            "error": "search unavailable"}]);
        let other = json!([{"id": "o", "name": "Another", "error": "timed out", "items": []}]);
        let bands = found(house, true, other);
        let named: Vec<_> = bands
            .iter()
            .map(|band| match band {
                Band::Message { title, wrong, .. } => (title.as_str(), *wrong),
                _ => panic!("{band:?}"),
            })
            .collect();
        assert_eq!(named, [("Films", true), ("Another", true)]);
    }

    #[test]
    fn nothing_found_does_not_blame_the_spelling_when_nothing_was_searched() {
        assert_eq!(found(json!([]), false, json!([])), [no_asking(en)]);
        let bands = found(films(json!([])), true, asks(Vec::new()));
        let [Band::Message { title, .. }] = &bands[..] else {
            panic!("one sentence");
        };
        assert_eq!(title, "We found nothing with that name.");
    }

    #[test]
    fn an_older_server_is_asked_the_way_it_understands() {
        let [new, old] = routes("https://paapeos.example.org", "ab");
        assert_eq!(new, "https://paapeos.example.org/api/v1/media/search?q=ab");
        assert_eq!(
            old,
            "https://paapeos.example.org/api/v1/media/requests/search?q=ab"
        );
        assert!(falls_back(404));
        for status in [400, 401, 403, 429, 500] {
            assert!(!falls_back(status), "{status}");
        }
    }

    #[test]
    fn a_request_not_taken_says_why_where_it_is_known() {
        assert_eq!(
            refusal(Some(403), en),
            "You are not allowed to ask for titles here."
        );
        assert_eq!(refusal(Some(429), en), "Wait a moment and ask again.");
        for status in [Some(500), Some(502), None] {
            assert!(
                refusal(status, en).starts_with("It is not known"),
                "{status:?}"
            );
        }
    }

    #[test]
    fn a_request_goes_over_a_secure_connection_or_stays_on_this_device() {
        for server in [
            "https://paapeos.example.org",
            "http://127.0.0.1:8080",
            "http://localhost",
        ] {
            assert!(may_ask(server), "{server}");
        }
        for server in [
            "http://paapeos.example.org",
            "http://192.0.2.7:8080",
            "http://localhost.example.org",
            "http://127.0.0.1.example.org",
            "",
        ] {
            assert!(!may_ask(server), "{server}");
        }
    }

    #[test]
    fn the_letters_write_the_search_and_one_key_searches() {
        let bands = keyboard(en);
        assert_eq!(bands.len(), 9);
        assert_eq!(bands[0].items()[0].leads, Leads::Search);
        assert_eq!(bands[1].items()[0].leads, Leads::Type('a'));
        assert_eq!(bands[6].items()[5].leads, Leads::Type('9'));
        assert_eq!(bands[7].items().len(), 3);
        assert_eq!(bands[8].items()[0].leads, Leads::Results);
        assert_eq!(typed("ab", &Leads::Type('c')).as_deref(), Some("abc"));
        assert_eq!(typed("ab", &Leads::Type(' ')).as_deref(), Some("ab "));
        assert_eq!(typed("ab ", &Leads::Type(' ')).as_deref(), Some("ab "));
        assert_eq!(typed("ab", &Leads::Erase).as_deref(), Some("a"));
        assert_eq!(typed("ab", &Leads::Clear).as_deref(), Some(""));
        assert_eq!(typed("ab", &Leads::Results), None);
        let long = "a".repeat(100);
        assert_eq!(typed(&long, &Leads::Type('b')), Some(long));
    }
}
