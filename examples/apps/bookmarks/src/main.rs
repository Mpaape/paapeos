//! Bookmarks: an app for paapeOS, served over HTTP, built with
//! `paapeos-app-sdk` alone.
//!
//! It keeps a list of addresses in a JSON file, shows them as a table with a
//! button to remove each, a form to add one and how many were added on each
//! of the last 30 days, adds and removes them when paapeOS asks (after it
//! checked and audited the request), reports each addition as an event, and
//! answers search. It has screens of its own too ([`places`]).
//!
//! Configuration, from the environment:
//!
//! | Variable | Default | What |
//! |---|---|---|
//! | `PAAPEOS_APP_ADDRESS` | `127.0.0.1:8080` | where it listens |
//! | `PAAPEOS_APP_SECRET` or `PAAPEOS_APP_SECRET_FILE` | none | the secret paapeOS printed at install |
//! | `BOOKMARKS_FILE` | `bookmarks.json` | where the bookmarks are kept |

mod fields;
mod marks;
mod places;

use paapeos_app_sdk::serde::{Deserialize, Serialize};
use paapeos_app_sdk::ui::{Block, Cell, ChartStyle, Column, Series, Tone};
use paapeos_app_sdk::{
    button, form, serde_json, ActionAnswer, ActionRequest, App, AppError, Caller, EventLog,
    EventsAnswer, FileSent, Manifest, ScreenAnswer, SearchAnswer, SearchResult, Secret,
};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// The manifest, compiled in: the app serves what it was built with.
const MANIFEST: &str = include_str!("../paapeos-app.toml");

/// One address worth keeping.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "paapeos_app_sdk::serde")]
struct Bookmark {
    /// Which one it is on a screen, never 0; a list written before this was
    /// kept has none, and they are numbered when it is read.
    #[serde(default)]
    id: u64,
    title: String,
    url: String,
    /// When it was added, seconds since 1970, UTC; a list written before
    /// this was kept has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    added: Option<u64>,
    /// Whether it was read.
    #[serde(default)]
    read: bool,
    /// Who asked to be reminded of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reminders: Vec<marks::Reminder>,
}

/// Seconds in a day.
const DAY: u64 = 86_400;
/// The days the chart covers, today the last one.
const DAYS: u32 = 30;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// How many bookmarks were added on each day, from what the file keeps;
/// nothing when it keeps no date. The summary is left empty: paapeOS writes
/// it from the points, in the reader's language.
fn added_per_day(items: &[Bookmark], now: u64, caller: &Caller) -> Option<Block> {
    let dates: Vec<u64> = items.iter().filter_map(|item| item.added).collect();
    if dates.is_empty() {
        return None;
    }
    let first = (now / DAY).saturating_sub(u64::from(DAYS - 1));
    let points = (first..first + u64::from(DAYS))
        .map(|day| {
            let added = dates.iter().filter(|date| *date / DAY == day).count();
            Some(f64::from(u32::try_from(added).unwrap_or(u32::MAX)))
        })
        .collect();
    Some(Block::Chart {
        title: say(
            caller,
            "Added per day",
            "Añadidos por día",
            "Adicionados por dia",
        ),
        note: None,
        unit: String::new(),
        style: ChartStyle::Bars,
        start: first * DAY,
        step: 86_400,
        series: vec![Series {
            label: say(caller, "Bookmarks", "Marcadores", "Favoritos"),
            points,
            ..Series::default()
        }],
        summary: String::new(),
        axis: None,
        range: None,
        named: Vec::new(),
    })
}

/// Gives the bookmarks that have no number yet the next ones.
fn number(items: &mut [Bookmark]) {
    let mut last = items.iter().map(|item| item.id).max().unwrap_or(0);
    for item in items.iter_mut().filter(|item| item.id == 0) {
        last = last.saturating_add(1);
        item.id = last;
    }
}

struct Bookmarks {
    manifest: Manifest,
    file: PathBuf,
    items: Mutex<Vec<Bookmark>>,
    events: EventLog,
    filing: fields::Filing,
}

impl Bookmarks {
    fn open(manifest: Manifest, file: PathBuf) -> Result<Bookmarks, String> {
        let mut items: Vec<Bookmark> = match std::fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text).map_err(|error| {
                format!("{} is not a list of bookmarks: {error}", file.display())
            })?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(format!("cannot read {}: {error}", file.display())),
        };
        number(&mut items);
        Ok(Bookmarks {
            manifest,
            file,
            items: Mutex::new(items),
            events: EventLog::default(),
            filing: fields::Filing::default(),
        })
    }

    /// Writes the list to a new file, then puts it in place, so a crash
    /// never leaves half a list.
    fn save(&self, items: &[Bookmark]) -> Result<(), String> {
        let text = serde_json::to_string_pretty(items).map_err(|error| error.to_string())?;
        let partial = self.file.with_extension("json.partial");
        std::fs::write(&partial, text)
            .and_then(|()| std::fs::rename(&partial, &self.file))
            .map_err(|error| format!("cannot write {}: {error}", self.file.display()))
    }

    fn items(&self) -> std::sync::MutexGuard<'_, Vec<Bookmark>> {
        self.items
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// A sentence in the reader's language.
fn say(caller: &Caller, en: &str, es: &str, pt: &str) -> String {
    match caller.lang.code() {
        "es" => es,
        "pt" => pt,
        _ => en,
    }
    .to_string()
}

