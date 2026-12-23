//! What was asked for and is on its way: the place, the row of the home and
//! the notice when something arrives. And the subtitles on a title's page.
//! What is shown of the server's answers is decided in [`crate::follow`].
use super::media::segment;
use super::{back, js, net, no_house, show as show_again, sign_out, tr, with, App, Ask};
use crate::draw::Band;
use crate::follow::{self as rules, Following, Listing, Work};
use crate::nav::Entry;
use std::cell::{Cell, RefCell};
use wasm_bindgen_futures::spawn_local;

/// Whether the bar of places offers the entry, once the server has shown
/// that it follows requests.
pub(super) const OFFERED: bool = true;

/// How often the place asks again.
const AGAIN_MS: i32 = 20_000;

/// How often a title's page asks how a search for a subtitle goes, and how
/// many times: a little longer than the two minutes the server gives one, so
/// that its last word is heard.
const SUBTITLE_MS: i32 = 10_000;
const SUBTITLE_TRIES: u32 = 15;

/// Where the television remembers which requests had arrived.
const SEEN_KEY: &str = "paapeos-tv-arrived";

thread_local! {
    /// The server answered the route.
    static ANSWERS: Cell<bool> = const { Cell::new(false) };
    /// What arrived while the application was open: it comes first.
    static FRESH: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// What is still to be said of an arrival.
    static NOTICE: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The subtitles of the title on the screen.
    static SUBTITLES: RefCell<Option<Subtitling>> = const { RefCell::new(None) };
}

/// Whether the entry and the row are there.
pub(super) fn offered() -> bool {
    OFFERED && ANSWERS.get()
}

/// Another account has other requests.
pub(super) fn forget() {
    ANSWERS.set(false);
    FRESH.with_borrow_mut(Vec::clear);
    NOTICE.set(None);
    SUBTITLES.set(None);
}

/// Says what arrived, once the screen that goes with it is drawn.
pub(super) fn announce(app: &mut App) {
    if let Some(words) = NOTICE.take() {
        app.say(&words);
    }
}

async fn ask(server: &str, credential: Option<&str>) -> Result<Following, net::Failure> {
    let url = format!("{server}/api/v1/media/requests");
    let answer = net::json::<Following>("GET", &url, None, credential).await;
    answer.map(|following| following.to_come(&today()))
}

/// Today, as the server writes a day.
pub(super) fn today() -> String {
    let now = String::from(js_sys::Date::new_0().to_iso_string());
    now.chars().take(10).collect()
}

/// Takes an answer: what is new in it is remembered and told.
fn take(server: &str, following: &Following) {
    ANSWERS.set(true);
    let storage = web_sys::window().and_then(|window| window.local_storage().ok().flatten());
    let key = format!("{SEEN_KEY}:{server}");
    let remembered: Option<Vec<String>> = storage
        .as_ref()
        .and_then(|storage| storage.get_item(&key).ok().flatten())
        .and_then(|kept| serde_json::from_str(&kept).ok());
    let (fresh, kept) = rules::news(following, remembered.as_deref());
    if let (Some(storage), Ok(kept)) = (storage, serde_json::to_string(&kept)) {
        let _ = storage.set_item(&key, &kept);
    }
    let first = following.items.iter().find(|item| fresh.contains(&item.id));
    if let Some(item) = first {
        NOTICE.set(Some(rules::available(&item.title, tr())));
    }
    FRESH.with_borrow_mut(|known| known.extend(fresh));
}

/// Whether a failure says that the server does not show requests to this
/// television: it has no such route, or not for this account.
fn not_there(failure: &net::Failure) -> bool {
    matches!(failure, net::Failure::Status(403 | 404, _))
}

/// The row of the home screen; `None` when there is nothing to show. An
/// answer that comes once the home was left is dropped: the bar on the screen
/// is another place's, and may not get an entry that was not drawn in it.
pub(super) async fn home_row(shown: u32, server: &str, credential: Option<&str>) -> Option<Band> {
    let answer = ask(server, credential).await;
    if with(|app| app.shown != shown) != Some(false) {
        return None;
    }
    match answer {
        Ok(following) => {
            take(server, &following);
            FRESH.with_borrow(|fresh| rules::home_row(&following, fresh, tr()))
        }
        Err(failure) => {
            if not_there(&failure) {
                ANSWERS.set(false);
            }
            None
        }
    }
}

