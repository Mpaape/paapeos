//! The games of the house in the television: the place, the row of the home
//! screen and what choosing a thing there does. The rules are
//! [`crate::games`].
use super::{
    consoles, js, message, net, no_house, probe, sent, sign_out, tr, watch, with, App, Ask,
};
use crate::draw::Band;
use crate::games::{self as rules, Begin, Chosen, Computer, Device, Game, Step, Title, Wake};
use crate::nav::Entry;
use crate::page::{Item, Leads, Part, Row, Shape};
use crate::watch::Screen as Told;
use js_sys::{Array, Function, Reflect};
use paapeos_core::api::actions::Operation;
use paapeos_core::gaming::{ComputersView, GamesToPlay};
use paapeos_core::presentation::ui::Screen;
use paapeos_core::service::{Capability, ServiceStatus};
use std::cell::Cell;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;

thread_local! {
    /// The server has games, or computers to play on, for this account.
    static ANSWERS: Cell<bool> = const { Cell::new(false) };
    /// The place whose library goes on, and where its next page begins; none
    /// while that page is on its way.
    static NEXT: Cell<Option<(u32, usize)>> = const { Cell::new(None) };
}

/// Milliseconds between two looks at a wake-up.
const LOOK_MS: i32 = 2_000;

/// How long after the application was opened the computer is looked at, to
/// say how to pair when it still streams nothing.
const UNUSED_MS: i32 = 60_000;

/// How long the server may take to end what a computer streams: the game is
/// asked to close, and waited for.
const RELEASE_MS: i32 = 40_000;

/// Looks in a row the server may leave unanswered before the wait is over.
const UNANSWERED: u32 = 5;

/// The operation a Samsung television opens an application on something with.
const OPEN_ON: &str = "http://samsung.com/appcontrol/operation/eden_resume";

/// Whether the bar of places offers the entry.
pub(super) fn offered() -> bool {
    ANSWERS.get()
}

/// Another account may be shown other games.
pub(super) fn forget() {
    ANSWERS.set(false);
}

fn device() -> Device {
    if js::global(&["tizen", "application"]).is_some() {
        Device::Tizen
    } else if js::android_bridge().is_some() {
        Device::Android
    } else {
        Device::Browser
    }
}

fn current(shown: u32) -> bool {
    with(|app| app.shown == shown).unwrap_or(false)
}

/// Draws the place.
pub(super) fn show(app: &mut App) -> Option<Ask> {
    app.title = tr().games.to_owned();
    let Some(server) = app.settings.server.clone() else {
        app.put(vec![no_house()], true, true);
        return None;
    };
    if !app.recall() {
        app.wait(tr().opening);
    }
    let credential = app.settings.credential.clone();
    Some(Ask::Work(Box::pin(load(app.shown, server, credential))))
}

/// One of the server's games screens: `ui`, or a search of the libraries.
async fn screen(
    server: &str,
    path: &str,
    credential: Option<&str>,
) -> Result<Screen, net::Failure> {
    sent::known(server, credential).await;
    let url = format!("{server}/api/v1/games/{path}");
    net::json("GET", &url, None, credential).await
}

/// The page of the library that begins at `offset`.
async fn page(
    server: &str,
    offset: usize,
    credential: Option<&str>,
) -> Result<Screen, net::Failure> {
    let mut path = format!("library/ui?limit={}", rules::PAGE);
    if offset > 0 {
        path.push_str(&format!("&offset={offset}"));
    }
    screen(server, &path, credential).await
}

/// The games of the libraries whose name has `encoded`, written as an address
/// takes it; none where there is no library.
pub(super) async fn find(
    server: &str,
    encoded: &str,
    credential: Option<&str>,
) -> Option<rules::Found> {
    if !offered() {
        return None;
    }
    let path = format!("library/ui?search={encoded}&limit={}", rules::FOUND);
    match screen(server, &path, credential).await {
        Ok(found) => rules::Found::read(&found),
        Err(net::Failure::Status(403 | 404, _)) => None,
        Err(_) => Some(rules::Found {
            titles: Vec::new(),
            silent: vec![tr().games.to_owned()],
        }),
    }
}

