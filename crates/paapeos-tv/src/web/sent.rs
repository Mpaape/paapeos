//! Asking the server what was sent here to be played, while nothing plays,
//! and what became of it. The server never calls a television: it has no
//! address to be called at. The rules are [`crate::sent`].
use super::media::segment;
use super::{games, js, net, show as show_again, tr, with, App, MediaTarget, Place};
use crate::games::{self as playing, Play};
use crate::nav::Back;
use crate::sent as rules;
use paapeos_core::games::{SentAnswer, SentGame, SentView};
use std::cell::{Cell, RefCell};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

thread_local! {
    /// The game somebody here said yes to, until it is said whether it
    /// opened, and the place it is opened from.
    static UNDERWAY: RefCell<Option<(String, u32)>> = const { RefCell::new(None) };
    /// What the server was not told yet.
    static OWED: RefCell<Option<(String, SentAnswer)>> = const { RefCell::new(None) };
    /// The server knows this session for a television's.
    static KNOWN: Cell<bool> = const { Cell::new(false) };
}

/// Another account answers for itself.
pub(super) fn forget() {
    UNDERWAY.set(None);
    OWED.set(None);
    KNOWN.set(false);
}

/// Asks once before the games are read: the server learns by it that this is
/// a television, and then gives each game its page in the library instead of
/// the page that sends it to a television.
pub(super) async fn known(server: &str, credential: Option<&str>) {
    if credential.is_none() || KNOWN.get() {
        return;
    }
    let url = format!("{server}/api/v1/games/sent");
    // What waits is asked about by `listen`. When the server fails, again
    // before the next games.
    if let Ok((..=499, _)) = net::text("GET", &url, None, credential, None).await {
        KNOWN.set(true);
    }
}

/// Whether somebody may be asked something on the place on the screen:
/// nothing plays, opens or is typed there, and it is in sight.
fn free(app: &App) -> bool {
    let place = matches!(
        app.history.current(),
        Place::Home
            | Place::ThisTv
            | Place::Search
            | Place::Requests
            | Place::Games
            | Place::Title { .. }
            | Place::Details(_)
            | Place::Sent(_)
    ) || matches!(app.history.current(), Place::Media(target)
        if !matches!(target, MediaTarget::Film { .. } | MediaTarget::Here { .. }));
    let typing = app
        .document
        .active_element()
        .is_some_and(|at| at.is_instance_of::<web_sys::HtmlInputElement>());
    // Behind another application the page is hidden, and says so.
    let hidden = js::global(&["document", "hidden"]).and_then(|hidden| hidden.as_bool());
    place && !typing && !app.waiting && hidden != Some(true)
}

/// The server and the credential to ask it with, once this television signed
/// in: only its own session is sent anything.
fn house() -> Option<(String, String)> {
    with(|app| {
        Some((
            app.settings.server.clone()?,
            app.settings.credential.clone()?,
        ))
    })
    .flatten()
}

/// Asks for as long as the application is open.
pub(super) async fn listen() {
    let mut wait = rules::LOOK_MS;
    loop {
        js::sleep(wait).await;
        wait = rules::LOOK_MS;
        left();
        settle().await;
        let Some((server, credential)) = house().filter(|_| with(|app| free(app)) == Some(true))
        else {
            continue;
        };
        let url = format!("{server}/api/v1/games/sent");
        match net::text("GET", &url, None, Some(&credential), None).await {
            Ok((200, body)) => {
                if let Ok(view) = serde_json::from_str::<SentView>(&body) {
                    arrived(view.sent);
                }
            }
            Ok((403..=405, _)) => {
                arrived(None);
                wait = rules::SELDOM_MS;
            }
            _ => {}
        }
    }
}

/// What waits now: a question to open, to change or to close.
fn arrived(sent: Option<SentGame>) {
    // One of a kind this build does not know is asked about by nobody.
    let sent = sent.filter(|sent| rules::play(sent).is_some());
    let changed = with(|app| {
        if !free(app) {
            return false;
        }
        let asking = match app.history.current() {
            Place::Sent(asking) => Some(asking.id.clone()),
            _ => None,
        };
        if asking == sent.as_ref().map(|sent| sent.id.clone()) {
            return false;
        }
        let replaces = asking.is_some();
        if replaces {
            close(app);
        }
        if let Some(sent) = sent {
            let at = app.restore.take().unwrap_or_else(|| app.focus.on_place());
            // The question that is replaced has the screen under it already.
            if !replaces {
                behind(app);
            }
            app.history.open(Place::Sent(sent), at);
        }
        true
    });
    if changed == Some(true) {
        show_again();
    }
}

/// Goes back to where the question came over.
fn close(app: &mut App) {
    if let Back::Returned(at) = app.history.back() {
        app.restore = Some(at);
    }
}

/// Keeps a still picture of the screen under the question, with no ids: what
/// is on it takes no focus.
fn behind(app: &App) {
    let (Some(under), Some(bands)) = (app.element("under"), app.element("bands")) else {
        return;
    };
    under.set_inner_html("");
    let Ok(copy) = bands.clone_node_with_deep(true) else {
        return;
    };
    if let Some(copy) = copy.dyn_ref::<web_sys::Element>() {
        let _ = copy.remove_attribute("id");
        while let Ok(Some(named)) = copy.query_selector("[id]") {
            let _ = named.class_list().remove_1("focus");
            let _ = named.remove_attribute("id");
        }
    }
    let _ = under.append_child(&copy);
}