/// Draws the place as it was last seen, and follows what it shows.
pub(super) fn show(app: &mut App) -> Option<Ask> {
    app.title = tr().requests.to_owned();
    let Some(server) = app.settings.server.clone() else {
        app.put(vec![no_house()], true, true);
        return None;
    };
    if app.recall() {
        app.say("");
    } else {
        app.wait(tr().opening);
    }
    let credential = app.settings.credential.clone();
    Some(Ask::Work(Box::pin(watch(app.shown, server, credential))))
}

enum Next {
    Wait,
    Back,
    SignIn,
    Stop,
}

/// Asks again for as long as the place is on the screen.
async fn watch(shown: u32, server: String, credential: Option<String>) {
    loop {
        let answer = ask(&server, credential.as_deref()).await;
        let next = with(|app| {
            if app.shown != shown {
                return Next::Stop;
            }
            match answer {
                Ok(following) => {
                    take(&server, &following);
                    let bands = FRESH.with_borrow(|fresh| rules::place(&following, fresh, tr()));
                    draw(app, bands);
                    announce(app);
                    Next::Wait
                }
                Err(net::Failure::Status(401, _)) => {
                    sign_out(app, &server);
                    Next::SignIn
                }
                Err(failure) if not_there(&failure) => {
                    ANSWERS.set(false);
                    app.account.refuse(Entry::Requests);
                    Next::Back
                }
                Err(failure) => {
                    // What is on the screen stays, and the last line says how
                    // old it is; with nothing on it, why, and the screen of
                    // the failure asks again by itself.
                    if app.drawn != app.shown {
                        super::failure::screen(app, &failure);
                        return Next::Stop;
                    }
                    app.recalled = true;
                    app.stays();
                    Next::Wait
                }
            }
        });
        match next {
            Some(Next::Wait) => js::sleep(AGAIN_MS).await,
            Some(Next::Back) => return back(),
            Some(Next::SignIn) => return show_again(),
            Some(Next::Stop) | None => return,
        }
        if with(|app| app.shown != shown) != Some(false) {
            return;
        }
    }
}

/// Draws the cards. Focus stays on the request it was on, wherever its card
/// went.
fn draw(app: &mut App, bands: Vec<Band>) {
    let on = app
        .focus
        .position()
        .filter(|_| app.drawn == app.shown)
        .and_then(|at| request_of(app.bands.get(at.row)?.items().get(at.column)?));
    app.landed(bands);
    // By what identifies it: a film and a series may share a title.
    let Some(id) = on else { return };
    let card = app
        .bands
        .iter()
        .position(|band| band.items().first().and_then(request_of).as_ref() == Some(&id));
    if let Some(row) = card {
        app.focus.go(crate::focus::Position { row, column: 0 });
        app.show_focus();
    }
}

/// The request a card is of.
fn request_of(item: &crate::page::Item) -> Option<String> {
    let id = &item.standing.as_ref()?.id;
    (!id.is_empty()).then(|| id.clone())
}

/// The subtitles of the title on the screen, with the page they are under.
struct Subtitling {
    shown: u32,
    server: String,
    credential: Option<String>,
    work: Work,
    listing: Listing,
    page: Vec<Band>,
    polling: bool,
    /// How many more times the search is asked about.
    tries: u32,
}

fn subtitling<R>(shown: u32, work: impl FnOnce(&mut Subtitling) -> R) -> Option<R> {
    SUBTITLES.with_borrow_mut(|state| state.as_mut().filter(|s| s.shown == shown).map(work))
}

async fn listing(
    server: &str,
    credential: Option<&str>,
    work: &Work,
) -> Result<Listing, net::Failure> {
    let url = format!("{server}/api/v1/media/subtitles?{}", work.query());
    net::json("GET", &url, None, credential).await
}