/// The library as far as somebody who returns had walked it, so that focus
/// is on the same game again.
async fn library(server: &str, credential: Option<&str>, held: usize) -> Vec<Screen> {
    let mut pages: Vec<Screen> = Vec::new();
    let mut next = Some(0);
    while let Some(offset) = next.take() {
        let Ok(more) = page(server, offset, credential).await else {
            break;
        };
        pages.push(more);
        let here = rules::titles(&pages).len();
        if here < held {
            next = rules::end(pages.last(), here, tr()).0;
        }
    }
    pages
}

/// Asks for more of the library when focus comes near the end of what is on
/// the screen.
pub(super) fn walked(app: &App) {
    let Some((shown, offset)) = NEXT.get().filter(|(shown, _)| *shown == app.shown) else {
        return;
    };
    let near = app.focus.position().is_some_and(|at| {
        rules::shelf(&app.bands) == Some(at.row)
            && at.column + rules::AHEAD >= app.bands[at.row].length()
    });
    let Some(server) = app.settings.server.clone().filter(|_| near) else {
        return;
    };
    NEXT.set(None);
    let credential = app.settings.credential.clone();
    spawn_local(async move {
        let answer = page(&server, offset, credential.as_deref()).await;
        with(|app| {
            let Some(row) = rules::shelf(&app.bands).filter(|_| app.shown == shown) else {
                return;
            };
            let more = match answer {
                Ok(more) => more,
                // The next key asks again.
                Err(failure) => {
                    NEXT.set(Some((shown, offset)));
                    app.say(&super::failure::line("games", &failure));
                    return;
                }
            };
            let mut items = rules::titles([&more]);
            if let ([], Some(name)) = (&items[..], rules::silent(&more).first()) {
                NEXT.set(Some((shown, offset)));
                app.say(&rules::is_silent(name, tr()));
                return;
            }
            let held = app.bands[row].length() + items.len();
            let (next, find) = rules::end(Some(&more), held, tr());
            items.extend(find);
            app.say("");
            app.lengthen(row, items);
            NEXT.set(next.map(|next| (shown, next)));
        });
    });
}

async fn load(shown: u32, server: String, credential: Option<String>) {
    let token = credential.as_deref();
    let games = screen(&server, "ui", token).await;
    let (mut favourites, mut pages, mut converters) = (None, Vec::new(), None);
    if games.is_ok() && current(shown) {
        converters = consoles::read(&server, token).await.ok();
        favourites = screen(&server, "library/ui?favourites=true&limit=30", token)
            .await
            .ok();
        // What is on the screen was kept from before: as much of it again.
        let held = with(|app| {
            let row = rules::shelf(&app.bands).filter(|_| app.recalled)?;
            Some(app.bands[row].length())
        });
        pages = library(&server, token, held.flatten().unwrap_or(0)).await;
    }
    let title = match &games {
        Ok(games) if !games.title.is_empty() => games.title.clone(),
        _ => tr().games.to_owned(),
    };
    let sign_in = with(|app| {
        if app.shown != shown {
            return false;
        }
        let bands = match games {
            Ok(games) => {
                app.title.clone_from(&title);
                let bands = rules::place(
                    &games,
                    favourites.as_ref(),
                    &pages,
                    converters.as_ref(),
                    device(),
                    tr(),
                );
                if bands.is_empty() {
                    let words = tr().no_games_here_yet;
                    vec![message(&title, words, None, false)]
                } else {
                    let held = rules::titles(&pages).len();
                    let (next, _) = rules::end(pages.last(), held, tr());
                    NEXT.set(next.map(|next| (shown, next)));
                    bands
                }
            }
            Err(net::Failure::Status(401, _)) => {
                sign_out(app, &server);
                return true;
            }
            Err(failure) => {
                if matches!(failure, net::Failure::Status(403 | 404, _)) {
                    ANSWERS.set(false);
                    app.account.refuse(Entry::Games);
                } else if app.stays() {
                    return false;
                }
                super::failure::screen(app, &failure);
                return false;
            }
        };
        app.landed(bands);
        false
    });
    if sign_in == Some(true) {
        super::show();
    }
}

