//! The pictures of the titles on the screen, asked of the server in groups.
//!
//! An `<img>` that points at the server cannot work on a television: the
//! server's answers are private to the device's credential, and its
//! certificate may be the house's own (ADR 47). So pictures come as text,
//! through the same requests as everything else, and are set as `data:`
//! addresses.
use super::media::segment;
use super::{net, with, App};
use crate::catalog::{self, Pictures};
use crate::draw::{self, BACKDROP};
use crate::page::PictureRef;
use std::cell::RefCell;
use wasm_bindgen_futures::spawn_local;

/// How many pictures are remembered: a home full of shelves, or the longest
/// row of games with the favourites over it.
const KEPT: usize = 260;

/// A picture by its key, or that there is none.
type Known = (String, Option<String>);

thread_local! {
    static KNOWN: RefCell<Vec<Known>> = const { RefCell::new(Vec::new()) };
    static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Sets the pictures the screen needs, and asks for those not known yet.
pub(super) fn fill(app: &App) {
    let wanted = draw::pictures(&app.bands);
    let behind = wanted.first().filter(|(id, _)| id == BACKDROP);
    clear_backdrop(app, behind.map(|(_, picture)| picture.key()));
    let unknown: Vec<PictureRef> = wanted
        .into_iter()
        .filter(|(id, picture)| !set(app, id, picture))
        .map(|(_, picture)| picture)
        .filter(|picture| {
            ASKED.with_borrow_mut(|asked| {
                let key = picture.key();
                let new = !asked.contains(&key);
                if new {
                    asked.push(key);
                }
                new
            })
        })
        .collect();
    let Some(server) = app.settings.server.clone() else {
        return;
    };
    if !unknown.is_empty() {
        let credential = app.settings.credential.clone();
        spawn_local(ask(app.shown, server, credential, unknown));
    }
}

/// Takes the picture behind the screen away, unless it is `key`.
fn clear_backdrop(app: &App, key: Option<String>) {
    let Some(element) = app.element(BACKDROP) else {
        return;
    };
    if element.get_attribute("data-picture") == key {
        return;
    }
    let _ = element.class_list().remove_1("filled");
    let _ = element.style().remove_property("background-image");
    let _ = match key {
        Some(key) => element.set_attribute("data-picture", &key),
        None => element.remove_attribute("data-picture"),
    };
}

/// Sets a picture when it is known; `false` when it is not.
fn set(app: &App, id: &str, picture: &PictureRef) -> bool {
    KNOWN.with_borrow(|known| {
        let key = picture.key();
        let Some((_, address)) = known.iter().find(|(name, _)| *name == key) else {
            return false;
        };
        if let (Some(address), Some(element)) = (address, app.element(id)) {
            let _ = element.style().set_property("background-image", address);
            let _ = element.class_list().add_1("filled");
        }
        true
    })
}

fn keep(picture: &PictureRef, address: Option<String>) {
    KNOWN.with_borrow_mut(|known| {
        known.push((picture.key(), address));
        if known.len() > KEPT {
            known.remove(0);
        }
    });
}

/// Asks for pictures, group after group from the top of the screen, for as
/// long as the screen that needs them is there. The screen that came
/// meanwhile took those left out for asked: it looks again for its own.
async fn ask(shown: u32, server: String, credential: Option<String>, unknown: Vec<PictureRef>) {
    let mut gone = false;
    for group in catalog::groups(&unknown) {
        gone = gone || with(|app| app.shown != shown).unwrap_or(true);
        let answer = if gone {
            None
        } else {
            Some(fetch(&server, credential.as_deref(), &group).await)
        };
        ASKED.with_borrow_mut(|asked| {
            asked.retain(|key| !group.iter().any(|picture| picture.key() == *key));
        });
        match answer {
            Some(Ok(answer)) => {
                for picture in &group {
                    let found = answer
                        .pictures
                        .iter()
                        .find(|found| found.item == picture.item);
                    // Neither there nor missing: it is asked again another time.
                    if found.is_some() || answer.missing.contains(&picture.item) {
                        keep(picture, found.and_then(catalog::Picture::address));
                    }
                }
                with(|app| {
                    for (id, picture) in draw::pictures(&app.bands) {
                        if group.contains(&picture) {
                            set(app, &id, &picture);
                        }
                    }
                });
            }
            // The next group would wait as long for nothing.
            Some(Err(net::Failure::NoAnswer(_))) => gone = true,
            Some(Err(_)) | None => {}
        }
    }
    with(|app| {
        if app.shown != shown {
            fill(app);
        }
    });
}

async fn fetch(
    server: &str,
    credential: Option<&str>,
    group: &[PictureRef],
) -> Result<Pictures, net::Failure> {
    let first = &group[0];
    let items: Vec<String> = group.iter().map(|picture| segment(&picture.item)).collect();
    let url = if first.kind == "cover" {
        // The covers of a game library have one size.
        format!(
            "{server}/api/v1/games/{}/covers?ids={}",
            segment(&first.source),
            items.join(",")
        )
    } else {
        format!(
            "{server}/api/v1/media/catalog/{}/pictures?kind={}&width={}&items={}",
            segment(&first.source),
            first.kind,
            first.width,
            items.join(",")
        )
    };
    net::json("GET", &url, None, credential).await
}
