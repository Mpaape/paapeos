//! The home screen: the title to go on with, presented large, and the
//! shelves of what the media servers hold.
use super::{follow, games, message, net, tr, with};
use crate::catalog::{self, Home};
use crate::draw::Band;

/// Draws the home from the server's own answer. `false` when the server has
/// no such answer, or no media: the home is then drawn as before.
pub(super) async fn load(shown: u32, server: &str, credential: Option<&str>) -> bool {
    let url = format!("{server}/api/v1/media/home");
    let home = match net::json::<Home>("GET", &url, None, credential).await {
        Ok(home) => home,
        Err(failure @ net::Failure::NoAnswer(_)) => {
            with(|app| {
                if app.shown == shown && !app.stays() {
                    let (text, detail) = failure.words();
                    app.arrived(vec![message(server, &text, detail, true)]);
                    app.say("");
                }
            });
            return true;
        }
        Err(_) => {
            // The bar still says whether there are games.
            games::look(server, credential).await;
            return false;
        }
    };
    let bands = catalog::home(&home, tr);
    let returning = with(|app| {
        (app.shown == shown).then(|| {
            app.libraries = catalog::libraries(&home);
            app.recalled || app.restore.is_some()
        })
    });
    let Some(returning) = returning.flatten() else {
        return true;
    };
    if bands.is_empty() {
        // The bar still says whether requests can be followed, and whether
        // there are games.
        follow::home_row(shown, server, credential).await;
        games::look(server, credential).await;
        return false;
    }
    // The first time, what is known is drawn at once. Later the screen
    // already shows all of it, and changes only once.
    if !returning {
        draw(shown, bands.clone(), None);
    }
    let offered = (follow::offered(), games::offered());
    let asked = follow::home_row(shown, server, credential).await;
    let playing = games::home_row(server, credential).await;
    if returning
        || asked.is_some()
        || playing.is_some()
        || offered != (follow::offered(), games::offered())
    {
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