/// Asks the server for its games, which says whether the bar offers them: a
/// server without games, or that shows this account none, has no entry. An
/// answer that comes once the place `shown` was left says nothing: somebody
/// may have signed out meanwhile.
async fn look(shown: u32, server: &str, credential: Option<&str>) -> Option<Screen> {
    let answer = screen(server, "ui", credential).await;
    if !current(shown) {
        return None;
    }
    match answer {
        Ok(games) if !rules::unset(&games) => {
            ANSWERS.set(true);
            Some(games)
        }
        Ok(_) | Err(net::Failure::Status(403 | 404, _)) => {
            ANSWERS.set(false);
            None
        }
        Err(_) => None,
    }
}

/// The rows of the home screen: the games played last, and the others with
/// the computers. `None` for one with nothing to show.
pub(super) async fn home_rows(
    shown: u32,
    server: &str,
    credential: Option<&str>,
) -> (Option<Band>, Option<Band>) {
    let Some(games) = look(shown, server, credential).await else {
        return (None, None);
    };
    let playable = format!("library/ui?playable=true&limit={}", rules::ON_HOME);
    let playable = screen(server, &playable, credential).await.ok();
    (
        rules::played_row(&games, tr()),
        rules::home_row(&games, playable.as_ref(), tr()),
    )
}

/// Opens a game of a library where this television can, and says what came
/// of it.
pub(super) fn open_title(title: &Title) -> String {
    opened_title(title).1
}

/// The same, and whether it opened.
pub(super) fn opened_title(title: &Title) -> (bool, String) {
    match rules::open_title(title, device(), tr()) {
        Ok(address) => {
            let opened = js::android_bridge()
                .is_some_and(|bridge| probe::bridge_bool(&bridge, "openUrl", address));
            (opened, rules::link_opened(opened, None, tr()))
        }
        Err(why) => (false, why),
    }
}

/// An address outside paapeOS: an Android television hands it to another
/// application, a video to the video application the server names (ADR 54);
/// elsewhere it says that it cannot.
pub(super) fn link(address: String) {
    let Some(bridge) = js::android_bridge() else {
        with(|app| app.say(rules::link_refused(tr())));
        return;
    };
    let Some((shown, server, credential)) = with(|app| {
        (
            app.shown,
            app.settings.server.clone(),
            app.settings.credential.clone(),
        )
    }) else {
        return;
    };
    spawn_local(async move {
        let video = match &server {
            Some(server) => video_application(server, credential.as_deref()).await,
            None => None,
        };
        let said = match video {
            Some(name) if probe::bridge_bool(&bridge, "openVideo", &address) => {
                rules::link_opened(true, Some(&name), tr())
            }
            _ => {
                let opened = probe::bridge_bool(&bridge, "openUrl", &address);
                rules::link_opened(opened, None, tr())
            }
        };
        with(|app| {
            if app.shown == shown {
                app.say(&said);
            }
        });
    });
}

/// The name of the service that says video links are handed over.
async fn video_application(server: &str, credential: Option<&str>) -> Option<String> {
    let url = format!("{server}/api/v1/services");
    let services: Vec<ServiceStatus> = net::json("GET", &url, None, credential).await.ok()?;
    services
        .into_iter()
        .find(|one| one.service.capabilities.contains(&Capability::VideoLinks))
        .map(|one| one.service.name)
}

/// The screen of a step, with the way back once nothing else happens.
pub(super) fn draw(app: &mut App, told: &Told, last: bool) {
    if let Some(element) = app.element("handover") {
        element.set_inner_html(&crate::watch::html(told));
    }
    app.mark("handover", true);
    let mut bands = Vec::new();
    if last {
        bands.push(Band::Part(Part::Row(Row {
            title: String::new(),
            note: None,
            shape: Shape::Panel,
            items: vec![Item {
                title: tr().return_word.to_owned(),
                leads: Leads::Back,
                ..Item::default()
            }],
        })));
    }
    app.put(bands, true, true);
}

/// Draws a step while its screen is still the one in front.
fn tell(shown: u32, computer: &Computer, step: &Step, woke: bool) -> bool {
    with(|app| {
        let here = app.shown == shown;
        if here {
            let told = rules::told(computer, step, woke, tr());
            draw(app, &told, step.is_last());
        }
        here
    })
    .inspect(|here| {
        if *here && step.is_last() {
            sent::ended(shown, matches!(step, Step::Opened(_)));
        }
    })
    .unwrap_or(false)
}

/// The name people read of the streaming application.
fn called(id: &str) -> String {
    watch::name(id).unwrap_or_else(|| tr().the_streaming_application.to_owned())
}

