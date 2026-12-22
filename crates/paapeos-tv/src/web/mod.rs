//! The half that runs in the television: it puts the bands in the page,
//! moves focus with the keys, asks the server and runs the checks.
//!
//! It holds no rule of its own. What a key does is [`crate::focus`], where
//! the return key leads is [`crate::nav`], what a screen becomes is
//! [`crate::page`] and [`crate::draw`].

mod js;
mod media;
mod net;
mod probe;
mod requests;
mod watch;

use crate::artwork::Artwork;
use crate::diagnosis::{Check, Frames, Probe};
use crate::draw::{self, Band};
use crate::focus::{Focus, Key, Outcome, Position};
use crate::media::{Control, Target as MediaTarget};
use crate::nav::{Account, Back, Entry, History, Whoami};
use crate::page::{module_place, Leads, Page, Part};
use crate::player::{Controls, Press};
use crate::settings::Settings;
use paapeos_core::model::Module;
use paapeos_core::presentation::ui::{Screen, Target};
use paapeos_core::session::{
    DeviceAuthorization, DeviceCredential, DeviceRefusal, DeviceRefusalBody,
};
use std::cell::RefCell;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;
use web_sys::{Document, HtmlElement, KeyboardEvent};

/// How long after a key frames are measured: the time focus takes to move
/// and the page to settle.
const SAMPLE_MS: f64 = 700.0;

/// Where the page keeps the device credential collected at sign-in.
const CREDENTIAL_KEY: &str = "paapeos-tv-credential";

/// The device authorization grant of RFC 8628, as the server asks for it.
const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// Seconds more to wait between polls after each `slow_down` (RFC 8628 Â§3.5).
const SLOW_DOWN_SECS: u64 = 5;

/// A place of the application.
#[derive(Debug, Clone, PartialEq)]
enum Place {
    /// The menu, and what the household watches.
    Home,
    More,
    Search,
    Results(String),
    Group(crate::page::Row),
    Details(crate::page::Item),
    /// A place of the server, sent back to it as a screen carried it.
    Screen(Target),
    /// Signing in by approval from another device (ADR 12): the code is
    /// shown, and the credential collected when a person approves it.
    SignIn,
    /// The diagnosis page.
    Diagnosis,
    Media(MediaTarget),
}

/// What `show` asks the server next.
enum Ask {
    /// A screen of the server, with the credential to send (if signed in).
    Load(u32, String, Target, Option<String>),
    /// A sign-in code to ask for and then poll.
    SignIn(u32, String),
    Search(u32, String, String, Option<String>),
    Media(u32, String, MediaTarget, Option<String>),
}

/// The application's own menu, on the home screen.
fn tr(en: &'static str, pt: &'static str) -> &'static str {
    if web_sys::window()
        .and_then(|w| w.document())
        .and_then(|doc| doc.document_element())
        .and_then(|root| root.get_attribute("lang"))
        .is_some_and(|lang| lang.starts_with("pt"))
    {
        pt
    } else {
        en
    }
}

/// The same entries drive rendering and remote control activation: those
/// the signed-in account may open.
fn menu(place: &Place, account: &Account) -> Vec<(&'static str, Place)> {
    let entries = match place {
        Place::Home => account.home(),
        Place::More => account.more(),
        _ => Vec::new(),
    };
    entries.into_iter().map(offer).collect()
}

/// What a menu entry says, and where it leads.
fn offer(entry: Entry) -> (&'static str, Place) {
    match entry {
        Entry::Library => (
            tr("Library", "Biblioteca"),
            Place::Media(MediaTarget::Catalog),
        ),
        Entry::Request => (tr("Request a title", "Pedir título"), Place::Search),
        Entry::Apps => ("Apps", Place::Screen(module_place(Module::Apps))),
        Entry::More => (tr("More", "Mais"), Place::More),
        Entry::Activity => (
            tr("Activity", "Atividade"),
            Place::Screen(module_place(Module::Media)),
        ),
        Entry::System => (
            tr("System", "Sistema"),
            Place::Screen(module_place(Module::Overview)),
        ),
        Entry::Diagnosis => (tr("Diagnosis", "Diagnóstico"), Place::Diagnosis),
    }
}

struct App {
    document: Document,
    artwork: Artwork,
    settings: Settings,
    /// What the signed-in account may open, as far as the server said.
    account: Account,
    history: History<Place>,
    title: String,
    query: String,
    bands: Vec<Band>,
    focus: Focus,
    /// The element that shows focus now.
    focused: Option<String>,
    /// Where focus goes when the place being returned to has its content.
    restore: Option<Position>,
    /// Counts places shown, so a late answer for an earlier one is dropped.
    shown: u32,
    checks: Vec<Check>,
    frames: Frames,
    last_frame: Option<f64>,
    sample_until: f64,
    sampling: bool,
    /// The return key was pressed once at the first place.
    leaving: bool,
    /// The place `shown` counts is on its way: the screen still holds the
    /// one before it, which takes no key but return.
    waiting: bool,
    /// The number of the place whose rows are on the screen.
    drawn: u32,
    /// The screen shows what the server said earlier, while it is asked
    /// again.
    recalled: bool,
    /// What the server last said of the places somebody may return to, with
    /// their titles.
    kept: Vec<(Place, String, Vec<Band>)>,
    /// What is over the film, while one plays.
    controls: Controls,
}

/// How many places are remembered: more than anybody goes deep.
const KEPT: usize = 12;

/// What the browser calls before it draws a frame, with the time.
type FrameCallback = Closure<dyn FnMut(f64)>;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static ON_FRAME: RefCell<Option<FrameCallback>> = const { RefCell::new(None) };
}

/// Runs `work` on the application; `None` before it started, or when it is
/// already in use (which a page with one thread does not do).
fn with<R>(work: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|app| app.try_borrow_mut().ok()?.as_mut().map(work))
}

/// Milliseconds since the page started.
fn now() -> f64 {
    web_sys::window()
        .and_then(|window| window.performance())
        .map_or(0.0, |performance| performance.now())
}

/// What the centre key does on the thing in focus.
enum Act {
    Go(Place),
    Say(String),
    Run(Probe),
    Retry,
    Search,
    Back,
    Request(Leads),
    Playback(Control),
    /// What the hand-over screen offers.
    Watch(Position),
    Nothing,
}