impl App for Bookmarks {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    async fn screen(&self, caller: &Caller, screen: &str) -> Result<ScreenAnswer, AppError> {
        if screen == "filing" {
            return fields::screen(self, caller);
        }
        let items = self.items().clone();
        match screen {
            "bookmarks" => {}
            marks::READING => return Ok(ScreenAnswer::new(marks::reading(&items, now(), caller))),
            marks::UNREAD => return Ok(ScreenAnswer::new(marks::unread(&items, caller))),
            _ => return Err(AppError::NotFound),
        }
        // paapeOS writes the fields from the parameters of the action, and
        // keeps the form only for who may add one.
        let title = say(
            caller,
            "Add a bookmark",
            "Añadir un marcador",
            "Adicionar um favorito",
        );
        let add = form(&self.manifest, "add", title, [("url", "https://")])?;
        if items.is_empty() {
            let empty = Block::Notice {
                title: String::new(),
                tone: Tone::Empty,
                text: say(
                    caller,
                    "No bookmarks yet.",
                    "Todavía no hay marcadores.",
                    "Ainda não há favoritos.",
                ),
                detail: None,
                code: None,
            };
            return Ok(ScreenAnswer::new(vec![empty, add]));
        }
        // A button on every row, for whoever reads: paapeOS writes its label
        // and its question from the manifest, and keeps it only for who may
        // press it.
        let rows = items
            .iter()
            .map(|item| {
                Ok(vec![
                    Cell::text(item.title.clone()),
                    Cell::link(item.url.clone(), Some(&item.url)),
                    button(&self.manifest, "remove", [("title", item.title.clone())])?,
                ])
            })
            .collect::<Result<_, AppError>>()?;
        let table = Block::Table {
            title: say(caller, "Addresses", "Direcciones", "Endereços"),
            note: None,
            columns: vec![
                Column::text(say(caller, "Title", "Título", "Título")),
                Column::text(say(caller, "Address", "Dirección", "Endereço")),
                Column::text(""),
            ],
            rows,
        };
        let mut blocks = vec![table, add];
        blocks.extend(added_per_day(&items, now(), caller));
        Ok(ScreenAnswer::new(blocks))
    }

    /// Its places and the detail a row opens; `screen` answers the rest.
    async fn screen_item(
        &self,
        caller: &Caller,
        screen: &str,
        item: Option<&str>,
    ) -> Result<ScreenAnswer, AppError> {
        let items = self.items().clone();
        match places::blocks(&self.manifest, &items, caller, screen, item)? {
            Some(blocks) => Ok(ScreenAnswer::new(blocks)),
            None => self.screen(caller, screen).await,
        }
    }