/// The place of a chosen game: the server says which computer it is played on
/// and why. With nothing to choose it goes on at once.
pub(super) fn game(app: &mut App, game: &Game) -> Option<Ask> {
    app.title.clone_from(&game.name);
    let Some(server) = app.settings.server.clone() else {
        app.put(vec![no_house()], true, true);
        return None;
    };
    app.wait(tr().opening);
    let credential = app.settings.credential.clone();
    let application = app.settings.stream_app.clone();
    let id = game.id.clone();
    let shown = app.shown;
    Some(Ask::Work(Box::pin(async move {
        let url = format!("{server}/api/v1/games/play");
        let token = credential.as_deref();
        let view = net::json::<GamesToPlay>("GET", &url, None, token).await;
        if !current(shown) {
            return;
        }
        let tile = match view {
            Ok(view) => view.games.into_iter().find(|tile| tile.id == id),
            Err(failure) => {
                with(|app| super::failure::screen(app, &failure));
                return;
            }
        };
        let bands = match tile.map(|tile| rules::chosen(&tile, tr())) {
            Some(Chosen::Go(computer)) => {
                with(|app| {
                    app.waiting = false;
                    app.mark("busy", false);
                    app.say("");
                    let first = first_step(&computer, application.as_deref());
                    let told = rules::told(&computer, &first, false, tr());
                    draw(app, &told, first.is_last());
                });
                play(shown, server, credential, computer, application).await;
                return;
            }
            Some(Chosen::Page(bands)) => bands,
            None => vec![message("", tr().game_is_no_longer_there, None, false)],
        };
        with(|app| {
            app.say("");
            app.landed(bands);
        });
    })))
}

/// Ends what `computer` streams for this account, and goes back to the games
/// once it is free.
pub(super) fn give_back(computer: Computer) {
    let words = |words: &str| words.replace("{computer}", &computer.name);
    let asked = with(|app| {
        app.say(&words(tr().giving_computer_back));
        let server = app.settings.server.clone()?;
        Some((app.shown, server, app.settings.credential.clone()))
    });
    let Some((shown, server, credential)) = asked.flatten() else {
        return;
    };
    let (done, not_done) = (
        words(tr().computer_was_given_back),
        words(tr().computer_was_not_given_back),
    );
    spawn_local(async move {
        let url = format!("{server}/api/v1/actions/{}", rules::RELEASE);
        let body = serde_json::json!({ "arguments": { "computer": computer.id } }).to_string();
        let token = credential.as_deref();
        let answer = net::patient("POST", &url, Some(&body), token, None, RELEASE_MS).await;
        let freed = matches!(&answer, Ok((_, body)) if rules::asked(body) == Wake::Woken);
        let said = match answer {
            _ if freed => done,
            Ok((_, body)) => Some(rules::refused(&body))
                .filter(|why| !why.is_empty())
                .unwrap_or(not_done),
            Err(failure) => super::failure::line("play", &failure),
        };
        if !current(shown) {
            return;
        }
        if freed {
            super::back();
        }
        with(|app| app.say(&said));
    });
}

/// What is said of a chosen computer before the server is asked again.
fn first_step(computer: &Computer, application: Option<&str>) -> Step {
    match rules::begin(computer) {
        Begin::Wake | Begin::Follow => Step::Waking,
        Begin::NotAllowed => Step::NotAllowed,
        Begin::Open => match application {
            Some(id) => Step::Opening(called(id)),
            None => Step::NoApplication,
        },
    }
}

/// The place of a chosen computer: each step said, until the streaming
/// application is open or it is said why not.
pub(super) fn computer(app: &mut App, computer: Computer) -> Option<Ask> {
    app.title.clone_from(&computer.name);
    app.say("");
    let Some(server) = app.settings.server.clone() else {
        app.put(vec![no_house()], true, true);
        return None;
    };
    let application = app.settings.stream_app.clone();
    let first = first_step(&computer, application.as_deref());
    let told = rules::told(&computer, &first, false, tr());
    draw(app, &told, first.is_last());
    let credential = app.settings.credential.clone();
    Some(Ask::Work(Box::pin(play(
        app.shown,
        server,
        credential,
        computer,
        application,
    ))))
}

