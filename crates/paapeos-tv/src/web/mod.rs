//! The half that runs in the television: it puts the bands in the page,
//! moves focus with the keys, asks the server and runs the checks.
//!
//! It holds no rule of its own. What a key does is [`crate::focus`], where
//! the return key leads is [`crate::nav`], what a screen becomes is
//! [`crate::page`] and [`crate::draw`].

mod attention;
mod consoles;
mod detail;
mod failure;
mod follow;
mod games;
mod home;
mod house;
mod js;
mod media;
mod menu;
mod net;
mod pictures;
mod probe;
mod requests;
mod sent;
mod this_tv;
mod watch;

use crate::catalog::Library;
use crate::diagnosis::{Check, Frames, Probe};
use crate::draw::{self, Band, Look, Tab};
use crate::failure::{Action, Steps};
use crate::focus::{self, Focus, Key, Outcome, Position};
use crate::media::{Control, Target as MediaTarget};
use crate::nav::{self, Account, Back, Entry, History, Whoami};
use crate::page::{Leads, Part, Shape};
use crate::player::{Controls, Press};
use crate::settings::Settings;
use crate::signin;
use crate::words::{self, Tr};
use paapeos_core::presentation::i18n::Lang;
use paapeos_core::session::{
    DeviceAuthorization, DeviceCredential, DeviceRefusal, DeviceRefusalBody,
};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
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

/// Seconds more to wait between polls after each `slow_down` (RFC 8628 §3.5).
const SLOW_DOWN_SECS: u64 = 5;

/// A place of the application.
#[derive(Debug, Clone, PartialEq)]
enum Place {
    /// What the household watches.
    Home,
    /// This television: who is signed in, the house, signing out.
    ThisTv,
    /// The same, with the question of signing out open.
    SigningOut,
    /// Writing the address of the house.
    House,
    Search,
    /// The titles asked for that are on their way.
    Requests,
    /// The games of the house.
    Games,
    /// A chosen gaming computer, on its way to being played on.
    Play(crate::games::Computer),
    /// A chosen game of the gaming computers: where it is played.
    Game(crate::games::Game),
    /// A chosen console, on its way to being the one in the converter.
    Console(crate::consoles::Console),
    /// A game sent here, asked about over what was on the screen.
    Sent(paapeos_core::games::SentGame),
    /// The page of a series, a season, a film or an episode.
    Title {
        source: String,
        item: String,
        title: String,
    },
    Details(crate::page::Item),
    /// Signing in by approval from another device (ADR 12): the code is
    /// shown, and the credential collected when a person approves it.
    SignIn,
    /// The diagnosis page, for who develops the application: only the
    /// package's start setting opens it, and no key.
    Diagnosis,
    Media(MediaTarget),
    /// A report of a failure kept from before, shown again for consent.
    Report,
}

/// What `show` asks the server next.
enum Ask {
    /// What the household watches, with the credential to send (if signed
    /// in).
    Home(u32, String, Option<String>),
    /// A sign-in code to ask for and then poll.
    SignIn(u32, String),
    Media(u32, String, MediaTarget, Option<String>),
    /// What a place does by itself, with its own module.
    Work(Pin<Box<dyn Future<Output = ()>>>),
}

thread_local! {
    /// The language the application speaks, chosen once when it starts.
    static LANG: Cell<Lang> = const { Cell::new(Lang::En) };
}

/// The sentences in the viewer's language.
fn tr() -> Tr {
    words::words(LANG.get())
}

/// Chooses the language once, and says it on the page.
fn speak(document: &Document, package: Option<&str>) {
    let television =
        js::global(&["navigator", "language"]).and_then(|language| language.as_string());
    let lang = words::choose(package, television.as_deref());
    LANG.set(lang);
    if let Some(root) = document.document_element() {
        let _ = root.set_attribute("lang", lang.code());
    }
}

/// What an entry of the bar says, and where it leads.
fn offer(entry: Entry) -> (&'static str, Place) {
    match entry {
        Entry::Home => (tr().home, Place::Home),
        Entry::Games => (tr().games, Place::Games),
        Entry::Requests => (tr().requests, Place::Requests),
        Entry::Library => (tr().library, Place::Media(MediaTarget::Catalog)),
        Entry::Request => (tr().search, Place::Search),
        Entry::ThisTv => (tr().this_television, Place::ThisTv),
    }
}