    async fn action(
        &self,
        caller: &Caller,
        action: &str,
        request: ActionRequest,
    ) -> Result<ActionAnswer, AppError> {
        if matches!(action, "plan" | "cover" | "import") {
            return fields::act(self, caller, action, &request);
        }
        let title = request.text("title").unwrap_or_default().trim().to_string();
        let mut items = self.items();
        let mut marked = items.clone();
        if let Some(answer) = marks::action(caller, action, &request, &mut marked, now()) {
            if let Err(error) = self.save(&marked) {
                return Ok(ActionAnswer::failed(error));
            }
            *items = marked;
            return Ok(answer);
        }
        match action {
            "add" => {
                let url = request.text("url").unwrap_or_default().trim().to_string();
                if !(url.starts_with("https://") || url.starts_with("http://")) {
                    // About one parameter: read under its field.
                    return Ok(ActionAnswer::failed_at(
                        "url",
                        say(
                            caller,
                            "The address must start with https:// or http://.",
                            "La dirección debe empezar por https:// o http://.",
                            "O endereço deve começar com https:// ou http://.",
                        ),
                    ));
                }
                if title.is_empty() {
                    let why = say(
                        caller,
                        "Write a title.",
                        "Escribe un título.",
                        "Escreva um título.",
                    );
                    return Ok(ActionAnswer::failed_at("title", why));
                }
                if items.iter().any(|item| item.title == title) {
                    let why = say(
                        caller,
                        "A bookmark with this title already exists.",
                        "Ya existe un marcador con este título.",
                        "Já existe um favorito com este título.",
                    );
                    return Ok(ActionAnswer::failed_at("title", why));
                }
                let mut next = items.clone();
                next.push(Bookmark {
                    id: 0,
                    title: title.clone(),
                    url: url.clone(),
                    added: Some(now()),
                    ..Bookmark::default()
                });
                number(&mut next);
                if let Err(error) = self.save(&next) {
                    return Ok(ActionAnswer::failed(error));
                }
                *items = next;
                self.events.push(
                    "bookmark_added",
                    &title,
                    &format!("Bookmark added: {title}"),
                    Some(&url),
                );
                Ok(ActionAnswer::succeeded(say(
                    caller,
                    &format!("{title} was added"),
                    &format!("{title} se añadió"),
                    &format!("{title} foi adicionado"),
                )))
            }
            "remove" => {
                let next: Vec<Bookmark> = items
                    .iter()
                    .filter(|item| item.title != title)
                    .cloned()
                    .collect();
                if next.len() == items.len() {
                    return Ok(ActionAnswer::failed(say(
                        caller,
                        &format!("{title} is not a bookmark"),
                        &format!("{title} no es un marcador"),
                        &format!("{title} não é um favorito"),
                    )));
                }
                if let Err(error) = self.save(&next) {
                    return Ok(ActionAnswer::failed(error));
                }
                *items = next;
                Ok(ActionAnswer::succeeded(say(
                    caller,
                    &format!("{title} was removed"),
                    &format!("{title} se eliminó"),
                    &format!("{title} foi removido"),
                )))
            }
            _ => Err(AppError::NotFound),
        }
    }

    async fn file(&self, caller: &Caller, file: FileSent) -> Result<String, AppError> {
        self.filing.receive(caller, file)
    }

    async fn picture(&self, caller: &Caller, id: &str) -> Result<Vec<u8>, AppError> {
        self.filing.picture(caller, id)
    }

    async fn events(&self, _: &Caller, after: &str) -> Result<EventsAnswer, AppError> {
        let mut items = self.items();
        if marks::tell(&mut items, now(), &self.events) {
            self.save(&items).map_err(AppError::Failed)?;
        }
        Ok(self.events.page(after))
    }

    async fn search(&self, _: &Caller, query: &str, limit: u32) -> Result<SearchAnswer, AppError> {
        let query = query.to_lowercase();
        Ok(SearchAnswer {
            results: self
                .items()
                .iter()
                .filter(|item| item.title.to_lowercase().contains(&query))
                .take(limit as usize)
                .map(|item| SearchResult {
                    kind: "bookmark".to_string(),
                    title: item.title.clone(),
                    subtitle: Some(item.url.clone()),
                    url: Some(item.url.clone()),
                    screen: Some("bookmarks".to_string()),
                })
                .collect(),
        })
    }
}

fn main() -> ExitCode {
    let start = || -> Result<(), String> {
        let manifest = Manifest::from_toml(MANIFEST).map_err(|error| error.to_string())?;
        let secret = Secret::from_env()?;
        let file = std::env::var_os("BOOKMARKS_FILE")
            .map_or_else(|| PathBuf::from("bookmarks.json"), PathBuf::from);
        let address =
            std::env::var("PAAPEOS_APP_ADDRESS").unwrap_or_else(|_| "127.0.0.1:8080".to_string());
        let app = Bookmarks::open(manifest, file)?;
        paapeos_app_sdk::run(app, secret, &address).map_err(|error| error.to_string())
    };
    match start() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("bookmarks: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_is_valid() {
        let manifest = Manifest::from_toml(MANIFEST).unwrap();
        assert_eq!(manifest.app.id.as_str(), "bookmarks");
    }

    #[test]
    fn a_new_day_begins_at_midnight_with_nothing_and_keeps_the_one_before() {
        // 2027-01-18, 00:00 UTC.
        let midnight = 1_800_230_400;
        let items = [Bookmark {
            added: Some(midnight - 1),
            ..Bookmark::default()
        }];
        for (now, first, last) in [
            (midnight - 1, midnight - 30 * DAY, [Some(0.0), Some(1.0)]),
            (midnight, midnight - 29 * DAY, [Some(1.0), Some(0.0)]),
            (
                midnight + DAY - 1,
                midnight - 29 * DAY,
                [Some(1.0), Some(0.0)],
            ),
        ] {
            let block = added_per_day(&items, now, &Caller::default());
            let Some(Block::Chart { start, series, .. }) = block else {
                panic!("a chart")
            };
            assert_eq!(start, first, "at {now}");
            assert_eq!(series[0].points.len(), 30);
            assert_eq!(series[0].points[28..], last, "at {now}");
        }
    }
}