async fn play(
    shown: u32,
    server: String,
    credential: Option<String>,
    mut computer: Computer,
    application: Option<String>,
) {
    let token = credential.as_deref();
    let mut view = None;
    // The server chooses for a game, and says why when it cannot.
    if computer.game.is_none() && rules::begin(&computer) == Begin::Open {
        view = computers(&server, token).await.ok();
        if let Some(view) = &view {
            computer = rules::now(view, computer);
        }
    }
    let woke = match rules::begin(&computer) {
        _ if computer.game.is_some() => match begun(shown, &server, token, &computer).await {
            None => return,
            Some(Ok(woke)) => woke,
            Some(Err(step)) => {
                tell(shown, &computer, &step, false);
                return;
            }
        },
        Begin::NotAllowed => {
            tell(shown, &computer, &Step::NotAllowed, false);
            return;
        }
        Begin::Open => false,
        begin => {
            if !tell(shown, &computer, &Step::Waking, false) {
                return;
            }
            view = None;
            let ask = begin == Begin::Wake;
            match woken(shown, &server, token, &computer.id, ask).await {
                // The person left: nothing more is drawn.
                None => return,
                Some(Ok(())) => true,
                Some(Err(why)) => {
                    tell(shown, &computer, &Step::Asleep(why), false);
                    return;
                }
            }
        }
    };
    let Some(id) = application else {
        tell(shown, &computer, &Step::NoApplication, woke);
        return;
    };
    let name = called(&id);
    if !watch::installed(&id) {
        tell(shown, &computer, &Step::Absent(name), woke);
        return;
    }
    if !tell(shown, &computer, &Step::Opening(name.clone()), woke) {
        return;
    }
    // Only a Samsung television can be told which computer it is.
    let known = if device() == Device::Tizen {
        if view.is_none() {
            view = computers(&server, token).await.ok();
        }
        view.as_ref()
            .and_then(|view| rules::client_id(view, &computer.id).map(str::to_owned))
    } else {
        None
    };
    if !current(shown) {
        return;
    }
    let opened = match known {
        Some(client) => match open_on(&id, &client).await {
            Ok(()) => Ok(()),
            Err(_) => watch::launch(&id).await,
        },
        None => watch::launch(&id).await,
    };
    let step = match opened {
        Ok(()) => Step::Opened(name.clone()),
        Err(_) => Step::NotOpened(name.clone()),
    };
    if !tell(shown, &computer, &step, woke) || !matches!(step, Step::Opened(_)) {
        return;
    }
    // Whether this television is paired nobody can tell: a computer that
    // still streams nothing is all there is to go by.
    js::sleep(UNUSED_MS).await;
    if !current(shown) {
        return;
    }
    let view = computers(&server, token).await;
    if view.is_ok_and(|view| rules::is_free(&view, &computer.id)) {
        with(|app| {
            if app.shown == shown {
                draw(
                    app,
                    &rules::told(&computer, &Step::Unused(name), woke, tr()),
                    true,
                );
            }
        });
    }
}

/// Has the server make the computer ready for the game chosen: whether it
/// was waited for, or the step that says why not. `None` when the person left
/// meanwhile.
async fn begun(
    shown: u32,
    server: &str,
    credential: Option<&str>,
    computer: &Computer,
) -> Option<Result<bool, Step>> {
    let url = format!("{server}/api/v1/actions/{}", rules::PLAY);
    let arguments = serde_json::json!({ "game": computer.game, "computer": computer.id });
    let body = serde_json::json!({ "arguments": arguments }).to_string();
    let answer = net::text("POST", &url, Some(&body), credential, None).await;
    if !current(shown) {
        return None;
    }
    let (body, asked) = match answer {
        Ok((_, body)) => (rules::refused(&body), rules::asked(&body)),
        Err(failure) => {
            let why = super::failure::line("play", &failure);
            return Some(Err(Step::Asleep(why)));
        }
    };
    match asked {
        Wake::Woken => Some(Ok(false)),
        Wake::Failed(_) if !body.is_empty() => Some(Err(Step::Refused(body))),
        Wake::Failed(why) => Some(Err(Step::Asleep(why))),
        Wake::Following(operation) => {
            if !tell(shown, computer, &Step::Waking, false) {
                return None;
            }
            let ended = follow(shown, server, credential, &computer.id, Some(operation)).await?;
            Some(ended.map(|()| true).map_err(Step::Asleep))
        }
    }
}