impl App {
    fn element(&self, id: &str) -> Option<HtmlElement> {
        self.document.get_element_by_id(id)?.dyn_into().ok()
    }

    fn say(&self, text: &str) {
        if let Some(hint) = self.element("hint") {
            hint.set_text_content(Some(text));
        }
    }

    /// Marks one of the sounds or subtitles as the one in use.
    fn choose(&self, at: Position) {
        let Some(Band::Part(Part::Row(row))) = self.bands.get(at.row) else {
            return;
        };
        for column in 0..row.items.len() {
            if let Some(item) = self.element(&draw::item_id(Position { column, ..at })) {
                let _ = item
                    .class_list()
                    .toggle_with_force("chosen", column == at.column);
            }
        }
    }

    /// Puts a class on the page, or takes it off.
    fn mark(&self, class: &str, on: bool) {
        if let Some(root) = self.document.document_element() {
            let _ = root.class_list().toggle_with_force(class, on);
        }
    }

    /// Leaves on the screen what is there until the next place has come,
    /// and says that it is coming. Only the first screen, which has nothing
    /// before it, is drawn with the words alone.
    fn wait(&mut self, text: &str) {
        self.recalled = false;
        if self.drawn == 0 {
            let bands = self.framed(vec![message("", text, None, false)]);
            self.put(bands, true, false);
        } else {
            self.waiting = true;
            self.say(text);
        }
        self.mark("busy", true);
    }

    /// Draws a place as the server last described it, when it has been here
    /// before. It is asked again all the same.
    fn recall(&mut self) -> bool {
        let known = self
            .kept
            .iter()
            .find(|(place, ..)| place == self.history.current())
            .cloned();
        let Some((_, title, bands)) = known else {
            return false;
        };
        self.title = title;
        self.put(bands, true, true);
        self.recalled = true;
        true
    }

    /// Draws what the server sent for the current place. Rows that are
    /// already on the screen stay as they are, focus included.
    fn arrived(&mut self, bands: Vec<Band>) {
        self.mark("busy", false);
        self.waiting = false;
        self.recalled = false;
        let here = self.drawn == self.shown;
        if !here || bands != self.bands || self.restore.is_some() {
            self.put(bands, !here, true);
        }
        let wrong = |band: &Band| matches!(band, Band::Message { wrong: true, .. });
        let place = self.history.current().clone();
        if matches!(place, Place::Home | Place::Screen(_) | Place::Media(_))
            && !matches!(place, Place::Media(MediaTarget::Here { .. }))
            && !self.bands.iter().any(wrong)
        {
            self.kept.retain(|(kept, ..)| *kept != place);
            self.kept
                .push((place, self.title.clone(), self.bands.clone()));
            if self.kept.len() > KEPT {
                self.kept.remove(0);
            }
        }
    }

    /// The server could not be asked again: what it said before stays, and
    /// the last line says so. `false` when there is nothing to keep.
    fn stays(&mut self) -> bool {
        if !std::mem::take(&mut self.recalled) {
            return false;
        }
        self.mark("busy", false);
        self.say(tr(
            "The server did not answer. This is what it said before.",
            "O servidor não respondeu. Isto é o que ele disse antes.",
        ));
        true
    }

    /// Prepend a menu only on the home screen and its More page.
    fn framed(&self, bands: Vec<Band>) -> Vec<Band> {
        let mut framed = Vec::new();
        let entries = menu(self.history.current(), &self.account);
        if !entries.is_empty() {
            framed.push(Band::Menu(
                entries.iter().map(|(name, _)| (*name).to_owned()).collect(),
            ));
        }
        framed.extend(bands);
        framed
    }

    /// Draws new bands. `arrived` is false for the sentence shown while the
    /// server is asked, which must not use up where focus should return.
    fn put(&mut self, bands: Vec<Band>, fresh: bool, arrived: bool) {
        let lengths = draw::lengths(&bands);
        self.bands = bands;
        self.drawn = self.shown;
        self.waiting = false;
        self.focus = if fresh || self.restore.is_some() {
            Focus::new(&lengths)
        } else {
            self.focus.resized(&lengths)
        };
        if arrived {
            if let Some(position) = self.restore.take() {
                self.focus.restore(position);
            }
        }
        self.render();
    }

    fn render(&mut self) {
        if let Some(bands) = self.element("bands") {
            bands.set_inner_html(&draw::html(&self.bands));
        }
        self.apply_artwork();
        if let Some(title) = self.element("title") {
            title.set_text_content(Some(&self.title));
        }
        if let Some(place) = self.element("where") {
            place.set_text_content(Some(self.settings.server.as_deref().unwrap_or("no server")));
        }
        self.focused = None;
        self.show_focus();
    }

    /// Match local art to the media title, independently of row order or
    /// provider. Episodes may reuse the series poster before the separator.
    fn apply_artwork(&self) {
        if let Place::Details(item) = self.history.current() {
            if let Some(band) = self.element("band-0") {
                let _ = band.class_list().add_1("synopsis");
                self.decorate(&band, item);
            }
            return;
        }
        if !matches!(
            self.history.current(),
            Place::Home
                | Place::Media(_)
                | Place::Results(_)
                | Place::Group(crate::page::Row {
                    shape: crate::page::Shape::Poster,
                    ..
                })
                | Place::Screen(Target::Module {
                    module: Module::Media
                })
        ) {
            return;
        }
        for (row, band) in self.bands.iter().enumerate() {
            let Band::Part(Part::Row(part)) = band else {
                continue;
            };
            for (column, item) in part.items.iter().enumerate() {
                if let Some(tile) = self.element(&draw::item_id(Position { row, column })) {
                    self.decorate(&tile, item);
                }
            }
        }
    }

    fn decorate(&self, tile: &HtmlElement, item: &crate::page::Item) {
        let specific = item
            .eyebrow
            .as_ref()
            .map(|year| format!("{} ({year})", item.title));
        if let Some((_, file)) = specific
            .as_deref()
            .and_then(|title| self.artwork.lookup(title))
            .or_else(|| self.artwork.lookup(&item.title))
        {
            let _ = tile
                .style()
                .set_property("--cover", &format!("url(\"{file}\")"));
            let _ = tile.class_list().add_1("illustrated");
        }
    }

