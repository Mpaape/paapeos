//! Hands a chosen film to the media server's own application and says what
//! happened (ADR 62). The rules are [`crate::watch`].
//!
//! The server is asked before the application is opened: a television stops
//! this page while another application is in front, and the server does the
//! waiting. What it found is asked when the page comes back.

use super::{js, media, net, probe, tr, with, App, Place};
use crate::draw::Band;
use crate::focus::Position;
use crate::media::Target;
use crate::nav::Back;
use crate::page::{Item, Part, Row, Shape};
use crate::watch::{
    self as rules, Catalogue, Mark, Memory, Plan, Players, Screen, State, Status, Why, Words,
};
use std::cell::{Cell, RefCell};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::Document;

/// Where the page keeps the request it is waiting to hear about.
const WATCH_KEY: &str = "paapeos-tv-watch";

/// How many times, a second apart, a server that still looks for the player
/// is asked again: more than it looks for, tells the player and waits for the
/// title on it.
const LOOKS: u32 = 50;

/// How long the reason a film plays here stays over it.
const SAID_MS: i32 = 8_000;

/// What a thing on the hand-over screen does.
#[derive(Clone)]
enum Choice {
    /// This television is that player.
    Player(String),
    Here,
    Return,
}

/// A film that is being handed over, or was.
#[derive(Clone)]
struct Handed {
    /// The place it belongs to.
    shown: u32,
    server: String,
    source: String,
    title: String,
    credential: Option<String>,
    /// The application's name.
    application: String,
}

thread_local! {
    /// What the server said of the applications, for one sign-in.
    static PLAYERS: RefCell<Option<(String, Players)>> = const { RefCell::new(None) };
    static HANDED: RefCell<Option<Handed>> = const { RefCell::new(None) };
    /// What the things on the screen do, row by row.
    static CHOICES: RefCell<Vec<Vec<Choice>>> = const { RefCell::new(Vec::new()) };
    /// Whether the film was chosen from its beginning. It stays for the
    /// place: the player chosen there afterwards starts it the same way.
    static AFRESH: Cell<bool> = const { Cell::new(false) };
    /// The player just chosen as this television, with its server and source:
    /// the next request names it. It is remembered only once it plays.
    static CHOSEN: RefCell<Option<(String, String, String)>> = const { RefCell::new(None) };
    /// Why the film about to play here does.
    static REASON: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The name of the source of the film being handed over, when its titles
    /// play only in its application: "Play here" is then not offered.
    static ONLY_THERE: RefCell<Option<String>> = const { RefCell::new(None) };
    /// What the server said of the sources, for one sign-in.
    static CATALOGUE: RefCell<Option<(String, Catalogue)>> = const { RefCell::new(None) };
    /// Counts the times the page came back, so only the last one is answered.
    static LOOKING: Cell<u32> = const { Cell::new(0) };
}

fn said((en, pt): Words) -> String {
    if tr("en", "pt") == "pt" {
        pt
    } else {
        en
    }
}

fn local() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

fn session() -> Option<web_sys::Storage> {
    web_sys::window()?.session_storage().ok().flatten()
}

fn current(shown: u32) -> bool {
    with(|app| app.shown == shown).unwrap_or(false)
}

/// Puts the hand-over screen, with `rows` of things to choose under it.
fn draw(app: &mut App, screen: &Screen, rows: Vec<(String, Vec<(Choice, Item)>)>) {
    if let Some(element) = app.element("handover") {
        element.set_inner_html(&rules::html(screen));
    }
    app.mark("handover", true);
    let mut choices = Vec::new();
    let bands = rows
        .into_iter()
        .map(|(title, row)| {
            let (row_choices, items) = row.into_iter().unzip();
            choices.push(row_choices);
            Band::Part(Part::Row(Row {
                title,
                note: None,
                shape: Shape::Panel,
                items,
            }))
        })
        .collect();
    CHOICES.with(|slot| *slot.borrow_mut() = choices);
    app.put(bands, true, true);
}

fn button(choice: Choice, label: &str) -> (Choice, Item) {
    let item = Item {
        title: label.to_owned(),
        ..Item::default()
    };
    (choice, item)
}