struct App {
    document: Document,
    settings: Settings,
    /// What the signed-in account may open, as far as the server said.
    account: Account,
    /// Where each entry of the bar on the screen leads.
    offered: Vec<Place>,
    /// The libraries the server named, for the bar of places.
    libraries: Vec<Library>,
    /// The server said that it has nothing for this account to watch.
    nothing_to_watch: bool,
    /// The page of a title, and the source and library the title is in.
    within: Option<(Place, String, String)>,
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
    /// The failure the screen shows in the place of what was asked for.
    failure: Option<failure::Shown>,
    /// How many times the place was asked again by itself.
    tries: u32,
    /// The place is being asked again by itself: nothing on the screen says
    /// so.
    quiet: bool,
    /// The places visited, for a report.
    steps: Steps,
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
    /// A film, from its beginning and not from the point reached.
    Afresh(Place),
    /// A place of the bar: what was opened before is left.
    Turn(Place),
    /// Another season of the series on the screen.
    Season(String, String),
    Say(String),
    /// An address outside paapeOS.
    Link(String),
    Run(Probe),
    /// Another code to sign in with, in the place of the one that waits.
    NewCode,
    /// The field of the search, to be written in.
    Search,
    /// Search for what is written.
    Results,
    /// Go to the house at the address that is written.
    Connect,
    /// A letter of the search, or what takes some away.
    Write(Leads),
    /// A subtitle to ask of a manager, in a language.
    Subtitle(String, String),
    Back,
    Request(Leads),
    /// Something of the title about to be asked for.
    Pick(crate::asking::Pick),
    /// A request to take back, by its identifier.
    Withdraw(String),
    Playback(Control),
    /// Sign this television out: the question was answered.
    SignOut,
    /// Play the game that was sent here.
    Sent,
    /// End what a gaming computer streams for this account.
    GiveBack(crate::games::Computer),
    /// What the hand-over screen offers.
    Watch(Position),
    /// A tile of the screen of a failure.
    Failure(Action),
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
        if self.quiet {
            return;
        }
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
        self.failure = None;
        self.tries = 0;
        let bands = self.framed(bands);
        self.mark("busy", false);
        self.waiting = false;
        self.recalled = false;
        let here = self.drawn == self.shown;
        if !here || bands != self.bands || self.restore.is_some() {
            self.put(bands, !here, true);
        }
        let wrong = |band: &Band| matches!(band, Band::Message { wrong: true, .. });
        let place = self.history.current().clone();
        if matches!(
            place,
            Place::Home | Place::Media(_) | Place::Title { .. } | Place::Requests | Place::Games
        ) && !matches!(
            place,
            Place::Media(MediaTarget::Film { .. } | MediaTarget::Here { .. })
        ) && !self.bands.iter().any(wrong)
        {
            self.keep(place);
        }
    }

    /// Remembers what is on the screen as what the server says of `place`.
    fn keep(&mut self, place: Place) {
        self.kept.retain(|(kept, ..)| *kept != place);
        self.kept
            .push((place, self.title.clone(), self.bands.clone()));
        if self.kept.len() > KEPT {
            self.kept.remove(0);
        }
    }

    /// Adds things to the end of a row that is on the screen: the others and
    /// the focus stay where they are.
    fn lengthen(&mut self, row: usize, items: Vec<crate::page::Item>) {
        let Some(Band::Part(Part::Row(part))) = self.bands.get_mut(row) else {
            return;
        };
        let from = part.items.len();
        part.items.extend(items);
        if let Some(track) = self.element(&draw::track_id(row)) {
            let more = draw::items_html(&self.bands, row, from);
            let _ = track.insert_adjacent_html("beforeend", &more);
        }
        self.focus = self.focus.resized(&draw::lengths(&self.bands));
        self.keep(self.history.current().clone());
        self.show_focus();
        pictures::fill(self);
    }

    /// The same, and the words of waiting go. Over a place that was on the
    /// screen already nothing waited, and what is said there stays: why a
    /// film just left did not play.
    fn landed(&mut self, bands: Vec<Band>) {
        let waited = !self.recalled;
        self.arrived(bands);
        if waited {
            self.say("");
        }
    }

    /// The server could not be asked again: what it said before stays, and
    /// the last line says so. `false` when there is nothing to keep.
    fn stays(&mut self) -> bool {
        if !std::mem::take(&mut self.recalled) {
            return false;
        }
        self.mark("busy", false);
        self.say(tr().the_house_is_not_answering_this);
        true
    }

    /// The entries of the bar of places, with where each leads.
    fn places(&self) -> Vec<(Tab, Place)> {
        let mut places = Vec::new();
        let games = games::offered() && self.account.may_open(Entry::Games);
        let requests = follow::offered() && self.account.may_open(Entry::Requests);
        let others = usize::from(games) + usize::from(requests);
        let named = nav::named(self.libraries.len(), others);
        let nobody = self.account.who().is_some_and(Whoami::nobody);
        for entry in self.account.bar() {
            match entry {
                // Nor is there any library to open before somebody signs in.
                Entry::Library
                    if self.nothing_to_watch || (nobody && self.libraries.is_empty()) => {}
                Entry::Library if !self.libraries.is_empty() => {
                    for library in self.libraries.iter().take(named) {
                        let tab = Tab {
                            name: library.title.clone(),
                            look: Look::Library,
                            library: Some((library.source.clone(), library.library.clone())),
                            ..Tab::default()
                        };
                        places.push((tab, Place::Media(library.target())));
                    }
                    // Those there is no room for are with all of them.
                    if self.libraries.len() > named {
                        let (name, place) = offer(entry);
                        let name = name.to_owned();
                        places.push((
                            Tab {
                                name,
                                ..Tab::default()
                            },
                            place,
                        ));
                    }
                }
                Entry::Games if !games => {}
                Entry::Requests if !requests => {}
                entry => {
                    let (name, place) = offer(entry);
                    let tab = Tab {
                        name: name.to_owned(),
                        look: match entry {
                            Entry::Request => Look::Search,
                            Entry::ThisTv => Look::Gear,
                            _ => Look::Name,
                        },
                        ..Tab::default()
                    };
                    places.push((tab, place));
                }
            }
        }
        if let Some(here) = self.here(&places) {
            places[here].0.here = true;
        }
        places
    }

    /// The menu arrived after the screen was drawn: the bar changes in place,
    /// without asking the server for the place again or moving focus off it.
    fn refresh_bar(&mut self) {
        if self.bands.is_empty() || self.waiting || self.drawn != self.shown {
            return;
        }
        let before = self.bands.clone();
        let drawn = std::mem::take(&mut self.bands);
        let bands = self.framed(drawn);
        let lengths = draw::lengths(&bands);
        let in_bar = self.focus.position().filter(|_| self.focus.in_bar());
        let same = in_bar.and_then(|at| draw::same_place(&before, &bands, at.column));
        self.offered = self.places().into_iter().map(|(_, place)| place).collect();
        self.bands = bands;
        let mut focus = self.focus.resized(&lengths);
        if let Some(column) = same.filter(|_| focus.in_bar()) {
            focus.go(Position { row: 0, column });
        }
        self.focus = focus;
        self.render();
    }

    /// Which entry of the bar the person is in: the library of the title on
    /// the screen, else the nearest place behind it that is in the bar.
    fn here(&self, places: &[(Tab, Place)]) -> Option<usize> {
        let of = |source: &str, library: &str| {
            places.iter().position(|(_, place)| {
                matches!(place, Place::Media(MediaTarget::Library { source: s, library: l, .. })
                    if s == source && l == library)
            })
        };
        if let Some((page, source, library)) = &self.within {
            if page == self.history.current() {
                if let Some(at) = of(source, library) {
                    return Some(at);
                }
            }
        }
        self.history.trail().find_map(|behind| match behind {
            Place::Media(MediaTarget::Library {
                source, library, ..
            }) => of(source, library),
            _ => places.iter().position(|(_, place)| place == behind),
        })
    }

    /// Puts the bar of places, and the name of a place that has one, over
    /// its bands; over a film, nothing. Bands that have them get them anew.
    fn framed(&self, mut bands: Vec<Band>) -> Vec<Band> {
        bands.retain(|band| !matches!(band, Band::Bar(_) | Band::Heading(_)));
        let place = self.history.current();
        if matches!(
            place,
            // A house not chosen yet has no places.
            Place::House
                | Place::Play(_)
                | Place::Console(_)
                | Place::Sent(_)
                | Place::Media(MediaTarget::Film { .. } | MediaTarget::Here { .. })
        ) {
            return bands;
        }
        let named = matches!(
            place,
            Place::ThisTv
                | Place::SigningOut
                | Place::Search
                | Place::Requests
                | Place::Games
                | Place::Media(_)
                | Place::Diagnosis
        ) && !self.title.is_empty()
            && self.failure.is_none()
            // A game presented large is under the bar, which names the place.
            && !matches!(bands.first(), Some(Band::Hero(_)))
            && !matches!(bands.first(), Some(Band::Part(Part::Row(row))) if row.title == self.title);
        if named {
            bands.insert(0, Band::Heading(self.title.clone()));
        }
        let tabs = self.places().into_iter().map(|(tab, _)| tab).collect();
        bands.insert(0, Band::Bar(tabs));
        bands
    }

    /// The place on the screen, for the style of the page.
    fn place(&self) -> &'static str {
        match self.history.current() {
            Place::Home => "home",
            Place::ThisTv | Place::SigningOut => "this-tv",
            Place::House => "house",
            Place::Search => "search",
            Place::Requests => "requests",
            Place::Games => "games",
            Place::Play(_) | Place::Game(_) | Place::Console(_) => "play",
            Place::Sent(_) => "sent",
            Place::Title { .. } => "title",
            Place::Details(_) => "details",
            Place::SignIn => "sign-in",
            Place::Diagnosis => "diagnosis",
            Place::Media(MediaTarget::Film { .. } | MediaTarget::Here { .. }) => "film",
            Place::Media(_) => "library",
            Place::Report => "report",
        }
    }

    /// The place's name as a report says it.
    fn place_name(&self) -> &'static str {
        match self.place() {
            "sign-in" => "sign_in",
            "this-tv" => "this_tv",
            // Part of playing, for who reads a report.
            "sent" => "play",
            name => name,
        }
    }

    /// Draws new bands. `arrived` is false for the sentence shown while the
    /// server is asked, which must not use up where focus should return.
    fn put(&mut self, bands: Vec<Band>, fresh: bool, arrived: bool) {
        self.failure = None;
        self.place_bands(bands, fresh, arrived);
    }

    /// The same, leaving [`App::failure`] as it is: its own screens are
    /// drawn with it.
    fn place_bands(&mut self, bands: Vec<Band>, fresh: bool, arrived: bool) {
        let bands = self.framed(bands);
        let lengths = draw::lengths(&bands);
        let in_bar = self.focus.position().filter(|_| self.focus.in_bar());
        let same = in_bar.and_then(|at| draw::same_place(&self.bands, &bands, at.column));
        self.offered = self.places().into_iter().map(|(_, place)| place).collect();
        self.bands = bands;
        self.drawn = self.shown;
        self.waiting = false;
        self.focus = if fresh || self.restore.is_some() {
            let mut focus = match self.bands.first() {
                Some(bar @ Band::Bar(_)) => Focus::under_bar(&lengths, bar.start()),
                _ => Focus::new(&lengths),
            };
            for (row, band) in self.bands.iter().enumerate() {
                focus.enter_at(Position {
                    row,
                    column: band.start(),
                });
            }
            focus
        } else {
            let mut focus = self.focus.resized(&lengths);
            // Focus stays on the place it was on, wherever that went.
            if let Some(column) = same.filter(|_| focus.in_bar()) {
                focus.go(Position { row: 0, column });
            }
            focus
        };
        if arrived {
            if let Some(position) = self.restore.take() {
                self.focus.restore(position);
            }
        }
        self.render();
    }

    /// Draws the sheet of the sign-in place, the focus on what it offers.
    fn sheet(&mut self, sheet: signin::Pairing) {
        self.title = tr().sign_in.to_owned();
        self.put(vec![Band::Pairing(Box::new(sheet))], true, true);
    }

    /// Makes focus enter a row that just came at what is in use in it.
    fn enter(&mut self, row: usize) {
        let Some(column) = self.bands.get(row).map(Band::start) else {
            return;
        };
        let at = Position { row, column };
        self.focus.enter_at(at);
        self.slide(at);
        self.show_focus();
    }

    fn render(&mut self) {
        if let Some(root) = self.document.document_element() {
            let _ = root.set_attribute("data-place", self.place());
        }
        self.mark("failing", self.failure.is_some());
        self.mark(
            "sheet",
            self.failure.as_ref().is_some_and(failure::Shown::sheet),
        );
        // A long title takes a smaller face, to leave room under it.
        let long = self
            .bands
            .iter()
            .any(|band| matches!(band, Band::Message { title, .. } if title.chars().count() > 34));
        self.mark("long", long);
        // A title with subtitles has them beside its words.
        let beside = self.bands.iter().any(
            |band| matches!(band, Band::Part(Part::Row(row)) if row.shape == Shape::Subtitles),
        );
        self.mark("beside", beside);
        if let Some(places) = self.element("places") {
            places.set_inner_html(&draw::bar_html(&self.bands));
        }
        if let Some(bands) = self.element("bands") {
            bands.set_inner_html(&draw::html(&self.bands));
        }
        if let Some(title) = self.element("title") {
            title.set_text_content(Some(&self.title));
        }
        if let Some(place) = self.element("where") {
            // Only the diagnosis page has the address on top.
            let address = (*self.history.current() == Place::Diagnosis)
                .then(|| self.settings.server.as_deref().unwrap_or("no server"));
            place.set_text_content(address);
        }
        self.focused = None;
        // Every row stands where it was left.
        for row in 0..self.bands.len() {
            let column = self.focus.column_of(row);
            if column > 0 {
                self.slide(Position { row, column });
            }
        }
        self.show_focus();
        pictures::fill(self);
    }

    /// Slides a row sideways so that a thing of it is on the screen.
    fn slide(&self, at: Position) {
        let last = self.bands.get(at.row).map_or(0, Band::length);
        let thing = |column| self.element(&draw::item_id(Position { column, ..at }));
        let (Some(track), Some(view), Some(last)) = (
            self.element(&draw::track_id(at.row)),
            self.element("view"),
            thing(last.saturating_sub(1)),
        ) else {
            return;
        };
        let before = at
            .column
            .checked_sub(1)
            .and_then(thing)
            .map_or(0, |item| item.offset_left());
        let margins = view.client_width() / 10;
        let shift = focus::slide_along(
            before,
            last.offset_left() + last.offset_width(),
            view.client_width() - margins,
        );
        let _ = track
            .style()
            .set_property("transform", &format!("translateX(-{shift}px)"));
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
        self.mark("on-bar", self.focus.in_bar());
        if matches!(
            self.history.current(),
            Place::Media(MediaTarget::Here { .. })
        ) {
            // Over a film nothing slides: what there is to choose shows
            // while focus is in it.
            self.mark("choosing", at.row > 0);
            return;
        }

        self.slide(at);
        // The bar of places does not move, and is over the first row.
        let shift = if self.focus.in_bar() {
            0
        } else {
            let rows: Vec<HtmlElement> = (0..=at.row)
                .filter_map(|row| self.element(&draw::band_id(row)))
                .collect();
            // The first row in sight stands a little under the bar.
            let air = view.client_width() / 80;
            let tops: Vec<i32> = rows.iter().map(|band| band.offset_top() - air).collect();
            let bottom = rows
                .last()
                .map_or(0, |band| band.offset_top() + band.offset_height());
            focus::slide_up(
                &tops,
                bottom,
                view.client_height(),
                view.client_width() / 20,
                bands.offset_height().max(bottom),
            )
        };
        let _ = bands
            .style()
            .set_property("transform", &format!("translateY(-{shift}px)"));
        self.mark("deep", shift > 0);
    }

    fn act(&self, at: Position) -> Act {
        if matches!(
            self.history.current(),
            Place::Media(MediaTarget::Film { .. })
        ) {
            return Act::Watch(at);
        }
        let Some(band) = self.bands.get(at.row) else {
            return Act::Nothing;
        };
        if let Some(shown) = &self.failure {
            if !matches!(band, Band::Bar(_)) {
                return shown.action(at.column).map_or(Act::Nothing, Act::Failure);
            }
        }
        if let Some(item) = band.items().get(at.column) {
            return self.lead(item, band.at_once());
        }
        match band {
            // As it was drawn: what the server said since may change it.
            Band::Bar(_) => self
                .offered
                .get(at.column)
                .map_or(Act::Nothing, |place| Act::Turn(place.clone())),
            Band::Check(check) => Act::Run(check.probe),
            _ => Act::Nothing,
        }
    }

    /// Where a thing leads. A film chosen where there are only words shows
    /// its details first, unless it is watched `at_once`.
    fn lead(&self, item: &crate::page::Item, at_once: bool) -> Act {
        match &item.leads {
            Leads::Title {
                source,
                item,
                title,
            } => Act::Go(Place::Title {
                source: source.clone(),
                item: item.clone(),
                title: title.clone(),
            }),
            Leads::Season { source, item } => Act::Season(source.clone(), item.clone()),
            // From elsewhere it leads to the letters; there, and where the
            // address is written, it is the field.
            Leads::Search if !matches!(self.history.current(), Place::Search | Place::House) => {
                Act::Go(Place::Search)
            }
            Leads::Search => Act::Search,
            Leads::Results => Act::Results,
            Leads::House => Act::Go(Place::House),
            Leads::Connect => Act::Connect,
            write @ (Leads::Type(_) | Leads::Erase | Leads::Clear) => Act::Write(write.clone()),
            Leads::Subtitle { source, language } => Act::Subtitle(source.clone(), language.clone()),
            Leads::Back => Act::Back,
            Leads::SignIn if *self.history.current() == Place::SignIn => Act::NewCode,
            Leads::SignIn => Act::Go(Place::SignIn),
            Leads::SignOut if *self.history.current() == Place::SigningOut => Act::SignOut,
            Leads::SignOut => Act::Go(Place::SigningOut),
            Leads::Request { .. } | Leads::Media(MediaTarget::Film { .. })
                if !at_once && !matches!(self.history.current(), Place::Details(_)) =>
            {
                Act::Go(Place::Details(item.clone()))
            }
            request @ Leads::Request { .. } => Act::Request(request.clone()),
            Leads::Choose(pick) => Act::Pick(pick.clone()),
            // Always asked first, wherever its card is.
            Leads::Withdraw(_) if !matches!(self.history.current(), Place::Details(_)) => {
                Act::Go(Place::Details(item.clone()))
            }
            Leads::Withdraw(request) => Act::Withdraw(request.clone()),
            Leads::Media(target) => Act::Go(Place::Media(target.clone())),
            Leads::Afresh(target) => Act::Afresh(Place::Media(target.clone())),
            Leads::Playback(control) => Act::Playback(control.clone()),
            Leads::Address(address) => Act::Link(address.clone()),
            Leads::Play(crate::games::Play::Computer(computer)) => {
                Act::Go(Place::Play(computer.clone()))
            }
            Leads::Play(crate::games::Play::Game(game)) => Act::Go(Place::Game(game.clone())),
            Leads::Play(crate::games::Play::GiveBack(computer)) => Act::GiveBack(computer.clone()),
            Leads::Play(crate::games::Play::Console(console)) => {
                Act::Go(Place::Console(console.clone()))
            }
            Leads::Play(crate::games::Play::Title(title)) => Act::Say(games::open_title(title)),
            Leads::Sent => Act::Sent,
            Leads::Nowhere => Act::Go(Place::Details(item.clone())),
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

/// The package names no house, or not one it can use: the diagnosis page
/// says which.
fn no_house() -> Band {
    message(
        tr().this_television_is_not_connected_to,
        tr().whoever_looks_after_the_house_has,
        None,
        true,
    )
}

/// Draws the current place, asking the server when it is one of its own.
fn show() {
    let ask = with(|app| {
        app.shown += 1;
        // Nothing but its address can be asked of a house nobody named.
        if app.settings.server.is_none()
            && !matches!(app.history.current(), Place::Diagnosis | Place::House)
        {
            app.history = History::new(Place::House);
        }
        app.waiting = false;
        app.recalled = false;
        if !app.quiet {
            app.failure = None;
            app.tries = 0;
            let name = app.place_name();
            app.steps.visit(name);
        }
        for class in ["playing", "quiet", "paused", "choosing", "busy", "handover"] {
            app.mark(class, false);
        }
        match app.history.current().clone() {
            Place::ThisTv => return Some(this_tv::show(app)),
            Place::SigningOut => {
                this_tv::draw(app);
                app.say("");
                return None;
            }
            Place::House => {
                house::show(app);
                return None;
            }
            Place::Search => return requests::show(app),
            Place::Details(item) => return requests::details(app, item),
            Place::Report => {
                app.title = String::new();
                app.say("");
                failure::kept(app);
                return None;
            }
            Place::Requests => return follow::show(app),
            Place::Games => return games::show(app),
            Place::Play(computer) => return games::computer(app, computer),
            Place::Game(game) => return games::game(app, &game),
            Place::Console(console) => return consoles::show(app, console),
            Place::Sent(game) => {
                sent::show(app, &game);
                return None;
            }
            Place::Title {
                source,
                item,
                title,
            } => return detail::show(app, source, item, title),
            Place::Diagnosis => {
                app.title = "Diagnosis".to_owned();
                app.put(app.check_bands(), true, true);
                app.say("Up and down move. The centre key runs a check again. Return goes back.");
                return None;
            }
            Place::SignIn => {
                app.title = tr().sign_in.to_owned();
                app.say("");
                let Some(server) = app.settings.server.clone() else {
                    app.put(vec![no_house()], true, true);
                    return None;
                };
                // A sheet that is there stays until the next one is ready, and
                // the focus on it.
                let there = |band: &Band| matches!(band, Band::Pairing(_));
                if app.failure.is_none() && app.bands.iter().any(there) {
                    app.drawn = app.shown;
                } else if !app.quiet {
                    app.sheet(signin::asking(&[tr().getting_a_code], tr()));
                }
                return Some(Ask::SignIn(app.shown, server));
            }
            Place::Media(target) => {
                app.title = match &target {
                    MediaTarget::Catalog => tr().library.into(),
                    MediaTarget::Library { title, .. }
                    | MediaTarget::Film { title, .. }
                    | MediaTarget::Here { title, .. } => title.clone(),
                };
                let Some(server) = app.settings.server.clone() else {
                    app.put(vec![no_house()], true, true);
                    return None;
                };
                if let MediaTarget::Film { title, .. } = &target {
                    watch::opening(app, title);
                } else if let MediaTarget::Here { title, .. } = &target {
                    watch::preparing(app, title);
                } else if app.recall() {
                    app.say("");
                } else {
                    app.wait(tr().opening_the_library);
                }
                return Some(Ask::Media(
                    app.shown,
                    server,
                    target,
                    app.settings.credential.clone(),
                ));
            }
            Place::Home => {
                app.title = tr().home.to_owned();
            }
        }
        app.say("");
        let Some(server) = app.settings.server.clone() else {
            app.put(vec![no_house()], true, true);
            return None;
        };
        if !app.recall() {
            app.wait(tr().opening);
        }
        let credential = app.settings.credential.clone();
        Some(Ask::Home(app.shown, server, credential))
    })
    .flatten();
    with(|app| app.quiet = false);
    match ask {
        Some(Ask::Home(shown, server, credential)) => {
            spawn_local(home::show(shown, server, credential))
        }
        Some(Ask::SignIn(shown, server)) => spawn_local(signin(shown, server)),
        Some(Ask::Media(shown, server, target, credential)) => {
            spawn_local(load_media(shown, server, target, credential))
        }
        Some(Ask::Work(work)) => spawn_local(work),
        None => {}
    }
}

async fn load_media(shown: u32, server: String, target: MediaTarget, credential: Option<String>) {
    if let MediaTarget::Film { .. } = &target {
        watch::hand_over(shown, server, target, credential).await;
        return;
    }
    if let MediaTarget::Here { title, begun, .. } = &target {
        let title = title.clone();
        let goes_on = watch::goes_on(*begun);
        let answer = match media::ticket(&server, &target, credential.as_deref()).await {
            Ok(ticket) => media::start(&server, ticket, shown)
                .await
                .map_err(net::Failure::Unreadable),
            Err(failure) => Err(failure),
        };
        open_film(shown, &server, &title, goes_on, answer);
        return;
    }
    let answer = media::browse(&server, &target, credential.as_deref()).await;
    let sign_in = with(|app| {
        if app.shown != shown {
            return false;
        }
        let bands = match answer {
            Ok(bands) if bands.is_empty() => {
                vec![message(tr().library, tr().nothing_here_yet, None, false)]
            }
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
                failure::screen(app, &failure);
                return false;
            }
        };
        app.landed(bands);
        false
    });
    if sign_in == Some(true) {
        show();
    }
}

/// Shows a film that began, with its controls over it, or goes back to the
/// page it was chosen from and says there why it did not. One that was begun
/// goes on by `goes_on` milliseconds, to the point reached.
fn open_film(
    shown: u32,
    server: &str,
    title: &str,
    goes_on: Option<i32>,
    answer: Result<Vec<Band>, net::Failure>,
) {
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
            // Why the film did not play here, in the player's own words.
            Err(net::Failure::Unreadable(why)) => Next::Refused(why),
            Err(failure) => Next::Refused(failure::line(app.place_name(), &failure)),
        }
    });
    match next {
        Some(Next::Play) => {
            // A player that refuses plays it from the beginning, which can be
            // seen: nothing is said.
            if let Some(by) = goes_on {
                let _ = media::control(Control::Jump(by));
            }
            media::mark_current();
            media::follow(shown);
        }
        Some(Next::SignIn) => show(),
        Some(Next::Refused(why)) => {
            let why = watch::failed_here(why);
            back();
            with(|app| app.say(&why));
        }
        Some(Next::Nothing) | None => {}
    }
}