    /// Marks the element in focus and slides its band and the page so it is
    /// on screen. Only two classes and two transforms change: this is the
    /// work a key costs, and what the frame counter measures.
    fn show_focus(&mut self) {
        if let Some(old) = self.focused.take().and_then(|id| self.element(&id)) {
            let _ = old.class_list().remove_1("focus");
        }
        let (Some(at), Some(bands), Some(view)) = (
            self.focus.position(),
            self.element("bands"),
            self.element("view"),
        ) else {
            return;
        };
        let id = draw::item_id(at);
        let Some(item) = self.element(&id) else {
            return;
        };
        let _ = item.class_list().add_1("focus");
        self.focused = Some(id);
        if matches!(
            self.history.current(),
            Place::Media(MediaTarget::Here { .. })
        ) {
            // Over a film nothing slides: what there is to choose shows
            // while focus is in it.
            self.mark("choosing", at.row > 0);
            return;
        }

        let margin = view.client_width() / 20;
        if let Some(track) = self.element(&draw::track_id(at.row)) {
            let beyond = item.offset_left() + item.offset_width() + margin - view.client_width();
            let _ = track
                .style()
                .set_property("transform", &format!("translateX(-{}px)", beyond.max(0)));
        }
        if let Some(band) = self.element(&draw::band_id(at.row)) {
            let beyond = band.offset_top() + band.offset_height() + margin - view.client_height();
            let shift = beyond.clamp(0, band.offset_top().max(0));
            let _ = bands
                .style()
                .set_property("transform", &format!("translateY(-{shift}px)"));
        }
    }

    fn act(&self, at: Position) -> Act {
        if matches!(
            self.history.current(),
            Place::Media(MediaTarget::Film { .. })
        ) {
            return Act::Watch(at);
        }
        match self.bands.get(at.row) {
            Some(Band::Menu(_)) => menu(self.history.current(), &self.account)
                .into_iter()
                .nth(at.column)
                .map_or(Act::Nothing, |(_, place)| Act::Go(place)),
            Some(Band::Part(Part::Row(row))) => {
                match row.items.get(at.column).map(|item| &item.leads) {
                    Some(Leads::Group(group)) => Act::Go(Place::Group(group.clone())),
                    Some(Leads::Place(target)) => Act::Go(Place::Screen(target.clone())),
                    Some(Leads::Search) => Act::Search,
                    Some(Leads::Back) => Act::Back,
                    Some(Leads::Request { .. } | Leads::Media(MediaTarget::Film { .. }))
                        if !matches!(self.history.current(), Place::Details(_)) =>
                    {
                        Act::Go(Place::Details(row.items[at.column].clone()))
                    }
                    Some(request @ Leads::Request { .. }) => Act::Request(request.clone()),
                    Some(Leads::Media(target)) => Act::Go(Place::Media(target.clone())),
                    Some(Leads::Playback(control)) => Act::Playback(control.clone()),
                    Some(Leads::Address(address)) => {
                        if let Some(bridge) = js::android_bridge() {
                            let _ = js::call(&bridge, "openUrl", &[address.clone().into()]);
                            Act::Say(format!("Opening {address} in another application."))
                        } else {
                            Act::Say(format!(
                                "This leads to {address}, which a television does not open by itself."
                            ))
                        }
                    }
                    Some(Leads::Nowhere) => Act::Go(Place::Details(row.items[at.column].clone())),
                    None => Act::Nothing,
                }
            }
            Some(Band::Check(check)) => Act::Run(check.probe),
            // A live or queued request already has a polling task.
            Some(Band::Message { wrong: true, .. }) if *self.history.current() == Place::SignIn => {
                Act::Retry
            }
            _ => Act::Nothing,
        }
    }

    fn check_bands(&self) -> Vec<Band> {
        self.checks.iter().cloned().map(Band::Check).collect()
    }
}

fn message(title: &str, text: &str, detail: Option<String>, wrong: bool) -> Band {
    Band::Message {
        title: title.to_owned(),
        text: text.to_owned(),
        detail,
        wrong,
    }
}

