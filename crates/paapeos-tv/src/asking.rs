//! What can be chosen of a title before it is asked for: its seasons, and the
//! language of a subtitle. The drawing half is `web/requests.rs`.
//!
//! The server says all of it (`GET /api/v1/media/requests/{source}/title/
//! {item}`); one that does not is asked for the whole title, as before.

use crate::draw::Band;
use crate::follow::{coming, named, Language};
use crate::page::{Item, Leads, Part, Row, Shape};
use crate::words::Tr;
use serde::Deserialize;

/// The most seasons the server takes in one request.
const MOST: usize = 100;

/// How much of the summary stays when there is something to choose under it.
const SUMMARY: usize = 220;

/// One title as the server reads it for whoever is about to ask.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Askable {
    /// The request manager's identifier of it.
    pub id: u64,
    /// `movie` or `tv`.
    pub kind: String,
    /// What it is about.
    pub summary: String,
    /// Where all of it is.
    pub state: String,
    /// The day it comes out, or its next episode does.
    pub date: Option<String>,
    /// The seasons of a series.
    pub seasons: Vec<Season>,
    /// Whether this account may ask for it.
    pub can_request: bool,
    /// The languages a subtitle may be asked for in with it.
    pub subtitles: Vec<Language>,
}

/// One season of a series.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Season {
    /// Its number.
    pub number: u32,
    /// `available`, `partial`, `requested` or `missing`.
    pub state: String,
}

/// Something to choose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// Every season that is missing, or none of them.
    Every,
    /// One season, in or out.
    Season(u32),
    /// The language of the subtitle; `None` asks for none.
    Subtitle(Option<String>),
}

/// A title with what was chosen of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Choice {
    /// What the server said.
    pub title: Askable,
    seasons: Vec<u32>,
    subtitle: Option<String>,
}

impl Choice {
    /// Starts with every season that is missing, and no subtitle. `today`
    /// (`YYYY-MM-DD`) drops a date that went by.
    #[must_use]
    pub fn new(mut title: Askable, today: &str) -> Choice {
        title.date = title.date.filter(|date| date.as_str() >= today);
        let mut choice = Choice {
            title,
            ..Choice::default()
        };
        choice.seasons = choice.missing();
        choice
    }

    fn missing(&self) -> Vec<u32> {
        self.within("missing")
    }

    fn within(&self, state: &str) -> Vec<u32> {
        let seasons = self.title.seasons.iter();
        seasons
            .filter(|season| season.state == state)
            .map(|season| season.number)
            .collect()
    }

    /// Whether anything of it may still be asked for.
    #[must_use]
    pub fn anything(&self) -> bool {
        if self.title.seasons.is_empty() {
            self.title.state == "missing"
        } else {
            !self.missing().is_empty()
        }
    }

    /// Whether its seasons are chosen one by one.
    fn by_season(&self) -> bool {
        (1..=MOST).contains(&self.missing().len())
    }

    /// Takes or leaves what was pressed.
    pub fn pick(&mut self, pick: &Pick) {
        match pick {
            Pick::Every if self.seasons == self.missing() => self.seasons.clear(),
            Pick::Every => self.seasons = self.missing(),
            Pick::Season(number) => {
                if self.seasons.contains(number) {
                    self.seasons.retain(|one| one != number);
                } else if self.missing().contains(number) {
                    self.seasons.push(*number);
                    self.seasons.sort_unstable();
                }
            }
            Pick::Subtitle(code) => self.subtitle.clone_from(code),
        }
    }

    /// What is sent to ask for it; `None` while no season is chosen.
    #[must_use]
    pub fn body(&self) -> Option<String> {
        let title = &self.title;
        let mut body = serde_json::json!({"id": title.id, "kind": title.kind, "confirm": true});
        if title.kind == "tv" {
            if !self.by_season() {
                body["all_seasons"] = true.into();
            } else if self.seasons.is_empty() {
                return None;
            } else {
                body["seasons"] = self.seasons.clone().into();
            }
        }
        if let Some(code) = &self.subtitle {
            body["subtitle"] = code.as_str().into();
        }
        Some(body.to_string())
    }

