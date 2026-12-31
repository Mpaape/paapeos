//! What was read and what was not (ADR 87): rows that say it at a glance, a
//! board of days, a chart by days, and a notice for the one user who asked
//! for it.

use crate::{say, Bookmark, DAY};
use paapeos_app_sdk::serde::{Deserialize, Serialize};
use paapeos_app_sdk::ui::{Block, CardStyle, ChartStyle, DayState, Every, Mark, Tone};
use paapeos_app_sdk::{
    chart_by, days, row, utc_day, ActionAnswer, ActionRequest, AppEvent, Caller, EventLog, RowExt,
};
use std::collections::BTreeMap;

/// The widget of a section with all of it.
pub const READING: &str = "reading";
/// The screen a reminder leads to: what is still to be read.
pub const UNREAD: &str = "unread";
/// The days of the board, today the last one.
const BOARD: u64 = 28;
/// The days of the chart: as many as have a name each.
const CHARTED: u64 = 14;
/// The most rows of a list.
const ROWS: usize = 12;

/// Who is to be told of a bookmark, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "paapeos_app_sdk::serde")]
pub struct Reminder {
    /// The key paapeOS gives this app for them.
    pub person: String,
    /// Seconds since 1970, UTC.
    pub at: u64,
    /// Whether it was sent.
    #[serde(default)]
    pub sent: bool,
}

/// The site of a bookmark, which is the folder it is in.
fn site(url: &str) -> &str {
    let after = url.split_once("://").map_or(url, |(_, rest)| rest);
    after.split(['/', '?', '#']).next().unwrap_or(after)
}

/// How a list that is not empty reads: a row a bookmark, the ones still to
/// be read first.
fn rows(items: &[Bookmark], unread_only: bool) -> Vec<paapeos_app_sdk::ui::Card> {
    let mut items: Vec<&Bookmark> = items
        .iter()
        .filter(|item| !(unread_only && item.read))
        .collect();
    items.sort_by_key(|item| item.read);
    items
        .into_iter()
        .take(ROWS)
        .map(|item| {
            row(item.title.clone())
                .mark(if item.read { Mark::Done } else { Mark::Todo })
                .value(site(&item.url))
        })
        .collect()
}

/// The sites, each with how much of it was read.
fn sites(items: &[Bookmark], caller: &Caller) -> Vec<paapeos_app_sdk::ui::Card> {
    let mut sites: BTreeMap<&str, (u32, u32)> = BTreeMap::new();
    for item in items {
        let (read, all) = sites.entry(site(&item.url)).or_default();
        *read += u32::from(item.read);
        *all += 1;
    }
    sites
        .into_iter()
        .take(ROWS)
        .map(|(site, (read, all))| {
            row(site)
                .icon("folder")
                .value(say(
                    caller,
                    &format!("{read} of {all}"),
                    &format!("{read} de {all}"),
                    &format!("{read} de {all}"),
                ))
                .progress(
                    say(caller, "Read", "Leídos", "Lidos"),
                    100.0 * f64::from(read) / f64::from(all),
                )
        })
        .collect()
}

fn list(title: String, cards: Vec<paapeos_app_sdk::ui::Card>) -> Block {
    Block::Cards {
        title,
        style: CardStyle::Row,
        cards,
    }
}

/// `block`, saying whose days it names: this app keeps no zone of anybody's,
/// so where the evening is still going on its last day may have begun already.
fn days_in_utc(mut block: Block, caller: &Caller) -> Block {
    if let Block::Days { note, .. } | Block::Chart { note, .. } = &mut block {
        *note = Some(say(
            caller,
            "The days are counted in UTC.",
            "Los días se cuentan en UTC.",
            "Os dias são contados em UTC.",
        ));
    }
    block
}