/// Forgets a credential the server no longer accepts, with what was known of
/// its account and what it searched for, and goes to the code screen.
fn sign_out(app: &mut App, server: &str) {
    app.settings.credential = None;
    app.account = Account::default();
    app.account.signed_in_as(Whoami::default());
    follow::forget();
    requests::forget();
    sent::forget();
    app.query.clear();
    app.within = None;
    games::forget();
    app.libraries.clear();
    app.kept.clear();
    app.nothing_to_watch = false;
    forget_credential(server);
    app.history.open(Place::SignIn, Position::default());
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

/// Draws `sheet`, when the sign-in place is still the one of `shown`.
fn signin_sheet(shown: u32, sheet: signin::Pairing) {
    with(|app| {
        if app.shown == shown && *app.history.current() == Place::SignIn {
            app.sheet(sheet);
        }
    });
}

/// The server could not be asked while signing in.
fn signin_unanswered(shown: u32, failure: &net::Failure) {
    with(|app| {
        if app.shown == shown && *app.history.current() == Place::SignIn {
            app.title = tr().sign_in.to_owned();
            failure::screen(app, failure);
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

/// The television's model, as its platform says it: the product information
/// of Tizen, or what the host of the page hands over on Android TV.
fn model() -> Option<String> {
    let ask = |object, method| js::call(&object, method, &[]).ok()?.as_string();
    js::global(&["webapis", "productinfo"])
        .and_then(|product| ask(product, "getModel"))
        .or_else(|| ask(js::android_bridge()?, "model"))
}

/// How the wait for one code ended.
enum Waited {
    /// Nobody answered it in this many seconds.
    Expired(u64),
    /// There is nothing more to do here: the television is signed in, or the
    /// screen says why it is not, or shows another place.
    Over,
}

/// Asks for a sign-in code, shows it, and polls until a person approves it
/// (ADR 12): then the credential is kept and the place that asked for
/// sign-in is shown again with it. A code that nobody answered is asked for
/// again, a number of times; then the television waits for its remote.
async fn signin(shown: u32, server: String) {
    let (mut renewed, mut waited) = (0, 0);
    while let Some(authorization) = signin_code(shown, &server).await {
        let Waited::Expired(seconds) = signin_wait(shown, &server, authorization).await else {
            return;
        };
        waited += seconds;
        if renewed == signin::RENEWALS {
            let ended = signin::Ended::Expired(waited);
            signin_sheet(shown, signin::ended(ended, tr()));
            return;
        }
        renewed += 1;
    }
}

/// The code that waits for approval: the one this television already asked
/// for, else a new one. `None` once the screen says why there is none, or
/// shows another place.
async fn signin_code(shown: u32, server: &str) -> Option<DeviceAuthorization> {
    let room = with(|app| app.settings.name.clone()).flatten();
    let name = signin::device_name(model().as_deref(), room.as_deref(), tr());
    let asked = format!("client_id=paapeos-tv&device_name={}", form_escape(&name));
    loop {
        if !still_signing_in(shown) {
            return None;
        }
        if let Some(grant) = pending(server) {
            return Some(grant);
        }
        let failure = match net::text(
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
                    save_pending(server, Some(&authorization));
                    return Some(authorization);
                }
                Err(problem) => net::Failure::Unreadable(problem.to_string()),
            },
            Ok((429, _)) => {
                let lines = [
                    tr().too_many_requests,
                    tr().this_television_tries_again_in_one,
                ];
                signin_sheet(shown, signin::asking(&lines, tr()));
                js::sleep(60_000).await;
                continue;
            }
            Ok((status, body)) => net::Failure::Status(status, body),
            Err(failure) => failure,
        };
        signin_unanswered(shown, &failure);
        return None;
    }
}

/// Shows the code of `authorization` and polls until it is answered or over.
async fn signin_wait(shown: u32, server: &str, authorization: DeviceAuthorization) -> Waited {
    if !still_signing_in(shown) {
        return Waited::Over;
    }
    signin_sheet(shown, signin::pairing(&authorization, tr()));
    let mut interval = authorization.interval.max(1);
    let mut waited = 0_u64;
    let failure = loop {
        if waited >= authorization.expires_in {
            save_pending(server, None);
            return Waited::Expired(authorization.expires_in);
        }
        let wait_ms = i32::try_from(interval.saturating_mul(1000)).unwrap_or(i32::MAX);
        js::sleep(wait_ms).await;
        waited = waited.saturating_add(interval);
        if !still_signing_in(shown) {
            return Waited::Over;
        }
        let body = format!(
            "grant_type={}&device_code={}",
            form_escape(DEVICE_GRANT),
            form_escape(&authorization.device_code)
        );
        let answer = net::text(
            "POST",
            &format!("{server}/api/v1/device/token"),
            Some(&body),
            None,
            Some("application/x-www-form-urlencoded"),
        )
        .await;
        if !still_signing_in(shown) {
            return Waited::Over;
        }
        match answer {
            Ok((status, body)) if (200..300).contains(&status) => {
                match serde_json::from_str::<DeviceCredential>(&body) {
                    Ok(credential) => {
                        signed_in(server, credential.access_token);
                        return Waited::Over;
                    }
                    Err(problem) => break net::Failure::Unreadable(problem.to_string()),
                }
            }
            Ok((status, body)) => {
                let Ok(refusal) = serde_json::from_str::<DeviceRefusalBody>(&body) else {
                    break net::Failure::Status(status, body);
                };
                let ended = match refusal.error {
                    DeviceRefusal::AuthorizationPending => continue,
                    DeviceRefusal::SlowDown => {
                        interval = interval.saturating_add(SLOW_DOWN_SECS);
                        continue;
                    }
                    DeviceRefusal::ExpiredToken => {
                        save_pending(server, None);
                        return Waited::Expired(waited);
                    }
                    DeviceRefusal::AccessDenied if refusal.mismatch => signin::Ended::Mismatch,
                    DeviceRefusal::AccessDenied => signin::Ended::Refused,
                    _ => signin::Ended::NotTaken,
                };
                save_pending(server, None);
                signin_sheet(shown, signin::ended(ended, tr()));
                return Waited::Over;
            }
            // The server or the network is away for a moment: the code is
            // still good until it expires.
            Err(net::Failure::NoAnswer(_)) => {}
            Err(failure) => break failure,
        }
    };
    signin_unanswered(shown, &failure);
    Waited::Over
}

/// Keeps the credential collected for `server`, and shows the place that
/// asked for the sign-in again.
fn signed_in(server: &str, credential: String) {
    let returned = with(|app| {
        save_pending(server, None);
        keep_credential(server, &credential);
        app.settings.credential = Some(credential);
        app.account = Account::default();
        match app.history.back() {
            Back::Returned(position) => {
                app.restore = Some(position);
                true
            }
            // The sign-in screen is only ever opened from a place, so there
            // is one behind it.
            Back::Leave => false,
        }
    });
    let refresh = with(|app| {
        app.settings
            .server
            .clone()
            .map(|server| (server, app.settings.credential.clone()))
    });
    if let Some((server, credential)) = refresh.flatten() {
        menu::refresh(server, credential);
    }
    if returned == Some(true) {
        show();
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

/// Whether the address of the house is being written.
fn at_the_address() -> bool {
    with(|app| *app.history.current() == Place::House).unwrap_or(false)
}

fn on_key(event: &KeyboardEvent) {
    if event
        .target()
        .is_some_and(|e| e.is_instance_of::<web_sys::HtmlInputElement>())
    {
        match event.key_code() {
            13 | 65376 => {
                event.prevent_default();
                if at_the_address() {
                    house::submit();
                } else {
                    requests::submit_search();
                }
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
    // The search has its letters beside its answers.
    if with(|app| requests::across(app, key)).unwrap_or(false) {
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
            with(|app| {
                app.show_focus();
                games::walked(app);
            });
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
        Some(way @ (Act::Go(_) | Act::Afresh(_))) => {
            watch::chosen_afresh(matches!(way, Act::Afresh(_)));
            if let Act::Go(place) | Act::Afresh(place) = way {
                with(|app| app.history.open(place, at));
                show();
            }
        }
        Some(Act::Turn(place)) => {
            with(|app| {
                let left_at = app.focus.on_place();
                app.restore = app.history.turn(place, left_at);
            });
            show();
        }
        Some(Act::Season(source, season)) => detail::turn(source, season),
        Some(Act::Say(text)) => {
            with(|app| app.say(&text));
        }
        Some(Act::Link(address)) => games::link(address),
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
        Some(Act::Search) => requests::edit(),
        Some(Act::Results) => requests::see_results(),
        Some(Act::Connect) => house::connect(),
        Some(Act::Write(key)) => {
            if at_the_address() {
                house::write(&key);
            } else {
                requests::write(&key);
            }
        }
        Some(Act::Subtitle(source, language)) => follow::ask_subtitle(source, language),
        Some(Act::Request(request)) => requests::submit(request),
        Some(Act::Pick(pick)) => requests::pick(&pick),
        Some(Act::Withdraw(request)) => requests::withdraw(&request),
        Some(Act::NewCode) => {
            if let Some(server) = with(|app| app.settings.server.clone()).flatten() {
                save_pending(&server, None);
            }
            show();
        }
        Some(Act::SignOut) => this_tv::sign_out(),
        Some(Act::Sent) => sent::chosen(),
        Some(Act::GiveBack(computer)) => games::give_back(computer),
        Some(Act::Watch(at)) => watch::choose(at),
        Some(Act::Failure(action)) => failure::choose(action, at),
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
        let there = app.focus.go(at);
        app.show_focus();
        there
    }) == Some(true)
    {
        activate(at);
    }
}

fn back() {
    // What a failure opened leads back to it, not out of the place.
    if failure::close() {
        return;
    }
    sent::declined();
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
    let leave = with(|app| {
        // Behind the code there may only be a place that asks for it again.
        let back = if *app.history.current() == Place::SignIn {
            app.history.back_if(|place| *place == Place::ThisTv)
        } else {
            app.history.back()
        };
        match back {
            Back::Returned(position) => {
                app.restore = Some(position);
                None
            }
            Back::Leave => Some(std::mem::replace(&mut app.leaving, true)),
        }
    })
    .flatten();
    match leave {
        None => show(),
        Some(false) => {
            with(|app| app.say(tr().press_return_again_to_leave_paapeos));
        }
        Some(true) => {
            let left = js::global(&["tizen", "application"])
                .ok_or_else(String::new)
                .and_then(|application| js::call(&application, "getCurrentApplication", &[]))
                .and_then(|current| js::call(&current, "exit", &[]))
                .or_else(|why| {
                    let bridge = js::android_bridge().ok_or(why)?;
                    js::call(&bridge, "exitApp", &[])
                });
            if left.is_err() {
                with(|app| app.say(tr().use_the_televisions_home_key_to));
            }
        }
    }
}

/// Measures frames for a while after a key, for the diagnosis page.
fn sample() {
    let start = with(|app| {
        if !app.settings.start_at_diagnosis {
            return false;
        }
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

/// Keeps the clock beside the bar of places and the countdowns of a screen,
/// each counted by this television's own clock.
async fn tell_the_time() {
    loop {
        let time = js_sys::Date::new_0();
        let now = (js_sys::Date::now() / 1000.0) as u64;
        with(|app| {
            if let Some(clock) = app.element("clock") {
                let text = format!("{:02}:{:02}", time.get_hours(), time.get_minutes());
                clock.set_text_content(Some(&text));
            }
            let mut shown = Vec::new();
            for (row, band) in app.bands.iter().enumerate() {
                if let Band::Part(Part::Countdown {
                    ends_at, seconds, ..
                }) = band
                {
                    let Some(end) = paapeos_core::model::time::unix(ends_at) else {
                        continue;
                    };
                    let total = u64::from((*seconds).max(1));
                    let left = end.saturating_sub(now).min(total);
                    let done = end <= now;
                    let fig = paapeos_core::presentation::format::timer(
                        u32::try_from(left).unwrap_or(u32::MAX),
                    );
                    shown.push((row, fig, left, total, done));
                }
            }
            for (row, fig, left, total, done) in shown {
                if let Some(action) = app.element(&format!("cd-fig-{row}")) {
                    if action.text_content().as_deref() != Some(fig.as_str()) {
                        action.set_text_content(Some(&fig));
                    }
                }
                let offset = 339.292 * (1.0 - left as f64 / total as f64);
                if let Some(arc) = app.document.get_element_by_id(&format!("cd-arc-{row}")) {
                    let _ = arc.set_attribute("stroke-dashoffset", &format!("{offset:.3}"));
                }
                if done {
                    if let Some(words) = app.element(&format!("cd-done-{row}")) {
                        if words.text_content().is_none_or(|said| said.is_empty()) {
                            words.set_text_content(Some(tr().time_is_up));
                        }
                    }
                    if let Some(act) = app.element(&format!("cd-act-{row}")) {
                        let _ = act.remove_attribute("hidden");
                    }
                }
            }
        });
        js::sleep(1_000).await;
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
    speak(&document, settings.lang.as_deref());
    if settings.server.is_none() && settings.server_error.is_none() {
        settings.server = house::stored();
        settings.chosen_here = settings.server.is_some();
    }
    settings.credential = settings.server.as_deref().and_then(stored_credential);
    let mut history = History::new(Place::Home);
    if settings.start_at_diagnosis {
        history.open(Place::Diagnosis, Position::default());
    } else if settings
        .server
        .as_deref()
        .and_then(failure::stored)
        .is_some()
    {
        history.open(Place::Report, Position::default());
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

    APP.with(|app| {
        *app.borrow_mut() = Some(App {
            document,
            settings,
            account: Account::default(),
            offered: Vec::new(),
            libraries: Vec::new(),
            nothing_to_watch: false,
            within: None,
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
            failure: None,
            tries: 0,
            quiet: false,
            steps: Steps::default(),
        });
    });
    let settings_at_start = with(|app| app.settings.clone()).unwrap_or_default();
    ask_for_the_players_keys();
    spawn_local(tell_the_time());
    spawn_local(sent::listen());
    if !settings_at_start.start_at_diagnosis {
        if let Some(server) = settings_at_start.server.clone() {
            menu::refresh(server, settings_at_start.credential.clone());
        }
    }
    show();
    // The checks are the diagnosis page's: nobody else waits for them.
    if !settings_at_start.start_at_diagnosis {
        return;
    }
    report(probe::load(running_ms, now()));
    report(Frames::default().check());
    report(probe::engine());
    report(probe::launch_info(&settings_at_start));
    run(Probe::Server);
    run(Probe::Player);
}