    /// What is said of it under its name.
    #[must_use]
    pub fn about(&self, tr: Tr) -> String {
        let mut words: Vec<String> = Vec::new();
        words.extend(coming(&self.title.kind, self.title.date.as_deref(), tr));
        for (state, sentence) in [
            ("available", tr.house_has),
            ("partial", tr.house_has_part),
            ("requested", tr.already_asked_for),
        ] {
            words.extend(
                seasons(&self.within(state), tr).map(|seasons| sentence.replace("{n}", &seasons)),
            );
        }
        let mut summary: String = self.title.summary.chars().take(SUMMARY).collect();
        if summary.len() < self.title.summary.len() {
            let whole = summary.rfind(' ').unwrap_or(summary.len());
            summary.truncate(whole);
            summary.push('…');
        }
        let about = words.join(" · ");
        match (summary.is_empty(), about.is_empty()) {
            (true, _) => about,
            (_, true) => summary,
            _ => format!("{about}. {summary}"),
        }
    }

    /// The rows to choose in: the seasons, then the subtitle; each only when
    /// there is something to choose.
    #[must_use]
    pub fn rows(&self, tr: Tr) -> Vec<Band> {
        let chip = |title: String, pick, here| Item {
            title,
            leads: Leads::Choose(pick),
            here,
            ..Item::default()
        };
        let mut bands = Vec::new();
        if self.by_season() {
            let missing = self.missing();
            let mut items = Vec::new();
            if missing.len() > 1 {
                let every = tr.every_season.to_owned();
                items.push(chip(every, Pick::Every, self.seasons == missing));
            }
            items.extend(missing.iter().map(|number| {
                let name = tr.season_n.replace("{n}", &number.to_string());
                chip(name, Pick::Season(*number), self.seasons.contains(number))
            }));
            bands.push(row(tr.seasons, items));
        }
        if !self.title.subtitles.is_empty() {
            let none = self.subtitle.is_none();
            let mut items = vec![chip(tr.none.to_owned(), Pick::Subtitle(None), none)];
            items.extend(self.title.subtitles.iter().map(|language| {
                let code = Some(language.code.clone());
                let here = self.subtitle == code;
                chip(named(language, tr), Pick::Subtitle(code), here)
            }));
            bands.push(row(tr.subtitle, items));
        }
        bands
    }
}

fn row(title: &str, items: Vec<Item>) -> Band {
    Band::Part(Part::Row(Row {
        title: title.to_owned(),
        note: None,
        shape: Shape::Chip,
        items,
    }))
}

/// "Season 2", or "Seasons 2, 3"; nothing for none.
#[must_use]
pub fn seasons(numbers: &[u32], tr: Tr) -> Option<String> {
    let words = match numbers {
        [] => return None,
        [_] => tr.season_n,
        _ => tr.seasons_n,
    };
    let numbers: Vec<String> = numbers.iter().map(u32::to_string).collect();
    Some(words.replace("{n}", &numbers.join(", ")))
}