/// Play here and Return; Return first where the film already plays, or did,
/// so that the centre key does not start it twice. Return alone where the
/// film cannot play here.
fn ways(playing: bool) -> (String, Vec<(Choice, Item)>) {
    let mut ways = vec![
        button(Choice::Here, tr("Play here", "Reproduzir aqui")),
        button(Choice::Return, tr("Return", "Voltar")),
    ];
    if playing {
        ways.reverse();
    }
    if ONLY_THERE.with(|only| only.borrow().is_some()) {
        ways.retain(|(choice, _)| !matches!(choice, Choice::Here));
    }
    (String::new(), ways)
}

fn leave() -> String {
    tr(
        "Return cancels and stays in paapeOS",
        "Voltar cancela e fica no paapeOS",
    )
    .to_owned()
}

/// The screen while the film is on its way.
fn going(heading: String, title: &str, steps: Vec<(Mark, String)>) -> Screen {
    Screen {
        heading,
        title: title.to_owned(),
        steps,
        leave: leave(),
    }
}

/// The screen with one sentence and the two ways on.
fn told(app: &mut App, heading: String, title: &str, playing: bool) {
    let screen = Screen {
        heading,
        title: title.to_owned(),
        ..Screen::default()
    };
    draw(app, &screen, vec![ways(playing)]);
}

/// Says how the film that is about to be watched was chosen: from its
/// beginning, or from the point reached.
pub(super) fn chosen_afresh(afresh: bool) {
    AFRESH.with(|slot| slot.set(afresh));
}

/// The first thing the place shows, before anything is known.
pub(super) fn opening(app: &mut App, title: &str) {
    REASON.with(|reason| reason.borrow_mut().take());
    HANDED.with(|handed| handed.borrow_mut().take());
    app.say("");
    let steps = vec![(
        Mark::Doing,
        tr("Asking the server", "Consultando o servidor").to_owned(),
    )];
    let screen = going(tr("Opening…", "Abrindo…").to_owned(), title, steps);
    draw(app, &screen, Vec::new());
}

/// What is on the screen while the player inside paapeOS gets the film
/// ready: why it is this one, when nobody chose it.
pub(super) fn preparing(app: &mut App, title: &str) {
    let heading = REASON
        .with(|reason| reason.borrow().clone())
        .unwrap_or_else(|| tr("Getting the film ready…", "Preparando o filme…").to_owned());
    app.say("");
    let screen = Screen {
        heading,
        title: title.to_owned(),
        ..Screen::default()
    };
    draw(app, &screen, Vec::new());
    // Only return is taken until the film moves.
    app.waiting = true;
    app.mark("busy", true);
}

/// Says over the film why it plays here, for a while.
pub(super) fn said_over_the_film(app: &mut App) {
    let Some(reason) = REASON.with(|reason| reason.borrow_mut().take()) else {
        return;
    };
    app.say(&reason);
    let shown = app.shown;
    spawn_local(async move {
        js::sleep(SAID_MS).await;
        with(|app| {
            if app.shown == shown {
                app.say("");
            }
        });
    });
}

/// Why the film did not play here either, after why it was tried here.
pub(super) fn with_reason(why: String) -> String {
    match REASON.with(|reason| reason.borrow_mut().take()) {
        Some(reason) => format!("{reason} {why}"),
        None => why,
    }
}

/// The film was not handed over: it plays here, or, where it cannot, the
/// screen says so. `application` is empty when nothing named it.
fn instead(shown: u32, title: &str, why: &Why, application: &str) {
    let Some(source) = ONLY_THERE.with(|only| only.borrow().clone()) else {
        return play_here(shown, Some(said(rules::why_words(why, application))));
    };
    let application = if application.is_empty() {
        &source
    } else {
        application
    };
    let heading = said(rules::elsewhere_words(why, application));
    // Nothing was handed over: coming back to the front says nothing more.
    HANDED.with(|handed| handed.borrow_mut().take());
    with(|app| {
        if app.shown == shown {
            told(app, heading, title, false);
        }
    });
}

/// Takes the place of watching for the one of playing here, so that return
/// leads to where the film was chosen.
fn play_here(shown: u32, reason: Option<String>) {
    let go = with(|app| {
        if app.shown != shown {
            return false;
        }
        let Place::Media(Target::Film {
            source,
            library,
            item,
            title,
        }) = app.history.current().clone()
        else {
            return false;
        };
        let Back::Returned(left_at) = app.history.back() else {
            return false;
        };
        let here = Target::Here {
            source,
            library,
            item,
            title,
        };
        app.history.open(Place::Media(here), left_at);
        REASON.with(|slot| *slot.borrow_mut() = reason);
        true
    });
    if go == Some(true) {
        super::show();
    }
}

