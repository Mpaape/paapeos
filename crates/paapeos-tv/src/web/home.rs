//! The home screen: the title to go on with, presented large, and the
//! shelves of what the media servers hold.
use super::{follow, games, media, net, sign_out, this_tv, tr, trouble, with};
use crate::catalog::{self, Home};
use crate::draw::Band;
use crate::nav::Entry;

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
                    app.arrived(vec![trouble(&failure)]);
                    app.say("");
                }
            });
            return true;
        }
        Err(_) => return false,
    };
    let bands = catalog::home(&home, tr);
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
    if bands.is_empty() {
        // The bar still says whether requests can be followed.
        follow::home_row(shown, server, credential).await;
        return false;
    }
    // The first time, what is known is drawn at once. Later the screen
    // already shows all of it, and changes only once.
    if !returning {
        draw(shown, bands.clone(), None);
    }
    let offered = follow::offered();
    let asked = follow::home_row(shown, server, credential).await;
    let playing = games::home_row(server, credential).await;
    // A server with no games for this account takes them out of the bar.
    let hidden = with(|app| !app.account.may_open(Entry::Games)) == Some(true);
    if returning || asked.is_some() || playing.is_some() || hidden || offered != follow::offered() {
        let mut bands = bands;
        bands.extend(playing);
        let at = asked.map(|row| {
            let at = catalog::after_begun(&bands);
            bands.insert(at, row);
            at
        });
        draw(shown, bands, at.filter(|_| !returning));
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
    let catalogue = match media::catalogue(server, credential).await {
        Ok(catalogue) => catalogue,
        // None there, or not for this account.
        Err(net::Failure::Status(403 | 404 | 422, _)) => media::nothing(),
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
                    app.arrived(vec![trouble(&failure)]);
                    app.say("");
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
    let mut bands = catalog::plain_home(&house, tr);
    if bands.is_empty() {
        // Libraries this server lists no titles of, or why it lists none.
        bands = media::listed(catalogue);
    }
    if bands.is_empty() {
        bands.push(catalog::nothing_to_watch(tr));
    }
    bands.extend(follow::home_row(shown, server, credential).await);
    bands.extend(games::home_row(server, credential).await);
    with(|app| {
        if app.shown == shown {
            // A media server that does not answer now may have some.
            app.nothing_to_watch =
                libraries.is_empty() && house.sources.iter().all(|asked| asked.error.is_none());
            app.libraries = libraries;
            app.landed(bands);
        }
    });
}

/// Draws the home, where a row may have come between those on the screen.
fn draw(shown: u32, bands: Vec<Band>, came_at: Option<usize>) {
    with(|app| {
        if app.shown != shown {
            return;
        }
        // Focus stays on what it was on: the bar of places is row 0.
        if let (Some(at), Some(mut here)) = (came_at, app.focus.position()) {
            if here.row > at {
                here.row += 1;
                app.restore = Some(here);
            }
        }
        app.landed(bands);
    });
}
