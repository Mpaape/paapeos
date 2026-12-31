//! Writing the address of the house on the television, trying it, and keeping
//! it in the page's own storage. What the place holds is [`crate::house`].
use super::requests::{field, first, put_field};
use super::{
    follow, games, js, menu, net, requests, show as show_again, tr, with, Account, App, History,
    Leads, Place, Position, Shape,
};
use crate::house::{self as rules, Kind, Refusal};
use crate::nav::Whoami;
use std::cell::RefCell;
use wasm_bindgen_futures::spawn_local;

/// Where the page keeps the address written here.
const HOUSE_KEY: &str = "paapeos-tv-house";

thread_local! {
    /// What is written, and why the last address was not used.
    static WRITTEN: RefCell<(String, Option<(Refusal, String)>)> =
        const { RefCell::new((String::new(), None)) };
}

fn kind() -> Kind {
    if js::android_bridge().is_some() {
        Kind::Android
    } else if js::global(&["tizen"]).is_some() {
        Kind::Tizen
    } else {
        Kind::Browser
    }
}

/// The address written here before.
pub(super) fn stored() -> Option<String> {
    let storage = web_sys::window()?.local_storage().ok()??;
    rules::written(&storage.get_item(HOUSE_KEY).ok()??)
}

fn keep(server: &str) {
    if let Some(storage) = web_sys::window()
        .and_then(|window| window.local_storage().ok())
        .flatten()
    {
        let _ = storage.set_item(HOUSE_KEY, server);
    }
}

/// Draws the place: with the address in use, when there is one to change.
pub(super) fn show(app: &mut App) {
    app.title = String::new();
    app.say("");
    let address = app.settings.server.clone();
    WRITTEN.set((address.unwrap_or_else(|| rules::SECURE.to_owned()), None));
    draw(app, true);
    if let Some(row) = first(app, Shape::Letters) {
        app.focus.go(Position { row, column: 0 });
        app.show_focus();
    }
}

fn draw(app: &mut App, fresh: bool) {
    let (address, refused) = WRITTEN.with_borrow(Clone::clone);
    let refused = refused.as_ref().map(|(why, at)| (*why, at.as_str()));
    app.put(rules::place(kind(), refused, tr()), fresh, true);
    put_field(
        app,
        "url",
        tr().where_is_your_house,
        rules::SECURE,
        &address,
    );
}

/// A key of the place was chosen: it only writes.
pub(super) fn write(key: &Leads) {
    with(|app| {
        let Some(address) = WRITTEN.with_borrow(|(address, _)| rules::typed(address, key)) else {
            return;
        };
        WRITTEN.set((address, None));
        app.say("");
        draw(app, false);
    });
}

/// What was written in the field is tried.
pub(super) fn submit() {
    with(|app| {
        if let Some(input) = field(app) {
            WRITTEN.with_borrow_mut(|written| written.0 = input.value());
            let _ = input.blur();
        }
    });
    connect();
}

/// Tries the address that is written, and goes to the house there.
pub(super) fn connect() {
    let text = WRITTEN.with_borrow(|(address, _)| address.clone());
    let Some(server) = rules::written(&text) else {
        with(|app| refuse(app, Refusal::NoAddress, text));
        return;
    };
    let shown = with(|app| {
        app.shown += 1;
        app.wait(tr().looking_for_the_house);
        app.shown
    });
    let Some(shown) = shown else { return };
    spawn_local(async move {
        let found = ask(&server).await;
        let moved = with(|app| {
            if app.shown != shown {
                return false;
            }
            app.mark("busy", false);
            app.say("");
            match found {
                Ok(who) => {
                    adopt(app, server, who);
                    true
                }
                Err(why) => {
                    refuse(app, why, server);
                    false
                }
            }
        });
        if moved == Some(true) {
            if let Some((server, credential)) = with(|app| {
                app.settings
                    .server
                    .clone()
                    .map(|server| (server, app.settings.credential.clone()))
            })
            .flatten()
            {
                menu::refresh(server, credential);
            }
            show_again();
        }
    });
}

fn refuse(app: &mut App, why: Refusal, address: String) {
    WRITTEN.with_borrow_mut(|written| written.1 = Some((why, address)));
    draw(app, false);
}

/// Whether a paapeOS answers at `server`, and who is signed in there.
async fn ask(server: &str) -> Result<Whoami, Refusal> {
    let refused = |failure| match failure {
        net::Failure::NoAnswer(_) => Refusal::NoAnswer,
        _ => Refusal::NotPaapeos,
    };
    let url = format!("{server}/healthz");
    let (status, body) = net::text("GET", &url, None, None, None)
        .await
        .map_err(refused)?;
    if !rules::alive(status, &body) {
        return Err(Refusal::NotPaapeos);
    }
    let token = super::stored_credential(server);
    let url = format!("{server}/api/v1/whoami");
    let (status, body) = net::text("GET", &url, None, token.as_deref(), None)
        .await
        .map_err(refused)?;
    rules::recognised(status, &body).ok_or(Refusal::NotPaapeos)
}

/// The house at `server` is this television's from now on. Nothing of the
/// one before is left on the screen; its credential stays in its own drawer
/// and is sent to nobody else.
fn adopt(app: &mut App, server: String, who: Whoami) {
    keep(&server);
    let nobody = who.nobody();
    app.settings.credential = super::stored_credential(&server);
    app.settings.server = Some(server);
    app.settings.server_error = None;
    app.settings.chosen_here = true;
    app.account = Account::default();
    app.account.signed_in_as(who);
    follow::forget();
    requests::forget();
    games::forget();
    app.query.clear();
    app.within = None;
    app.libraries.clear();
    app.kept.clear();
    app.nothing_to_watch = false;
    app.restore = None;
    app.history = History::new(Place::Home);
    if nobody {
        app.settings.credential = None;
        app.history.open(Place::SignIn, Position::default());
    }
}
