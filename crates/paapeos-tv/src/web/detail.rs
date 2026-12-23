//! The page of a series, with its seasons and their episodes, and of a film
//! or an episode.
use super::media::segment;
use super::{follow, message, net, show as show_again, sign_out, tr, with, App, Ask, Place};
use crate::catalog::{self, Detail, Kind};
use crate::draw::Band;
use crate::follow::Work;
use crate::page::{Leads, Part, Row, Shape};
use std::cell::RefCell;
use wasm_bindgen_futures::spawn_local;

/// The season chosen on the page of an item of a source.
type Choice = ((String, String), String);

thread_local! {
    /// Kept while the page is in the history: who comes back from an episode
    /// finds its season.
    static CHOSEN: RefCell<Vec<Choice>> = const { RefCell::new(Vec::new()) };
}

fn chosen(page: &(String, String)) -> Option<String> {
    CHOSEN.with_borrow(|all| {
        all.iter()
            .find(|(of, _)| of == page)
            .map(|(_, season)| season.clone())
    })
}

fn choose_for(page: &(String, String), season: Option<&str>) {
    CHOSEN.with_borrow_mut(|all| {
        all.retain(|(of, _)| of != page);
        all.extend(season.map(|season| (page.clone(), season.to_owned())));
    });
}

/// Draws the page as it was last seen, and asks for it again.
pub(super) fn show(app: &mut App, source: String, item: String, title: String) -> Option<Ask> {
    app.title = title;
    let Some(server) = app.settings.server.clone() else {
        let words = tr("No server is set.", "Servidor não configurado.");
        app.put(vec![message(&app.title, words, None, true)], true, true);
        return None;
    };
    let page = (source, item);
    if app.restore.is_none() {
        choose_for(&page, None);
    }
    if app.recall() {
        app.say("");
    } else {
        app.wait(tr("Opening…", "Abrindo…"));
    }
    let credential = app.settings.credential.clone();
    Some(Ask::Work(Box::pin(load(
        app.shown, server, page, credential,
    ))))
}

async fn ask(
    server: &str,
    source: &str,
    item: &str,
    credential: Option<&str>,
) -> Result<Detail, net::Failure> {
    let url = format!(
        "{server}/api/v1/media/catalog/{}/title/{}",
        segment(source),
        segment(item)
    );
    net::json("GET", &url, None, credential).await
}

async fn load(shown: u32, server: String, page: (String, String), credential: Option<String>) {
    let credential = credential.as_deref();
    let (source, item) = (&page.0, &page.1);
    let mut season = None;
    let mut answer = ask(&server, source, item, credential).await;
    // A season is shown on the page of its series.
    if let Ok(Detail { title, .. }) = &answer {
        if let (Kind::Season, Some(series)) = (title.kind, title.series_id.clone()) {
            season = Some(item.clone());
            answer = ask(&server, source, &series, credential).await;
        }
    }
    let detail = match answer {
        Ok(detail) => detail,
        Err(failure) => {
            refused(shown, &server, &failure);
            return;
        }
    };
    let first_time = with(|app| {
        if app.shown != shown {
            return None;
        }
        // Its library is the place of the bar the person is in.
        let library = detail.title.library.clone();
        app.within = library.map(|id| (app.history.current().clone(), source.clone(), id));
        Some(!app.recalled && app.restore.is_none())
    });
    let Some(first_time) = first_time.flatten() else {
        return;
    };
    if !matches!(detail.title.kind, Kind::Series | Kind::Season) {
        let words = catalog::single(&detail, source, tr);
        let Some(work) = Work::of(&detail.title) else {
            arrive(shown, words);
            return;
        };
        // Its words do not wait for its subtitles, unless the page is on
        // the screen already, with all of it.
        if first_time {
            arrive(shown, words.clone());
        }
        let credential = credential.map(str::to_owned);
        follow::subtitles(shown, server, credential, work, words).await;
        return;
    }
    let season = chosen(&page).or(season);
    let season = catalog::opening(&detail, season.as_deref()).map(|season| season.id.clone());
    let mut bands = catalog::series(&detail, source, season.as_deref(), tr);
    let Some(season) = season else {
        arrive(shown, bands);
        return;
    };
    choose_for(&page, Some(&season));
    // Its words do not wait for its episodes, unless the page is on the
    // screen already, with all of it.
    if first_time {
        arrive(shown, bands.clone());
    }
    let next = detail.next.as_ref().map(|next| next.id.as_str());
    let row = match ask(&server, source, &season, credential).await {
        Ok(answer) => catalog::episodes(&answer, source, next, tr),
        Err(failure) => message("", &failure.words().0, None, true),
    };
    // Another season was chosen meanwhile, and has its own answer.
    if chosen(&page).as_ref() == Some(&season) {
        bands.push(row);
        arrive(shown, bands);
    }
}

/// Draws the page, with focus entering each new row at what is in use in it.
fn arrive(shown: u32, bands: Vec<Band>) {
    with(|app| {
        if app.shown != shown {
            return;
        }
        let rows = app.bands.len();
        app.landed(bands);
        for row in rows..app.bands.len() {
            app.enter(row);
        }
    });
}

fn refused(shown: u32, server: &str, failure: &net::Failure) {
    let sign_in = with(|app| {
        if app.shown != shown {
            return false;
        }
        if matches!(failure, net::Failure::Status(401, _)) {
            sign_out(app, server);
            return true;
        }
        if !app.stays() {
            let (text, detail) = failure.words();
            let title = app.title.clone();
            app.arrived(vec![message(&title, &text, detail, true)]);
            app.say("");
        }
        false
    });
    if sign_in == Some(true) {
        show_again();
    }
}

/// Where the seasons are among the bands of the page.
fn seasons(bands: &[Band]) -> Option<usize> {
    bands.iter().position(|band| {
        matches!(
            band,
            Band::Part(Part::Row(Row {
                shape: Shape::Season,
                ..
            }))
        )
    })
}

/// Turns the page of a series to another season. The episodes on the screen
/// stay until those of the season come.
pub(super) fn turn(source: String, season: String) {
    let ask_for = with(|app| {
        let Place::Title {
            source: of, item, ..
        } = app.history.current()
        else {
            return None;
        };
        let page = (of.clone(), item.clone());
        let server = app.settings.server.clone()?;
        let at = seasons(&app.bands)?;
        choose_for(&page, Some(&season));
        let mut bands = app.bands.clone();
        if let Band::Part(Part::Row(row)) = &mut bands[at] {
            for tab in &mut row.items {
                tab.here = matches!(&tab.leads, Leads::Season { item, .. } if *item == season);
            }
        }
        app.put(bands, false, true);
        app.mark("busy", true);
        Some((app.shown, server, page, app.settings.credential.clone()))
    });
    let Some((shown, server, page, credential)) = ask_for.flatten() else {
        return;
    };
    spawn_local(async move {
        let answer = ask(&server, &source, &season, credential.as_deref()).await;
        with(|app| {
            if app.shown != shown || chosen(&page).as_ref() != Some(&season) {
                return;
            }
            let row = match answer {
                Ok(answer) => catalog::episodes(&answer, &source, None, tr),
                Err(failure) => message("", &failure.words().0, None, true),
            };
            let Some(at) = seasons(&app.bands) else {
                return;
            };
            let mut bands = app.bands.clone();
            bands.truncate(at + 1);
            bands.push(row);
            app.arrived(bands);
            app.enter(at + 1);
        });
    });
}