/// Draws the current place, asking the server when it is one of its own.
fn show() {
    let ask = with(|app| {
        app.shown += 1;
        app.waiting = false;
        app.recalled = false;
        for class in ["playing", "quiet", "paused", "choosing", "busy", "handover"] {
            app.mark(class, false);
        }
        let target = match app.history.current().clone() {
            Place::More => {
                app.title = tr("More", "Mais").to_owned();
                let bands = app.framed(Vec::new());
                app.put(bands, true, true);
                app.say(tr("Return goes back.", "Voltar para a tela anterior"));
                return None;
            }
            Place::Search => {
                requests::input(app);
                return None;
            }
            Place::Results(query) => {
                app.title = query.clone();
                let Some(server) = app.settings.server.clone() else {
                    app.put(
                        vec![message(
                            "Seerr",
                            tr("No server is set.", "Servidor não configurado."),
                            None,
                            true,
                        )],
                        true,
                        true,
                    );
                    return None;
                };
                app.wait(tr("Searching…", "Buscando…"));
                return Some(Ask::Search(
                    app.shown,
                    server,
                    query,
                    app.settings.credential.clone(),
                ));
            }
            Place::Details(item) => {
                requests::details(app, item);
                return None;
            }
            Place::Group(group) => {
                app.title = group.title.clone();
                let rows = if group.shape == crate::page::Shape::Poster {
                    group
                        .items
                        .chunks(7)
                        .enumerate()
                        .map(|(i, items)| {
                            Band::Part(Part::Row(crate::page::Row {
                                title: if i == 0 {
                                    group.title.clone()
                                } else {
                                    String::new()
                                },
                                note: if i == 0 { group.note.clone() } else { None },
                                items: items.to_vec(),
                                shape: group.shape,
                            }))
                        })
                        .collect()
                } else {
                    vec![Band::Part(Part::Row(group))]
                };
                app.put(rows, true, true);
                app.say(tr("Return goes back.", "Voltar para a tela anterior"));
                return None;
            }
            Place::Diagnosis => {
                app.title = tr("Diagnosis", "Diagnóstico").to_owned();
                app.put(app.check_bands(), true, true);
                app.say(tr(
                    "Up and down move. The centre key runs a check again. Return goes back.",
                    "Use as setas para navegar, OK para repetir o teste e Voltar para sair.",
                ));
                return None;
            }
            Place::SignIn => {
                app.title = "Sign in".to_owned();
                let Some(server) = app.settings.server.clone() else {
                    let detail = app.settings.server_error.clone().unwrap_or_else(|| {
                        "This package was made without a server's address, so there is nothing \
                         to sign in to."
                            .to_owned()
                    });
                    let bands = vec![message(
                        "No paapeOS server",
                        "No server is set.",
                        Some(detail),
                        true,
                    )];
                    app.put(bands, true, true);
                    return None;
                };
                let bands = vec![message(
                    "Sign in to paapeOS",
                    "Asking the server for a code\u{2026}",
                    Some(server.clone()),
                    false,
                )];
                app.put(bands, true, false);
                return Some(Ask::SignIn(app.shown, server));
            }
            Place::Media(target) => {
                app.title = match &target {
                    MediaTarget::Catalog => tr("Library", "Biblioteca").into(),
                    MediaTarget::Library { title, .. }
                    | MediaTarget::Film { title, .. }
                    | MediaTarget::Here { title, .. } => title.clone(),
                };
                let Some(server) = app.settings.server.clone() else {
                    app.put(
                        vec![message("Media", "No server is set.", None, true)],
                        true,
                        true,
                    );
                    return None;
                };
                if let MediaTarget::Film { title, .. } = &target {
                    watch::opening(app, title);
                } else if let MediaTarget::Here { title, .. } = &target {
                    watch::preparing(app, title);
                } else if app.recall() {
                    app.say(tr("Return goes back.", "Voltar para a tela anterior"));
                } else {
                    app.wait(tr("Opening the library…", "Abrindo a biblioteca…"));
                }
                return Some(Ask::Media(
                    app.shown,
                    server,
                    target,
                    app.settings.credential.clone(),
                ));
            }
            Place::Home => {
                app.title = tr("Home", "Início").to_owned();
                module_place(Module::Media)
            }
            Place::Screen(target) => {
                app.title = String::new();
                target
            }
        };
        app.say("");
        let Some(server) = app.settings.server.clone() else {
            let detail = app.settings.server_error.clone().unwrap_or_else(|| {
                "This package was made without a server's address, so there is nothing to \
                 show: every row comes from the server."
                    .to_owned()
            });
            let bands = app.framed(vec![message(
                "No paapeOS server",
                "No server is set.",
                Some(detail),
                true,
            )]);
            app.put(bands, true, true);
            return None;
        };
        if !app.recall() {
            app.wait(tr("Asking the server…", "Consultando o servidor…"));
        }
        Some(Ask::Load(
            app.shown,
            server,
            target,
            app.settings.credential.clone(),
        ))
    })
    .flatten();
    match ask {
        Some(Ask::Load(shown, server, target, credential)) => {
            spawn_local(load(shown, server, target, credential))
        }
        Some(Ask::Search(shown, server, query, credential)) => {
            spawn_local(requests::search(shown, server, query, credential))
        }
        Some(Ask::SignIn(shown, server)) => spawn_local(signin(shown, server)),
        Some(Ask::Media(shown, server, target, credential)) => {
            spawn_local(load_media(shown, server, target, credential))
        }
        None => {}
    }
}

async fn load_media(shown: u32, server: String, target: MediaTarget, credential: Option<String>) {
    if let MediaTarget::Film { .. } = &target {
        watch::hand_over(shown, server, target, credential).await;
        return;
    }
    if let MediaTarget::Here { title, .. } = &target {
        let title = title.clone();
        let answer = match media::ticket(&server, &target, credential.as_deref()).await {
            Ok(ticket) => media::start(&server, ticket, shown)
                .await
                .map_err(net::Failure::Unreadable),
            Err(failure) => Err(failure),
        };
        open_film(shown, &server, &title, answer);
        return;
    }
    let answer = media::browse(&server, &target, credential.as_deref()).await;
    let sign_in = with(|app| {
        if app.shown != shown {
            return false;
        }
        let bands = match answer {
            Ok(bands) if bands.is_empty() => vec![message(
                tr("Library", "Biblioteca"),
                tr("No media is available here.", "Nenhuma mídia disponível."),
                None,
                false,
            )],
            Ok(bands) => bands,
            Err(net::Failure::Status(401, _)) => {
                sign_out(app, &server);
                return true;
            }
            Err(failure) => {
                if matches!(failure, net::Failure::Status(403, _)) {
                    app.account.refuse(Entry::Library);
                } else if app.stays() {
                    return false;
                }
                let (text, detail) = failure.words();
                vec![message(tr("Library", "Biblioteca"), &text, detail, true)]
            }
        };
        app.arrived(bands);
        app.say(tr("Return goes back.", "Voltar para a tela anterior"));
        false
    });
    if sign_in == Some(true) {
        show();
    }
}

/// Shows a film that began, with its controls over it, or goes back to the
/// page it was chosen from and says there why it did not.
fn open_film(shown: u32, server: &str, title: &str, answer: Result<Vec<Band>, net::Failure>) {
    enum Next {
        Nothing,
        Play,
        SignIn,
        Refused(String),
    }
    let next = with(|app| {
        if app.shown != shown {
            return Next::Nothing;
        }
        match answer {
            Ok(bands) => {
                app.controls = Controls::shown(now());
                app.mark("handover", false);
                app.mark("playing", true);
                if let Some(element) = app.element("film-title") {
                    element.set_text_content(Some(title));
                }
                app.restore = Some(media::PAUSE);
                app.arrived(bands);
                app.say("");
                watch::said_over_the_film(app);
                Next::Play
            }
            Err(net::Failure::Status(401, _)) => {
                sign_out(app, server);
                Next::SignIn
            }
            // Why the film cannot play here, in its own words.
            Err(net::Failure::Unreadable(why)) => Next::Refused(why),
            Err(failure) => Next::Refused(failure.words().0),
        }
    });
    match next {
        Some(Next::Play) => {
            media::mark_current();
            media::follow(shown);
        }
        Some(Next::SignIn) => show(),
        Some(Next::Refused(why)) => {
            let why = watch::with_reason(why);
            back();
            with(|app| app.say(&why));
        }
        Some(Next::Nothing) | None => {}
    }
}

/// Forgets a credential the server no longer accepts, with what was known of
/// its account, and goes to the code screen.
fn sign_out(app: &mut App, server: &str) {
    app.settings.credential = None;
    app.account = Account::default();
    app.kept.clear();
    forget_credential(server);
    app.history.open(Place::SignIn, Position::default());
}