/// The blocks of the widget [`READING`].
pub fn reading(items: &[Bookmark], now: u64, caller: &Caller) -> Vec<Block> {
    if items.is_empty() {
        return Vec::new();
    }
    let added = |day: u64| {
        let on = items
            .iter()
            .filter(|item| item.added.is_some_and(|at| at / DAY == day));
        u32::try_from(on.count()).unwrap_or(u32::MAX)
    };
    let today = now / DAY;
    let from = today.saturating_sub(BOARD - 1);
    // A day on which nothing was added says nothing: it is not a day missed.
    let board = (from..=today)
        .map(|day| match added(day) {
            0 => DayState::Unsaid,
            _ => DayState::Done,
        })
        .collect();
    let charted = today.saturating_sub(CHARTED - 1);
    let points = (charted..=today).map(|day| Some(f64::from(added(day))));
    let bookmarks = say(caller, "Bookmarks", "Marcadores", "Favoritos");
    vec![
        list(
            say(caller, "Reading", "Lectura", "Leitura"),
            rows(items, false),
        ),
        list(
            say(caller, "Sites", "Sitios", "Sites"),
            sites(items, caller),
        ),
        days_in_utc(
            days(
                say(
                    caller,
                    "Days with a new bookmark",
                    "Días con un marcador nuevo",
                    "Dias com um favorito novo",
                ),
                utc_day(from * DAY),
                [(bookmarks.clone(), board)],
            ),
            caller,
        ),
        days_in_utc(
            chart_by(
                Every::Day,
                utc_day(charted * DAY),
                say(
                    caller,
                    "Added in two weeks",
                    "Añadidos en dos semanas",
                    "Adicionados em duas semanas",
                ),
                "",
                ChartStyle::Bars,
                [(bookmarks, points.collect())],
            ),
            caller,
        ),
    ]
}

/// The blocks of the screen [`UNREAD`].
pub fn unread(items: &[Bookmark], caller: &Caller) -> Vec<Block> {
    let left = rows(items, true);
    if left.is_empty() {
        return vec![Block::Notice {
            title: String::new(),
            tone: Tone::Empty,
            text: say(
                caller,
                "Nothing left to read.",
                "No queda nada por leer.",
                "Não há nada para ler.",
            ),
            detail: None,
            code: None,
        }];
    }
    vec![list(say(caller, "To read", "Por leer", "Para ler"), left)]
}

/// Marks a bookmark as read, or keeps a reminder of it for whoever asks:
/// `None` when `action` is neither. What it changed is in `items`.
pub fn action(
    caller: &Caller,
    action: &str,
    request: &ActionRequest,
    items: &mut [Bookmark],
    now: u64,
) -> Option<ActionAnswer> {
    if !matches!(action, "mark_read" | "remind") {
        return None;
    }
    let title = request.text("title").unwrap_or_default().trim();
    let Some(item) = items.iter_mut().find(|item| item.title == title) else {
        return Some(ActionAnswer::failed(say(
            caller,
            &format!("{title} is not a bookmark"),
            &format!("{title} no es un marcador"),
            &format!("{title} não é um favorito"),
        )));
    };
    if action == "mark_read" {
        item.read = true;
        return Some(ActionAnswer::succeeded(say(
            caller,
            &format!("{title} was marked as read"),
            &format!("{title} se marcó como leído"),
            &format!("{title} foi marcado como lido"),
        )));
    }
    // The key is the only name this app has for them.
    let Some(person) = caller.person.clone() else {
        return Some(ActionAnswer::failed(say(
            caller,
            "Sign in as a user to be reminded.",
            "Inicie sesión como usuario para recibir el aviso.",
            "Entre como usuário para receber o aviso.",
        )));
    };
    let after = request
        .integer("days")
        .and_then(|days| u64::try_from(days).ok());
    item.reminders.retain(|reminder| reminder.person != person);
    item.reminders.push(Reminder {
        person,
        at: now + after.unwrap_or(0) * DAY,
        sent: false,
    });
    Some(ActionAnswer::succeeded(say(
        caller,
        "The reminder was saved.",
        "El aviso se guardó.",
        "O aviso foi salvo.",
    )))
}

/// Tells each person whose reminder is due, once, and ends what they were
/// told of a bookmark that was read since. Whether `items` changed.
pub fn tell(items: &mut [Bookmark], now: u64, log: &EventLog) -> bool {
    let mut changed = false;
    for item in items {
        let title = &item.title;
        if item.read {
            for reminder in item.reminders.drain(..) {
                changed = true;
                if reminder.sent {
                    log.append(AppEvent {
                        resolved: true,
                        ..due(title, &reminder)
                    });
                }
            }
            continue;
        }
        for reminder in &mut item.reminders {
            if !reminder.sent && reminder.at <= now {
                log.append(due(title, reminder));
                reminder.sent = true;
                changed = true;
            }
        }
    }
    changed
}