/// What came of taking a request back, by the status of the answer; `None`
/// when there was none. The last word says whether it went.
#[must_use]
pub fn withdrawn(status: Option<u16>, tr: Tr) -> (&'static str, bool) {
    match status {
        Some(200..=299) => (tr.request_cancelled, true),
        Some(404) => (tr.request_not_there, false),
        Some(409) => (tr.too_late_to_cancel, false),
        Some(429) => (tr.wait_and_ask_again, false),
        _ => (tr.cancel_not_known, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::i18n::Lang;
    use serde_json::{json, Value};

    #[allow(non_upper_case_globals)]
    const en: Tr = crate::words::words(Lang::En);

    fn series() -> Choice {
        let season = |number: u32, state: &str| json!({"number": number, "state": state});
        let title = serde_json::from_value(json!({
            "id": 7, "kind": "tv", "title": "A Series", "year": "2021", "summary": "A road.",
            "state": "partial", "date": "2027-01-14", "can_request": true,
            "seasons": [season(1, "available"), season(2, "partial"), season(3, "requested"),
                season(4, "missing"), season(6, "missing")],
            "subtitles": [{"code": "pt", "name": "Portuguese"}, {"code": "es", "name": "Spanish"}],
        }))
        .expect("the server's answer");
        Choice::new(title, "2026-12-23")
    }

    fn chosen(band: &Band) -> Vec<(&str, bool)> {
        let items = band.items().iter();
        items.map(|item| (item.title.as_str(), item.here)).collect()
    }

    fn sent(choice: &Choice) -> Value {
        serde_json::from_str(&choice.body().expect("a request")).expect("JSON")
    }

    #[test]
    fn only_what_is_missing_is_offered_and_only_what_is_chosen_is_sent() {
        let mut choice = series();
        let rows = choice.rows(en);
        assert_eq!(
            chosen(&rows[0]),
            [
                ("Every season", true),
                ("Season 4", true),
                ("Season 6", true)
            ]
        );
        assert_eq!(
            chosen(&rows[1]),
            [("None", true), ("Portuguese", false), ("Spanish", false)]
        );
        assert_eq!(
            sent(&choice),
            json!({"id": 7, "kind": "tv", "confirm": true, "seasons": [4, 6]})
        );

        choice.pick(&Pick::Season(4));
        // One the house has is not taken, whoever presses it.
        choice.pick(&Pick::Season(1));
        choice.pick(&Pick::Subtitle(Some("pt".into())));
        assert_eq!(
            sent(&choice),
            json!({"id": 7, "kind": "tv", "confirm": true, "seasons": [6], "subtitle": "pt"})
        );
        assert_eq!(
            chosen(&choice.rows(en)[0]),
            [
                ("Every season", false),
                ("Season 4", false),
                ("Season 6", true)
            ]
        );
        choice.pick(&Pick::Season(6));
        assert_eq!(choice.body(), None);
        choice.pick(&Pick::Every);
        choice.pick(&Pick::Subtitle(None));
        assert_eq!(sent(&choice), sent(&series()));
        choice.pick(&Pick::Every);
        assert_eq!(choice.body(), None);
    }

    #[test]
    fn what_the_house_has_and_the_date_are_said() {
        assert_eq!(
            series().about(en),
            "Next episode: 14 January 2027 · In the library: Season 1 · \
             Partly in the library: Season 2 · Already asked for: Season 3. A road."
        );
        let past = Choice::new(series().title, "2027-01-15");
        assert!(past.about(en).starts_with("In the library"));
    }

    #[test]
    fn a_film_or_a_series_without_its_seasons_is_asked_for_whole() {
        let film = |state: &str| {
            let title = json!({"id": 8, "kind": "movie", "state": state, "can_request": true});
            Choice::new(serde_json::from_value(title).expect("a film"), "2026-12-23")
        };
        assert!(film("missing").anything());
        assert!(!film("available").anything());
        assert!(film("missing").rows(en).is_empty());
        assert_eq!(
            sent(&film("missing")),
            json!({"id": 8, "kind": "movie", "confirm": true})
        );

        let mut unnamed = film("missing");
        unnamed.title.kind = "tv".into();
        assert_eq!(sent(&unnamed)["all_seasons"], true);

        let mut over = series();
        over.title.seasons.truncate(3);
        assert!(!over.anything());
    }

    #[test]
    fn what_came_of_cancelling_is_said() {
        assert!(withdrawn(Some(204), en).1);
        assert!(withdrawn(Some(204), en).0.contains("was not deleted"));
        for status in [Some(404), Some(409), Some(502), None] {
            assert!(!withdrawn(status, en).1, "{status:?}");
        }
        assert!(withdrawn(Some(409), en).0.contains("too late"));
        assert!(withdrawn(None, en).0.starts_with("It is not known"));
    }
}
