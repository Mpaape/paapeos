//! The home screen: the title to go on with, presented large, and the
//! shelves of what the media servers hold.
use super::{attention, follow, games, media, net, sign_out, this_tv, tr, with};
use crate::catalog::{self, Home};
use crate::draw::Band;

/// How many titles stand on a shelf made here.
const SHELF: usize = 12;

/// Draws the home: from the server's shelves, else from its catalogue.
pub(super) async fn show(shown: u32, server: String, credential: Option<String>) {
    let credential = credential.as_deref();
    this_tv::ask_who(&server, credential).await;
    if !load(shown, &server, credential).await {
        from_catalogue(shown, &server, credential).await;
    }
}

/// Draws the home from the server's own answer. `false` when the server has
/// no such answer, or nothing on its shelves.
async fn load(shown: u32, server: &str, credential: Option<&str>) -> bool {
    let url = format!("{server}/api/v1/media/home");
    let home = match net::json::<Home>("GET", &url, None, credential).await {
        Ok(home) => home,
        Err(failure @ net::Failure::NoAnswer(_)) => {
            with(|app| {
                if app.shown == shown && !app.stays() {
                    super::failure::screen(app, &failure);
                }
            });
            return true;
        }
        Err(_) => return false,
    };
    let bands = catalog::home(&home, tr());
    if bands.is_empty() {
        return false;
    }
    let returning = with(|app| {
        (app.shown == shown).then(|| {
            app.libraries = catalog::libraries(&home);
            app.nothing_to_watch = false;
            app.recalled || app.restore.is_some()
        })
    });
    let Some(returning) = returning.flatten() else {
        return true;
    };
    // The first time, what is known is drawn at once. Later the screen
    // already shows all of it, and changes only once.
    if !returning {
        draw(shown, bands.clone(), None);
    }
    let offered = (follow::offered(), games::offered());
    let needed = attention::home_row(shown, server, credential).await;
    let asked = follow::home_row(shown, server, credential).await;
    let (played, playing) = games::home_rows(shown, server, credential).await;
    if returning
        || needed.is_some()
        || asked.is_some()
        || played.is_some()
        || playing.is_some()
        || offered != (follow::offered(), games::offered())
    {
        let mut bands = bands;
        bands.extend(playing);
        // What goes on, watched or played, then what was asked for.
        let at = catalog::after_begun(&bands);
        let came: Vec<Band> = needed.into_iter().chain(played).chain(asked).collect();
        let rows = came.len();
        bands.splice(at..at, came);
        draw(shown, bands, (!returning).then_some((at, rows)));
    }
    with(|app| {
        if app.shown == shown {
            follow::announce(app);
        }
    });
    true
}

/// Draws the home of a server without shelves, from the catalogue every
/// server has: its libraries and their first titles. When there is no
/// library for this person, one sentence says so, over what else there is to
/// do here.
async fn from_catalogue(shown: u32, server: &str, credential: Option<&str>) {
    let current = || with(|app| app.shown == shown) == Some(true);
    let mut refused = false;
    let catalogue = match media::catalogue(server, credential).await {
        Ok(catalogue) => catalogue,
        // None there, or not for this account.
        Err(net::Failure::Status(status @ (403 | 404 | 422), _)) => {
            refused = status == 403;
            media::nothing()
        }
        Err(failure) => {
            let sign_in = with(|app| {
                if app.shown != shown {
                    return false;
                }
                if matches!(failure, net::Failure::Status(401, _)) {
                    sign_out(app, server);
                    return true;
                }
                if !app.stays() {
                    super::failure::screen(app, &failure);
                }
                false
            });
            if sign_in == Some(true) {
                super::show();
            }
            return;
        }
    };
    let house = media::shelves(server, &catalogue, SHELF, credential).await;
    if !current() {
        return;
    }
    let libraries = catalog::libraries(&house);
    let mut bands = catalog::plain_home(&house, tr());
    if bands.is_empty() {
        // Libraries this server lists no titles of, or why it lists none.
        bands = media::listed(catalogue);
    }
    if bands.is_empty() {
        bands.push(catalog::nothing_to_watch(refused, tr()));
    }
    let needed = attention::home_row(shown, server, credential).await;
    let asked = follow::home_row(shown, server, credential).await;
    let (played, playing) = games::home_rows(shown, server, credential).await;
    if let Some(row) = needed {
        bands.insert(0, row);
    }
    bands.extend(played.into_iter().chain(asked).chain(playing));
    with(|app| {
        if app.shown == shown {
            // A media server that does not answer now may have some.
            app.nothing_to_watch =
                libraries.is_empty() && house.sources.iter().all(|asked| asked.error.is_none());
            app.libraries = libraries;
            app.landed(bands);
            follow::announce(app);
        }
    });
}

/// Draws the home, where some rows may have come between those on the screen:
/// where, and how many.
fn draw(shown: u32, bands: Vec<Band>, came: Option<(usize, usize)>) {
    with(|app| {
        if app.shown != shown {
            return;
        }
        // Focus stays on what it was on: the bar of places is row 0.
        let came = came.filter(|(_, rows)| *rows > 0);
        if let (Some((at, rows)), Some(mut here)) = (came, app.focus.position()) {
            if here.row > at {
                here.row += rows;
                app.restore = Some(here);
            }
        }
        app.landed(bands);
    });
}