/// The event for one person: nobody else reads it, the administrator
/// included, and it leads to what is still to be read.
fn due(title: &str, reminder: &Reminder) -> AppEvent {
    AppEvent::new("due", title, title)
        .for_person(reminder.person.clone())
        .opens(UNREAD, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bookmark(title: &str, url: &str, read: bool) -> Bookmark {
        Bookmark {
            title: title.into(),
            url: url.into(),
            read,
            ..Bookmark::default()
        }
    }

    fn asked(action: &str, title: &str) -> (Caller, ActionRequest, String) {
        let caller = Caller {
            person: Some("4f1c".into()),
            ..Caller::default()
        };
        let params = paapeos_app_sdk::serde_json::json!({ "title": title });
        let request = ActionRequest {
            request_id: "r-1".into(),
            params: params.as_object().cloned().unwrap_or_default(),
        };
        (caller, request, action.to_string())
    }

    #[test]
    fn what_is_left_comes_first_and_a_site_says_how_far_it_is() {
        let items = [
            bookmark("Docs", "https://docs.example.org/a", true),
            bookmark("Maps", "https://maps.example.org/", false),
            bookmark("Guide", "https://docs.example.org/b?x", false),
        ];
        let blocks = reading(&items, 40 * DAY, &Caller::default());
        let Block::Cards { cards, .. } = &blocks[0] else {
            panic!("rows: {blocks:?}")
        };
        let titles: Vec<&str> = cards.iter().map(|card| card.title.as_str()).collect();
        assert_eq!(titles, ["Maps", "Guide", "Docs"]);
        assert_eq!(cards[2].mark, Some(Mark::Done));
        assert_eq!(cards[0].value.as_deref(), Some("maps.example.org"));
        let Block::Cards { cards, .. } = &blocks[1] else {
            panic!("rows: {blocks:?}")
        };
        assert_eq!(cards[0].value.as_deref(), Some("1 of 2"));
        assert_eq!(cards[0].meters[0].percent, Some(50.0));
    }

    #[test]
    fn the_last_day_is_the_one_in_utc_and_says_so() {
        // 2027-01-18, 00:00 UTC.
        let midnight = 1_800_230_400;
        let mut item = bookmark("Docs", "https://docs.example.org/", false);
        item.added = Some(midnight - 1);
        let read = |now: u64| {
            let blocks = reading(std::slice::from_ref(&item), now, &Caller::default());
            let Block::Days {
                first,
                series,
                note,
                ..
            } = &blocks[2]
            else {
                panic!("days: {blocks:?}")
            };
            assert_eq!(note.as_deref(), Some("The days are counted in UTC."));
            let Block::Chart {
                axis: Some(axis),
                note: said,
                series: bars,
                ..
            } = &blocks[3]
            else {
                panic!("a chart by days: {blocks:?}")
            };
            assert_eq!(note, said);
            let board: Vec<_> = series[0].days.iter().rev().take(2).copied().collect();
            let bars: Vec<_> = bars[0].points.iter().rev().take(2).copied().collect();
            (first.clone(), axis.first.clone(), board, bars)
        };
        let day = |board: String, chart: String, last: [DayState; 2], bars: [f64; 2]| {
            (board, chart, last.to_vec(), bars.map(Some).to_vec())
        };
        assert_eq!(
            read(midnight - 1),
            day(
                "2026-12-21".into(),
                "2027-01-04".into(),
                [DayState::Done, DayState::Unsaid],
                [1.0, 0.0]
            )
        );
        assert_eq!(
            read(midnight),
            day(
                "2026-12-22".into(),
                "2027-01-05".into(),
                [DayState::Unsaid, DayState::Done],
                [0.0, 1.0]
            )
        );
    }

    #[test]
    fn a_reminder_is_told_once_to_who_asked_and_ends_when_it_is_read() {
        let mut items = [bookmark("Docs", "https://docs.example.org/", false)];
        let log = EventLog::new(10);
        let (caller, request, name) = asked("remind", "Docs");
        assert!(action(&caller, &name, &request, &mut items, 5).is_some());
        assert!(tell(&mut items, 5, &log));
        assert!(!tell(&mut items, 6, &log), "once");
        let (caller, request, name) = asked("mark_read", "Docs");
        assert!(action(&caller, &name, &request, &mut items, 7).is_some());
        assert!(tell(&mut items, 7, &log));
        let events = log.page("").events;
        let told: Vec<(Option<&str>, bool)> = events
            .iter()
            .map(|event| (event.person.as_deref(), event.resolved))
            .collect();
        assert_eq!(told, [(Some("4f1c"), false), (Some("4f1c"), true)]);
        assert!(items[0].reminders.is_empty());
    }
}