/// The centre key on the hand-over screen.
pub(super) fn choose(at: Position) {
    let choice = CHOICES.with(|choices| choices.borrow().get(at.row)?.get(at.column).cloned());
    let Some(choice) = choice else {
        return;
    };
    match choice {
        Choice::Return => super::back(),
        Choice::Here => {
            if let Some(shown) = with(|app| app.shown) {
                play_here(shown, None);
            }
        }
        // Watched again with it, and remembered once it plays there.
        Choice::Player(id) => {
            if let Some(handed) = HANDED.with(|handed| handed.borrow().clone()) {
                CHOSEN.with(|slot| {
                    *slot.borrow_mut() = Some((handed.server, handed.source, id));
                });
                super::show();
            }
        }
    }
}

fn remember(server: &str, source: &str, player: &str) {
    if let Some(storage) = local() {
        let _ = storage.set_item(&rules::player_key(server, source), player);
    }
}

fn forget(server: &str, source: &str) {
    if let Some(storage) = local() {
        let _ = storage.remove_item(&rules::player_key(server, source));
    }
}

fn remembered(server: &str, source: &str) -> Option<String> {
    let key = rules::player_key(server, source);
    local()?.get_item(&key).ok().flatten()
}

/// The name of `source` when paapeOS cannot play its titles, from the
/// catalogue asked once for a sign-in. A server that does not answer it, or
/// does not say, is one that plays.
async fn only_there(server: &str, token: Option<&str>, source: &str) -> Option<String> {
    let key = format!("{server} {}", token.unwrap_or_default());
    let kept = CATALOGUE.with(|kept| {
        kept.borrow()
            .as_ref()
            .filter(|(of, _)| *of == key)
            .map(|(_, catalogue)| rules::only_in_its_application(catalogue, source))
    });
    if let Some(kept) = kept {
        return kept;
    }
    let url = format!("{server}/api/v1/media/catalog");
    let catalogue = net::json::<Catalogue>("GET", &url, None, token)
        .await
        .ok()?;
    let found = rules::only_in_its_application(&catalogue, source);
    CATALOGUE.with(|kept| *kept.borrow_mut() = Some((key, catalogue)));
    found
}

/// The applications of the media sources, asked once for a sign-in. `None`
/// when the server has no such route.
async fn players(server: &str, token: Option<&str>) -> Result<Option<Players>, net::Failure> {
    let key = format!("{server} {}", token.unwrap_or_default());
    let kept = PLAYERS.with(|kept| {
        kept.borrow()
            .as_ref()
            .filter(|(of, _)| *of == key)
            .map(|(_, players)| players.clone())
    });
    if kept.is_some() {
        return Ok(kept);
    }
    let url = format!("{server}/api/v1/media/players");
    match net::json::<Players>("GET", &url, None, token).await {
        Ok(players) => {
            PLAYERS.with(|kept| *kept.borrow_mut() = Some((key, players.clone())));
            Ok(Some(players))
        }
        Err(net::Failure::Status(404 | 422, _)) => Ok(None),
        Err(failure) => Err(failure),
    }
}

pub(super) fn installed(id: &str) -> bool {
    if let Some(application) = js::global(&["tizen", "application"]) {
        let refused = js::call(&application, "getAppInfo", &[id.into()]).err();
        rules::may_open(id, refused.as_deref())
    } else {
        js::android_bridge().is_some_and(|bridge| probe::bridge_bool(&bridge, "isInstalled", id))
    }
}

/// The application's own name, where the television says it.
pub(super) fn name(id: &str) -> Option<String> {
    let application = js::global(&["tizen", "application"])?;
    let info = js::call(&application, "getAppInfo", &[id.into()]).ok()?;
    js::text(&info, "name").filter(|name| !name.is_empty())
}

/// Opens the application by its identifier, as the diagnosis page does.
pub(super) async fn launch(id: &str) -> Result<(), String> {
    if let Some(application) = js::global(&["tizen", "application"]) {
        return js::answered(|opened, refused| {
            js::call(
                &application,
                "launch",
                &[
                    JsValue::from_str(id),
                    opened.clone().into(),
                    refused.clone().into(),
                ],
            )
            .map(drop)
        })
        .await
        .map(drop);
    }
    js::android_bridge()
        .filter(|bridge| probe::bridge_bool(bridge, "launchApp", id))
        .map(drop)
        .ok_or_else(|| "launchApp".to_owned())
}