/// The home screen of who reads no screen of the house: the catalogue of
/// what they are given.
async fn catalogue_home(shown: u32, server: String, credential: Option<String>) {
    let answer = media::home(&server, credential.as_deref()).await;
    let sign_in = with(|app| {
        if app.shown != shown {
            return false;
        }
        let bands = match answer {
            Ok(bands) if bands.is_empty() => vec![message(
                "Media",
                tr("No media is available here.", "Nenhuma mídia disponível."),
                None,
                false,
            )],
            Ok(bands) => bands,
            Err(net::Failure::Status(401, _)) => {
                sign_out(app, &server);
                return true;
            }
            Err(failure) => {
                if app.stays() {
                    return false;
                }
                let (text, detail) = failure.words();
                vec![message(tr("Library", "Biblioteca"), &text, detail, true)]
            }
        };
        let bands = app.framed(bands);
        app.arrived(bands);
        app.say("");
        false
    });
    if sign_in == Some(true) {
        show();
    }
}

async fn load(shown: u32, server: String, target: Target, credential: Option<String>) {
    let home =
        with(|app| app.shown == shown && *app.history.current() == Place::Home).unwrap_or(false);
    if home {
        // Who is signed in says which pages there are.
        let who = net::json::<Whoami>(
            "GET",
            &format!("{server}/api/v1/whoami"),
            None,
            credential.as_deref(),
        )
        .await;
        let catalogue_only = with(|app| {
            if let Ok(who) = who {
                app.account.signed_in_as(who.role);
            }
            !app.account.may_open(Entry::Activity)
        });
        if catalogue_only == Some(true) {
            catalogue_home(shown, server, credential).await;
            return;
        }
    }
    let answer = match &target {
        // A module's own screen has an address of its own, read with GET.
        Target::Module { module } => match serde_json::to_value(module) {
            Ok(serde_json::Value::String(slug)) => {
                net::json::<Screen>(
                    "GET",
                    &format!("{server}/api/v1/ui/{slug}"),
                    None,
                    credential.as_deref(),
                )
                .await
            }
            _ => Err(net::Failure::Unreadable("a module with no name".to_owned())),
        },
        place => match serde_json::to_string(place) {
            Ok(body) => {
                net::json::<Screen>(
                    "POST",
                    &format!("{server}/api/v1/ui/open"),
                    Some(&body),
                    credential.as_deref(),
                )
                .await
            }
            Err(problem) => Err(net::Failure::Unreadable(problem.to_string())),
        },
    };
    let live = if home && answer.is_ok() {
        media::home(&server, credential.as_deref())
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let again = with(|app| {
        if app.shown != shown {
            return false;
        }
        // Asked for sign-in (no credential, or one the server no longer
        // accepts): forget it and go to the code screen.
        if matches!(answer, Err(net::Failure::Status(401, _)))
            && *app.history.current() != Place::SignIn
        {
            sign_out(app, &server);
            return true;
        }
        // Not shown to this account: its menus offer it no more, and the
        // home screen is drawn from the catalogue instead.
        if let (Err(net::Failure::Status(403, _)), Target::Module { module }) = (&answer, &target) {
            if let Some(entry) = Entry::of_module(*module) {
                app.account.refuse(entry);
                if home {
                    return true;
                }
            }
        }
        let bands = match answer {
            Ok(screen) => {
                let mut page = Page::from_screen(&screen);
                if matches!(
                    app.history.current(),
                    Place::Home
                        | Place::Screen(Target::Module {
                            module: Module::Media
                        })
                ) {
                    if home && !live.is_empty() {
                        let bands = app.framed(live);
                        app.arrived(bands);
                        app.say("");
                        return false;
                    }
                    for part in &mut page.parts {
                        if let Part::Row(row) = part {
                            app.artwork.group(row);
                            if row.shape == crate::page::Shape::Poster {
                                if let Some(data) =
                                    app.element("tv-libraries").and_then(|e| e.text_content())
                                {
                                    crate::artwork::attach_libraries(&data, row);
                                }
                            }
                        }
                    }
                }
                if home {
                    requests::home_shelves(&mut page);
                } else {
                    app.title = screen.title.clone();
                }
                if page.parts.is_empty() {
                    vec![message(
                        &screen.title,
                        tr(
                            "The server sent nothing this application draws.",
                            "O servidor não enviou nada que este aplicativo mostre.",
                        ),
                        None,
                        false,
                    )]
                } else {
                    page.parts.into_iter().map(Band::Part).collect()
                }
            }
            Err(failure) => {
                if app.stays() {
                    return false;
                }
                let (text, detail) = failure.words();
                vec![message(&server, &text, detail, true)]
            }
        };
        let bands = app.framed(bands);
        app.arrived(bands);
        app.say("");
        false
    });
    if again == Some(true) {
        show();
    }
}

/// The storage key of the credential collected for `server`: the address
/// is the server's own name, never a secret, and keeping credentials apart
/// by server means trying another address never sends this one's token.
fn credential_key(server: &str) -> String {
    format!("{CREDENTIAL_KEY}:{server}")
}

/// The credential kept for `server`, when the page's storage has one.
fn stored_credential(server: &str) -> Option<String> {
    let storage = web_sys::window()?.local_storage().ok()??;
    storage
        .get_item(&credential_key(server))
        .ok()
        .flatten()
        .filter(|kept| !kept.is_empty())
}

/// Keeps the credential collected for `server` in the page's storage.
fn keep_credential(server: &str, credential: &str) {
    if let Some(storage) = web_sys::window()
        .and_then(|window| window.local_storage().ok())
        .flatten()
    {
        let _ = storage.set_item(&credential_key(server), credential);
    }
}

/// Forgets the credential kept for `server`, when the server says it is no
/// longer accepted.
fn forget_credential(server: &str) {
    if let Some(storage) = web_sys::window()
        .and_then(|window| window.local_storage().ok())
        .flatten()
    {
        let _ = storage.remove_item(&credential_key(server));
    }
}

/// A form value, percent-encoded.
fn form_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(char::from(byte));
            }
            b' ' => out.push('+'),
            byte => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Whether the screen of `shown` is still the sign-in screen: once a person
/// leaves it, or asks for a new code, the wait for the old code ends.
fn still_signing_in(shown: u32) -> bool {
    with(|app| app.shown == shown && *app.history.current() == Place::SignIn).unwrap_or(false)
}