pub(super) async fn computers(
    server: &str,
    credential: Option<&str>,
) -> Result<ComputersView, net::Failure> {
    let url = format!("{server}/api/v1/games/computers");
    net::json("GET", &url, None, credential).await
}

/// Asks the server for the wake-up with the television's own credential.
async fn wake(server: &str, credential: Option<&str>, id: &str) -> Wake {
    let url = format!("{server}/api/v1/actions/{}", rules::WAKE);
    let body = serde_json::json!({ "arguments": { "computer": id } }).to_string();
    match net::text("POST", &url, Some(&body), credential, None).await {
        Ok((_, body)) => rules::asked(&body),
        Err(failure) => Wake::Failed(super::failure::line("play", &failure)),
    }
}

/// Follows a wake-up to its end, asking for it first when `ask`. `None` when
/// the person left the screen meanwhile.
async fn woken(
    shown: u32,
    server: &str,
    credential: Option<&str>,
    id: &str,
    ask: bool,
) -> Option<Result<(), String>> {
    let mut operation = None;
    if ask {
        match wake(server, credential, id).await {
            Wake::Woken => return Some(Ok(())),
            Wake::Following(asked) => operation = Some(asked),
            Wake::Failed(why) => {
                // Refused because somebody asked first: wait with them.
                let waited = computers(server, credential)
                    .await
                    .is_ok_and(|view| view.computers.iter().any(|one| one.id == id && one.waking));
                if !waited {
                    return Some(Err(why));
                }
            }
        }
    }
    follow(shown, server, credential, id, operation).await
}

/// Follows the wake-up of the computer `id` to its end, by the `operation`
/// that asked for it when this television did.
async fn follow(
    shown: u32,
    server: &str,
    credential: Option<&str>,
    id: &str,
    operation: Option<String>,
) -> Option<Result<(), String>> {
    let mut unanswered = 0;
    loop {
        js::sleep(LOOK_MS).await;
        if !current(shown) {
            return None;
        }
        let seen = match &operation {
            Some(operation) => {
                let url = format!("{server}/api/v1/operations/{operation}");
                net::json::<Operation>("GET", &url, None, credential)
                    .await
                    .map(|operation| match rules::followed(&operation) {
                        Wake::Following(_) => None,
                        ended => Some(ended),
                    })
            }
            None => computers(server, credential)
                .await
                .map(|view| rules::answering(&view, id, tr())),
        };
        match seen {
            Ok(Some(Wake::Woken)) => return Some(Ok(())),
            Ok(Some(Wake::Failed(why))) => return Some(Err(why)),
            Ok(_) => unanswered = 0,
            Err(failure) => {
                unanswered += 1;
                if unanswered >= UNANSWERED {
                    return Some(Err(super::failure::line("play", &failure)));
                }
            }
        }
    }
}

/// Makes one of the television's own objects, `tizen.<name>`.
fn made(name: &str, arguments: &[JsValue]) -> Result<JsValue, String> {
    let class = js::global(&["tizen", name])
        .and_then(|value| value.dyn_into::<Function>().ok())
        .ok_or_else(|| format!("{name} is not there"))?;
    let list: Array = arguments.iter().collect();
    Reflect::construct(&class, &list).map_err(|error| js::describe(&error))
}

/// Opens the application on the computer its client knows as `client`.
async fn open_on(id: &str, client: &str) -> Result<(), String> {
    let application =
        js::global(&["tizen", "application"]).ok_or_else(|| "no tizen.application".to_owned())?;
    let values = Array::of1(&rules::payload(client).into());
    let data = made("ApplicationControlData", &["PAYLOAD".into(), values.into()])?;
    let control = made(
        "ApplicationControl",
        &[
            OPEN_ON.into(),
            JsValue::NULL,
            JsValue::NULL,
            JsValue::NULL,
            Array::of1(&data).into(),
        ],
    )?;
    js::answered(|opened, refused| {
        js::call(
            &application,
            "launchAppControl",
            &[
                control.clone(),
                id.into(),
                opened.clone().into(),
                refused.clone().into(),
            ],
        )
        .map(drop)
    })
    .await
    .map(drop)
}