/// A request the server did not answer as asked: sign in again, or say what
/// it said, with the two ways on.
fn unanswered(shown: u32, server: &str, title: &str, failure: &net::Failure) {
    let signed_out = with(|app| {
        if app.shown != shown {
            return false;
        }
        if matches!(failure, net::Failure::Status(401, _)) {
            super::sign_out(app, server);
            return true;
        }
        let said = super::failure::line(app.place_name(), failure);
        told(app, said, title, false);
        false
    });
    if signed_out == Some(true) {
        super::show();
    }
}

/// Asks the server to watch, opens the application, and leaves what happened
/// to be asked when the page comes back.
pub(super) async fn hand_over(
    shown: u32,
    server: String,
    target: Target,
    credential: Option<String>,
) {
    let Target::Film {
        source,
        item,
        title,
        ..
    } = target
    else {
        return;
    };
    // Taken now, whatever becomes of this request: it was chosen for this one.
    let chosen = CHOSEN
        .with(|slot| slot.borrow_mut().take())
        .filter(|(on, of, _)| *on == server && *of == source)
        .map(|(_, _, player)| player);
    let token = credential.as_deref();
    let platform = rules::platform(
        js::global(&["tizen", "application"]).is_some(),
        js::android_bridge().is_some(),
    );
    // Before anything is offered: whether "Play here" can be.
    ONLY_THERE.with(|only| only.borrow_mut().take());
    let only = only_there(&server, token, &source).await;
    if !current(shown) {
        return;
    }
    ONLY_THERE.with(|slot| *slot.borrow_mut() = only);
    // A browser has no application: there is nothing to ask the server.
    let listed = match platform {
        Some(_) => players(&server, token).await,
        None => Ok(None),
    };
    let listed = match listed {
        Ok(listed) => listed,
        Err(failure) => return unanswered(shown, &server, &title, &failure),
    };
    if !current(shown) {
        return;
    }
    let (id, application) = match rules::plan(listed.as_ref(), &source, platform, installed) {
        Plan::HandOver {
            application: id,
            source: named,
        } => {
            let application = name(&id).unwrap_or(named);
            (id, application)
        }
        Plan::Here { why, source } => return instead(shown, &title, &why, &source),
    };
    let Some(platform) = platform else {
        return;
    };
    let heading = said(rules::words(State::Waiting, None, &application));
    let open = tr("Opening {application}", "Abrindo o {application}")
        .replace("{application}", &application);
    with(|app| {
        if app.shown == shown {
            let steps = vec![(
                Mark::Doing,
                tr("Asking the server", "Consultando o servidor").to_owned(),
            )];
            draw(app, &going(heading.clone(), &title, steps), Vec::new());
        }
    });
    let player = chosen.or_else(|| remembered(&server, &source));
    let url = format!(
        "{server}/api/v1/media/catalog/{}/watch",
        media::segment(&source)
    );
    let body = rules::request(&item, platform, player.as_deref(), !AFRESH.with(Cell::get));
    let started = net::json::<rules::Started>("POST", &url, Some(&body), token).await;
    if !current(shown) {
        return;
    }
    let watch = match started {
        // Refused at once: nothing is opened, and the person is told.
        Ok(started) if started.state == State::Failed => {
            forget(&server, &source);
            let heading = said(rules::refused_words(
                started.reason.as_deref(),
                &application,
            ));
            with(|app| told(app, heading, &title, false));
            return;
        }
        Ok(started) if rules::plain_id(&started.watch) => started.watch,
        Ok(_) => {
            let failure = net::Failure::Unreadable("watch".to_owned());
            return unanswered(shown, &server, &title, &failure);
        }
        Err(net::Failure::Status(404 | 422, _)) => {
            return instead(shown, &title, &Why::NotOffered, &application);
        }
        Err(failure) => return unanswered(shown, &server, &title, &failure),
    };
    if let Some(storage) = session() {
        let _ = storage.set_item(WATCH_KEY, &watch);
    }
    let handed = Handed {
        shown,
        server,
        source,
        title,
        credential,
        application,
    };
    HANDED.with(|slot| *slot.borrow_mut() = Some(handed.clone()));
    let looking = LOOKING.with(Cell::get);
    let asked = tr("The server was asked", "Pedido feito ao servidor").to_owned();
    with(|app| {
        let steps = vec![(Mark::Done, asked.clone()), (Mark::Doing, open)];
        draw(
            app,
            &going(heading.clone(), &handed.title, steps),
            Vec::new(),
        );
    });
    let opened = launch(&id).await;
    // The person left, or the page already came back and said more.
    if !current(shown) || LOOKING.with(Cell::get) != looking {
        return;
    }
    if let Err(why) = opened {
        let why = rules::unopened(why);
        return instead(shown, &handed.title, &why, &handed.application);
    }
    with(|app| {
        let steps = vec![
            (Mark::Done, asked),
            (Mark::Done, opened_words(&handed.application)),
            (Mark::Doing, tr("Starting", "Começando").to_owned()),
        ];
        let mut screen = going(heading, &handed.title, steps);
        screen.leave = String::new();
        draw(app, &screen, vec![ways(false)]);
    });
}