/// Draws why signing in ended without a credential.
fn signin_failed(shown: u32, title: &str, text: &str, detail: Option<String>) {
    with(|app| {
        if app.shown == shown && *app.history.current() == Place::SignIn {
            app.title = "Sign in".to_owned();
            app.put(vec![message(title, text, detail, true)], true, true);
            app.say("The centre key asks for a new code. Return goes back.");
        }
    });
}

/// Persist a pending device grant just like the resulting session, scoped to
/// its issuing server. Reloads must not allocate another slot in the queue.
fn pending(server: &str) -> Option<DeviceAuthorization> {
    let storage = web_sys::window()?.local_storage().ok()??;
    let key = format!("paapeos-tv-pending:{server}");
    let data = storage.get_item(&key).ok()??;
    let (end, mut grant): (u64, DeviceAuthorization) = serde_json::from_str(&data).ok()?;
    let remaining = end.saturating_sub(js_sys::Date::now() as u64);
    if remaining == 0 {
        let _ = storage.remove_item(&key);
        return None;
    }
    grant.expires_in = grant.expires_in.min(remaining.div_ceil(1000));
    Some(grant)
}

fn save_pending(server: &str, grant: Option<&DeviceAuthorization>) {
    let key = format!("paapeos-tv-pending:{server}");
    let Some(storage) = web_sys::window()
        .and_then(|w| w.local_storage().ok())
        .flatten()
    else {
        return;
    };
    if let Some(grant) = grant {
        let end =
            (js_sys::Date::now() as u64).saturating_add(grant.expires_in.saturating_mul(1000));
        if let Ok(value) = serde_json::to_string(&(end, grant)) {
            let _ = storage.set_item(&key, &value);
        }
    } else {
        let _ = storage.remove_item(&key);
    }
}

/// Asks for a sign-in code, shows it, and polls until a person approves it
/// (ADR 12): then the credential is kept and the place that asked for
/// sign-in is shown again with it.
async fn signin(shown: u32, server: String) {
    let asked = format!(
        "client_id=paapeos-tv&device_name={}",
        form_escape("paapeOS television Tizen")
    );
    let authorization: DeviceAuthorization = loop {
        if !still_signing_in(shown) {
            return;
        }
        if let Some(grant) = pending(&server) {
            break grant;
        }
        match net::text(
            "POST",
            &format!("{server}/api/v1/device/code"),
            Some(&asked),
            None,
            Some("application/x-www-form-urlencoded"),
        )
        .await
        {
            Ok((status, body)) if (200..300).contains(&status) => match serde_json::from_str(&body)
            {
                Ok(authorization) => {
                    save_pending(&server, Some(&authorization));
                    break authorization;
                }
                Err(problem) => {
                    signin_failed(
                        shown,
                        "Sign-in code unreadable",
                        "The server's answer is not a code this build reads.",
                        Some(problem.to_string()),
                    );
                    return;
                }
            },
            Ok((429, _)) => {
                with(|app| {
                    if app.shown == shown {
                        app.put(
                            vec![message(
                                "Waiting for a sign-in slot",
                                "The server is busy with other approval requests.",
                                Some("This TV will try again in one minute.".into()),
                                false,
                            )],
                            true,
                            true,
                        );
                        app.say(tr("Return goes back.", "Voltar para a tela anterior"));
                    }
                });
                js::sleep(60_000).await;
            }
            Ok((status, body)) => {
                let (text, detail) = net::Failure::Status(status, body).words();
                signin_failed(shown, "No sign-in code", &text, detail);
                return;
            }
            Err(failure) => {
                let (text, detail) = failure.words();
                signin_failed(shown, "No sign-in code", &text, detail);
                return;
            }
        }
    };
    let showing = with(|app| {
        if app.shown != shown || *app.history.current() != Place::SignIn {
            return false;
        }
        app.title = "Sign in".to_owned();
        let minutes = authorization.expires_in.div_ceil(60);
        app.put(
            vec![message(
                &authorization.user_code,
                "Approve this television on a device where you are signed in.",
                Some(format!(
                    "{} Â· the code expires in {minutes} min",
                    authorization.verification_uri
                )),
                false,
            )],
            true,
            true,
        );
        app.say("Waiting for approval. Return goes back.");
        true
    });
    if showing != Some(true) {
        return;
    }

    let mut interval = authorization.interval.max(1);
    let mut waited = 0_u64;
    loop {
        if waited >= authorization.expires_in {
            save_pending(&server, None);
            signin_failed(
                shown,
                "The code expired",
                "Nobody approved the code before it expired.",
                Some(format!(
                    "Approve {} while it is on screen, then ask for a new code.",
                    authorization.user_code
                )),
            );
            return;
        }
        let wait_ms = i32::try_from(interval.saturating_mul(1000)).unwrap_or(i32::MAX);
        js::sleep(wait_ms).await;
        waited = waited.saturating_add(interval);
        if !still_signing_in(shown) {
            return;
        }
        let body = format!(
            "grant_type={}&device_code={}",
            form_escape(DEVICE_GRANT),
            form_escape(&authorization.device_code)
        );
        match net::text(
            "POST",
            &format!("{server}/api/v1/device/token"),
            Some(&body),
            None,
            Some("application/x-www-form-urlencoded"),
        )
        .await
        {
            _ if !still_signing_in(shown) => return,
            Ok((status, body)) if (200..300).contains(&status) => {
                match serde_json::from_str::<DeviceCredential>(&body) {
                    Ok(credential) => {
                        let returned = with(|app| {
                            if app.shown != shown || *app.history.current() != Place::SignIn {
                                return false;
                            }
                            save_pending(&server, None);
                            keep_credential(&server, &credential.access_token);
                            app.settings.credential = Some(credential.access_token);
                            app.account = Account::default();
                            match app.history.back() {
                                Back::Returned(position) => {
                                    app.restore = Some(position);
                                    true
                                }
                                // The sign-in screen is only ever opened
                                // from a place, so there is one behind it.
                                Back::Leave => false,
                            }
                        });
                        if returned == Some(true) {
                            show();
                        }
                        return;
                    }
                    Err(problem) => {
                        signin_failed(
                            shown,
                            "Sign-in unreadable",
                            "The server's answer is not a credential this build reads.",
                            Some(problem.to_string()),
                        );
                        return;
                    }
                }
            }
            Ok((status, body)) => match serde_json::from_str::<DeviceRefusalBody>(&body) {
                Ok(refusal) => match refusal.error {
                    DeviceRefusal::AuthorizationPending => {}
                    DeviceRefusal::SlowDown => {
                        interval = interval.saturating_add(SLOW_DOWN_SECS);
                    }
                    DeviceRefusal::AccessDenied => {
                        save_pending(&server, None);
                        signin_failed(
                            shown,
                            "Denied",
                            "A person denied this television's sign-in.",
                            Some("Ask for a new code when you are ready to approve it.".to_owned()),
                        );
                        return;
                    }
                    DeviceRefusal::ExpiredToken => {
                        save_pending(&server, None);
                        signin_failed(
                            shown,
                            "The code expired",
                            "The code expired before it was approved.",
                            Some("The centre key asks for a new code.".to_owned()),
                        );
                        return;
                    }
                    other => {
                        save_pending(&server, None);
                        signin_failed(
                            shown,
                            "Sign-in refused",
                            "The server refused this television's sign-in.",
                            Some(if refusal.error_description.is_empty() {
                                other.slug().to_owned()
                            } else {
                                refusal.error_description
                            }),
                        );
                        return;
                    }
                },
                Err(_) => {
                    let (text, detail) = net::Failure::Status(status, body).words();
                    signin_failed(shown, "No credential yet", &text, detail);
                    return;
                }
            },
            // The server or the network is away for a moment: the code is
            // still good until it expires.
            Err(net::Failure::NoAnswer(_)) => {}
            Err(failure) => {
                let (text, detail) = failure.words();
                signin_failed(shown, "No credential yet", &text, detail);
                return;
            }
        }
    }
}