/// Draws the question.
pub(super) fn show(app: &mut App, sent: &SentGame) {
    app.title = String::new();
    app.say("");
    app.put(vec![rules::question(sent, tr())], true, true);
}

/// The person left the question with return, or chose not now.
pub(super) fn declined() {
    let asked = with(|app| match app.history.current() {
        Place::Sent(sent) => Some(sent.id.clone()),
        _ => None,
    });
    if let Some(id) = asked.flatten() {
        report(id, SentAnswer::NotNow);
    }
}

/// Somebody chose to play it: the server is told first, so that what nobody
/// waits for any more does not open.
pub(super) fn chosen() {
    let asked = with(|app| match app.history.current() {
        Place::Sent(sent) if !app.waiting => {
            let sent = sent.clone();
            app.waiting = true;
            app.say(tr().opening);
            Some(sent)
        }
        _ => None,
    });
    let (Some(sent), Some((server, credential))) = (asked.flatten(), house()) else {
        return;
    };
    spawn_local(async move {
        let taken = tell(&server, &credential, &sent.id, SentAnswer::Play).await;
        let mut play = rules::play(&sent);
        if let (Ok(true), Some(Play::Computer(computer))) = (&taken, &play) {
            // As it is now, and whether it may be woken from here.
            if let Ok(view) = games::computers(&server, Some(&credential)).await {
                play = Some(Play::Computer(playing::now(&view, computer.clone())));
            }
        }
        let still = with(|app| {
            app.waiting = false;
            let still = matches!(app.history.current(), Place::Sent(here) if here.id == sent.id);
            if still {
                close(app);
            }
            still
        });
        let taken = match taken {
            Ok(taken) => taken,
            Err(failure) => {
                if still == Some(true) {
                    show_again();
                    with(|app| app.say(&super::failure::line("games", &failure)));
                }
                return;
            }
        };
        if still != Some(true) {
            if taken {
                report(sent.id, SentAnswer::NotOpened);
            }
            return;
        }
        match play.filter(|_| taken) {
            Some(Play::Computer(computer)) => {
                let shown = with(|app| {
                    let at = app.restore.take().unwrap_or_default();
                    app.history.open(Place::Play(computer), at);
                    app.shown + 1
                });
                // Before it is shown: its first step may be its last.
                UNDERWAY.set(shown.map(|shown| (sent.id, shown)));
                show_again();
            }
            Some(Play::Title(title)) => {
                show_again();
                let (opened, said) = games::opened_title(&title);
                with(|app| app.say(&said));
                let answer = if opened {
                    SentAnswer::Opened
                } else {
                    SentAnswer::NotOpened
                };
                report(sent.id, answer);
            }
            _ => {
                show_again();
                with(|app| app.say(tr().it_no_longer_waits));
            }
        }
    });
}

/// The last step of the place `shown` was drawn: the server is told, when a
/// game sent here was behind it.
pub(super) fn ended(shown: u32, opened: bool) {
    let id = UNDERWAY.with(|underway| {
        let mut underway = underway.borrow_mut();
        underway.take_if(|(_, of)| *of == shown).map(|(id, _)| id)
    });
    if let Some(id) = id {
        let answer = if opened {
            SentAnswer::Opened
        } else {
            SentAnswer::NotOpened
        };
        report(id, answer);
    }
}

/// The person left while the game was still being opened.
fn left() {
    let here = with(|app| app.shown);
    let underway = UNDERWAY.with(|underway| underway.borrow().as_ref().map(|(_, shown)| *shown));
    if let (Some(here), Some(shown)) = (here, underway) {
        if here != shown {
            ended(shown, false);
        }
    }
}

fn report(id: String, answer: SentAnswer) {
    OWED.set(Some((id, answer)));
    spawn_local(settle());
}

/// Tells the server what it was not told yet; again later when it does not
/// answer now, as when the page stopped behind the application it opened.
async fn settle() {
    let Some((server, credential)) = house() else {
        return;
    };
    let Some((id, answer)) = OWED.take() else {
        return;
    };
    if tell(&server, &credential, &id, answer).await.is_err() {
        OWED.with(|owed| {
            owed.borrow_mut().get_or_insert((id, answer));
        });
    }
}

/// Whether the server took the answer: `false` when the game no longer waits
/// for one.
async fn tell(
    server: &str,
    credential: &str,
    id: &str,
    answer: SentAnswer,
) -> Result<bool, net::Failure> {
    let url = format!("{server}/api/v1/games/sent/{}", segment(id));
    let body = serde_json::json!({ "answer": answer }).to_string();
    let (status, body) = net::text("POST", &url, Some(&body), Some(credential), None).await?;
    match status {
        200..=299 => Ok(true),
        400..=499 => Ok(false),
        _ => Err(net::Failure::Status(status, body)),
    }
}