/// Puts under a title's page what its subtitle manager says of it; the page
/// alone when there is no manager, or it does not know the title.
pub(super) async fn subtitles(
    shown: u32,
    server: String,
    credential: Option<String>,
    work: Work,
    page: Vec<Band>,
) {
    let listing = listing(&server, credential.as_deref(), &work)
        .await
        .unwrap_or_default();
    if with(|app| app.shown != shown) != Some(false) {
        return;
    }
    let searching = listing.searching();
    SUBTITLES.set(Some(Subtitling {
        shown,
        server,
        credential,
        work,
        listing,
        page,
        polling: false,
        tries: SUBTITLE_TRIES,
    }));
    redraw(shown);
    if searching {
        poll(shown).await;
    }
}

fn redraw(shown: u32) {
    let viewer = tr().code;
    let Some(bands) = subtitling(shown, |state| {
        let mut bands = state.page.clone();
        bands.extend(rules::subtitles(&state.listing, viewer, tr()));
        bands
    }) else {
        return;
    };
    with(|app| {
        if app.shown == shown {
            app.landed(bands);
        }
    });
}

/// Asks what became of a search, until it ends or its tries are over. Asking
/// for another language meanwhile gives it all of them again.
async fn poll(shown: u32) {
    // One at a time for a page.
    let Some(Some((server, credential, work))) = subtitling(shown, |state| {
        (!std::mem::replace(&mut state.polling, true)).then(|| {
            let (server, work) = (state.server.clone(), state.work.clone());
            (server, state.credential.clone(), work)
        })
    }) else {
        return;
    };
    while subtitling(shown, |state| {
        state.polling = state.tries > 0;
        state.tries = state.tries.saturating_sub(1);
        state.polling
    }) == Some(true)
    {
        js::sleep(SUBTITLE_MS).await;
        if with(|app| app.shown != shown) != Some(false) {
            return;
        }
        let Ok(answer) = listing(&server, credential.as_deref(), &work).await else {
            continue;
        };
        let searching = answer.searching();
        subtitling(shown, |state| {
            state.listing = answer;
            if !searching {
                state.tries = 0;
            }
        });
        redraw(shown);
    }
}

/// Asks a subtitle manager for a language of the title on the screen.
pub(super) fn ask_subtitle(source: String, language: String) {
    let Some(shown) = with(|app| app.shown) else {
        return;
    };
    let Some(Some((url, body, credential, before))) = subtitling(shown, |state| {
        let asked = state.listing.known().is_some_and(|known| {
            known
                .asks
                .iter()
                .any(|ask| ask.code == language && ask.state == "searching")
        });
        (!asked).then(|| {
            let before = state.listing.clone();
            state.listing.began(&source, &language);
            state.tries = SUBTITLE_TRIES;
            let url = format!(
                "{}/api/v1/media/subtitles/{}",
                state.server,
                segment(&source)
            );
            let body = state.work.ask(&language);
            (url, body, state.credential.clone(), before)
        })
    }) else {
        return;
    };
    redraw(shown);
    spawn_local(async move {
        let answer = net::text("POST", &url, Some(&body), credential.as_deref(), None).await;
        let why = match answer {
            Ok((200..=299, _)) => {
                // An answer from before may have ended the tries.
                subtitling(shown, |state| state.tries = SUBTITLE_TRIES);
                return poll(shown).await;
            }
            Ok((status, body)) => net::Failure::Status(status, body),
            Err(failure) => failure,
        };
        let why = super::failure::line("subtitles", &why);
        // Not taken: the page goes back to what it said, then to what the
        // server says now, when it does.
        let Some((server, credential, work)) = subtitling(shown, |state| {
            state.listing = before;
            let (server, work) = (state.server.clone(), state.work.clone());
            (server, state.credential.clone(), work)
        }) else {
            return;
        };
        redraw(shown);
        if let Ok(answer) = listing(&server, credential.as_deref(), &work).await {
            subtitling(shown, |state| state.listing = answer);
            redraw(shown);
        }
        with(|app| {
            if app.shown == shown {
                app.say(&why);
            }
        });
    });
}