/// Records a check and, on the diagnosis page, draws it.
fn report(check: Check) {
    with(|app| {
        if let Some(slot) = app.checks.iter_mut().find(|slot| slot.probe == check.probe) {
            *slot = check;
        }
        if *app.history.current() == Place::Diagnosis {
            app.put(app.check_bands(), false, true);
        }
    });
}

fn run(probe: Probe) {
    let Some(settings) = with(|app| app.settings.clone()) else {
        return;
    };
    let running = |probe| Check {
        state: crate::diagnosis::State::Running,
        ..Check::waiting(probe)
    };
    match probe {
        Probe::Engine => report(probe::engine()),
        // Measured once, when the application started.
        Probe::Load => {}
        Probe::Frames => {
            with(|app| app.frames = Frames::default());
            report(Frames::default().check());
        }
        Probe::Server => {
            report(running(probe));
            spawn_local(async move { report(probe::server(&settings).await) });
        }
        Probe::Player => {
            report(running(probe));
            spawn_local(async move { report(probe::player(&settings).await) });
        }
        Probe::Launch => spawn_local(async move { report(probe::launch(&settings).await) }),
    }
}

/// A television gives a page the keys of a player only when it asks for
/// them, and one that has none, or refuses, leaves the arrows and the centre
/// key, which do the same.
fn ask_for_the_players_keys() {
    if let Some(remote) = js::global(&["tizen", "tvinputdevice"]) {
        for key in [
            "MediaPlayPause",
            "MediaPlay",
            "MediaPause",
            "MediaStop",
            "MediaRewind",
            "MediaFastForward",
        ] {
            let _ = js::call(&remote, "registerKey", &[key.into()]);
        }
    }
}

fn on_key(event: &KeyboardEvent) {
    if event
        .target()
        .is_some_and(|e| e.is_instance_of::<web_sys::HtmlInputElement>())
    {
        match event.key_code() {
            13 | 65376 => {
                event.prevent_default();
                requests::submit_search();
            }
            10009 | 27 => {
                event.prevent_default();
                back();
            }
            40 => {
                event.prevent_default();
                if let Some(input) = event
                    .target()
                    .and_then(|e| e.dyn_into::<HtmlElement>().ok())
                {
                    let _ = input.blur();
                }
            }
            _ => {}
        }
        return;
    }
    let key = Key::from_code(event.key_code());
    if key == Key::Other {
        return;
    }
    event.prevent_default();
    sample();
    if with(|app| {
        matches!(
            app.history.current(),
            Place::Media(MediaTarget::Here { .. })
        ) && !app.waiting
    })
    .unwrap_or(false)
    {
        on_film_key(key);
        return;
    }
    // The next screen is on its way: only return makes sense meanwhile.
    if key != Key::Back && with(|app| app.waiting).unwrap_or(false) {
        return;
    }
    let outcome = with(|app| {
        if key != Key::Back {
            app.leaving = false;
        }
        app.focus.press(key)
    });
    match outcome {
        Some(Outcome::Moved(_)) => {
            with(App::show_focus);
        }
        Some(Outcome::Open(at)) => activate(at),
        Some(Outcome::Back) => back(),
        Some(Outcome::Stayed | Outcome::Ignored) | None => {}
    }
}

/// The remote over a film: what [`Controls`] says of the key.
fn on_film_key(key: Key) {
    let paused = media::paused();
    let press = with(|app| app.controls.press(key, now(), paused)).unwrap_or(Press::Nothing);
    let done = match press {
        Press::Nothing => return,
        Press::Leave => {
            back();
            return;
        }
        Press::Controls => {
            match with(|app| app.focus.press(key)) {
                Some(Outcome::Moved(_)) => {
                    with(App::show_focus);
                }
                Some(Outcome::Open(at)) => activate(at),
                _ => {}
            }
            Ok(())
        }
        Press::Hide => {
            // The next time they come, the first control is in focus.
            with(|app| {
                app.focus = Focus::new(&draw::lengths(&app.bands));
                app.focus.restore(media::PAUSE);
                app.show_focus();
            });
            Ok(())
        }
        Press::Show => Ok(()),
        Press::Toggle => media::control(Control::Toggle),
        Press::Pause => media::control(Control::Pause),
        Press::Resume => media::control(Control::Resume),
        Press::Jump(by) => media::control(Control::Jump(by)),
    };
    if let Err(why) = done {
        with(|app| app.say(&why));
    }
    media::tell();
}