fn opened_words(application: &str) -> String {
    tr("{application} opened", "{application} aberto").replace("{application}", application)
}

/// Listens for the page coming back to the front.
pub(super) fn listen(document: &Document) {
    let changed = Closure::<dyn FnMut()>::new(returned);
    let _ = document
        .add_event_listener_with_callback("visibilitychange", changed.as_ref().unchecked_ref());
    // The listener lives as long as the page.
    changed.forget();
}

fn returned() {
    let hidden = web_sys::window()
        .and_then(|window| window.document())
        .is_none_or(|document| document.hidden());
    let Some(handed) = HANDED.with(|handed| handed.borrow().clone()) else {
        return;
    };
    if hidden || !current(handed.shown) {
        return;
    }
    let looking = LOOKING.with(|looking| {
        looking.set(looking.get().wrapping_add(1));
        looking.get()
    });
    spawn_local(what_happened(handed, looking));
}

/// Asks what became of the request, for as long as the server still looks.
async fn what_happened(handed: Handed, looking: u32) {
    let watch = session()
        .and_then(|storage| storage.get_item(WATCH_KEY).ok().flatten())
        .filter(|watch| rules::plain_id(watch));
    let Some(watch) = watch else {
        return;
    };
    let url = format!("{}/api/v1/media/watch/{watch}", handed.server);
    let last = || current(handed.shown) && LOOKING.with(Cell::get) == looking;
    for turn in 0..LOOKS {
        let answer = net::json::<Status>("GET", &url, None, handed.credential.as_deref()).await;
        if !last() {
            return;
        }
        let status = match answer {
            Ok(status) => status,
            // Back after the film: the server kept the request for a while
            // only. That is no failure, and Return comes first.
            Err(net::Failure::Status(404, _)) => {
                let heading = said(rules::forgotten_words(&handed.application));
                with(|app| told(app, heading, &handed.title, true));
                return;
            }
            Err(failure) => {
                return unanswered(handed.shown, &handed.server, &handed.title, &failure)
            }
        };
        if status.state != State::Waiting || turn + 1 == LOOKS {
            with(|app| say_what_happened(app, &handed, &status));
            return;
        }
        if turn == 0 {
            with(|app| {
                let steps = vec![
                    (Mark::Done, opened_words(&handed.application)),
                    (Mark::Doing, tr("Starting", "Começando").to_owned()),
                ];
                let heading = said(rules::words(State::Waiting, None, &handed.application));
                let mut screen = going(heading, &handed.title, steps);
                screen.leave = String::new();
                draw(app, &screen, vec![ways(false)]);
            });
        }
        js::sleep(1_000).await;
        if !last() {
            return;
        }
    }
}

fn say_what_happened(app: &mut App, handed: &Handed, status: &Status) {
    // A server still looking after all that time found nobody.
    let state = match status.state {
        State::Waiting => State::Open,
        state => state,
    };
    match rules::memory(state, status.reason.as_deref()) {
        Memory::Remember => {
            if let Some(player) = &status.player {
                remember(&handed.server, &handed.source, &player.id);
            }
        }
        Memory::Forget => forget(&handed.server, &handed.source),
        Memory::Keep => {}
    }
    let heading = said(rules::words(
        state,
        status.reason.as_deref(),
        &handed.application,
    ));
    if !status.several() {
        told(app, heading, &handed.title, state == State::Playing);
        return;
    }
    let screen = Screen {
        heading,
        title: handed.title.clone(),
        ..Screen::default()
    };
    let players = status
        .players
        .iter()
        .map(|player| {
            let item = Item {
                title: player.name.clone(),
                subtitle: player.product.clone(),
                ..Item::default()
            };
            (Choice::Player(player.id.clone()), item)
        })
        .collect();
    draw(app, &screen, vec![(String::new(), players), ways(false)]);
}