fn activate(at: Position) {
    if with(|app| app.waiting).unwrap_or(false) {
        return;
    }
    match with(|app| app.act(at)) {
        Some(Act::Go(place)) => {
            with(|app| app.history.open(place, at));
            show();
        }
        Some(Act::Say(text)) => {
            with(|app| app.say(&text));
        }
        Some(Act::Run(probe)) => run(probe),
        Some(Act::Playback(Control::Choose)) => {
            with(|app| {
                app.focus.press(Key::Down);
                app.show_focus();
            });
        }
        Some(Act::Playback(control)) => {
            let choice = matches!(
                control,
                Control::Audio(_) | Control::Subtitle(_) | Control::NoSubtitles
            );
            match media::control(control) {
                Ok(()) if choice => {
                    with(|app| app.choose(at));
                }
                Ok(()) => {}
                Err(why) => {
                    with(|app| app.say(&why));
                }
            }
        }
        Some(Act::Back) => back(),
        Some(Act::Search) => requests::submit_search(),
        Some(Act::Request(request)) => requests::submit(request),
        Some(Act::Retry) => show(),
        Some(Act::Watch(at)) => watch::choose(at),
        Some(Act::Nothing) | None => {}
    }
}

fn on_click(event: web_sys::Event) {
    let Some(tile) = event
        .target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        .and_then(|element| element.closest(".item").ok().flatten())
    else {
        return;
    };
    let id = tile.id();
    let Some((row, column)) = id
        .strip_prefix("item-")
        .and_then(|tail| tail.split_once('-'))
    else {
        return;
    };
    let (Ok(row), Ok(column)) = (row.parse(), column.parse()) else {
        return;
    };
    let at = Position { row, column };
    if with(|app| {
        app.focus.restore(at);
        app.show_focus();
        app.focus.position() == Some(at)
    }) == Some(true)
    {
        activate(at);
    }
}

fn back() {
    if with(|app| {
        matches!(
            app.history.current(),
            Place::Media(MediaTarget::Here { .. })
        )
    })
    .unwrap_or(false)
    {
        media::stop();
    }
    let leave = with(|app| match app.history.back() {
        Back::Returned(position) => {
            app.restore = Some(position);
            None
        }
        Back::Leave => Some(std::mem::replace(&mut app.leaving, true)),
    })
    .flatten();
    match leave {
        None => show(),
        Some(false) => {
            with(|app| app.say("Press return again to leave paapeOS."));
        }
        Some(true) => {
            let left = js::global(&["tizen", "application"])
                .ok_or_else(|| "this is a browser, which has nowhere to return to".to_owned())
                .and_then(|application| js::call(&application, "getCurrentApplication", &[]))
                .and_then(|current| js::call(&current, "exit", &[]))
                .or_else(|why| {
                    js::android_bridge()
                        .ok_or_else(|| why.clone())
                        .and_then(|bridge| {
                            js::call(&bridge, "exitApp", &[]).map_err(|bridge_why| {
                                format!("{why}; the Android host said: {bridge_why}")
                            })
                        })
                });
            if let Err(why) = left {
                with(|app| app.say(&format!("This is the first screen ({why}).")));
            }
        }
    }
}

/// Measures frames for a while after a key.
fn sample() {
    let start = with(|app| {
        app.sample_until = now() + SAMPLE_MS;
        !std::mem::replace(&mut app.sampling, true)
    });
    if start == Some(true) {
        next_frame();
    }
}

fn next_frame() {
    ON_FRAME.with(|on_frame| {
        if let (Some(window), Some(on_frame)) = (web_sys::window(), on_frame.borrow().as_ref()) {
            let _ = window.request_animation_frame(on_frame.as_ref().unchecked_ref());
        }
    });
}

fn on_frame(at: f64) {
    let more = with(|app| {
        if let Some(last) = app.last_frame {
            app.frames.add(at - last);
        }
        if at < app.sample_until {
            app.last_frame = Some(at);
            None
        } else {
            app.last_frame = None;
            app.sampling = false;
            Some(app.frames.check())
        }
    });
    match more {
        Some(None) => next_frame(),
        Some(Some(check)) => report(check),
        None => {}
    }
}

/// Starts the application when the module is loaded.
#[wasm_bindgen(start)]
fn start() {
    let running_ms = now();
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let meta = |name: &str| {
        document
            .query_selector(&format!("meta[name=\"{name}\"]"))
            .ok()
            .flatten()?
            .get_attribute("content")
    };
    let query = web_sys::window()
        .and_then(|window| window.location().search().ok())
        .unwrap_or_default();
    let mut settings = Settings::read(meta, &query);
    settings.credential = settings.server.as_deref().and_then(stored_credential);
    let mut history = History::new(Place::Home);
    if settings.start_at_diagnosis {
        history.open(Place::Diagnosis, Position::default());
    }

    let key_down = Closure::<dyn FnMut(KeyboardEvent)>::new(|event: KeyboardEvent| on_key(&event));
    let _ = document.add_event_listener_with_callback("keydown", key_down.as_ref().unchecked_ref());
    // The listener lives as long as the page.
    key_down.forget();
    let click = Closure::<dyn FnMut(web_sys::Event)>::new(on_click);
    let _ = document.add_event_listener_with_callback("click", click.as_ref().unchecked_ref());
    click.forget();
    watch::listen(&document);
    ON_FRAME.with(|slot| *slot.borrow_mut() = Some(Closure::new(on_frame)));

    let artwork = document
        .get_element_by_id("tv-artwork")
        .and_then(|element| element.text_content())
        .map(|data| Artwork::read(&data))
        .unwrap_or_default();
    APP.with(|app| {
        *app.borrow_mut() = Some(App {
            document,
            artwork,
            settings,
            account: Account::default(),
            history,
            title: String::new(),
            query: String::new(),
            bands: Vec::new(),
            focus: Focus::default(),
            focused: None,
            restore: None,
            shown: 0,
            checks: Probe::ALL.into_iter().map(Check::waiting).collect(),
            frames: Frames::default(),
            last_frame: None,
            sample_until: 0.0,
            sampling: false,
            leaving: false,
            waiting: false,
            drawn: 0,
            recalled: false,
            kept: Vec::new(),
            controls: Controls::default(),
        });
    });
    ask_for_the_players_keys();
    show();
    report(probe::load(running_ms, now()));
    report(Frames::default().check());
    report(probe::engine());
    let settings = with(|app| app.settings.clone()).unwrap_or_default();
    report(probe::launch_info(&settings));
    run(Probe::Server);
    run(Probe::Player);
}
