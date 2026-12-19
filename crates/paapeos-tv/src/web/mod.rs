//! The half that runs in the television: it puts the bands in the page,
//! moves focus with the keys, asks the server and runs the checks.
//!
//! It holds no rule of its own. What a key does is [`crate::focus`], where
//! the return key leads is [`crate::nav`], what a screen becomes is
//! [`crate::page`] and [`crate::draw`].

mod js;
mod net;
mod probe;

use crate::diagnosis::{Check, Frames, Probe};
use crate::draw::{self, Band};
use crate::focus::{Focus, Key, Outcome, Position};
use crate::nav::{Back, History};
use crate::page::{module_place, Leads, Page, Part};
use crate::settings::Settings;
use paapeos_core::model::Module;
use paapeos_core::presentation::ui::{Screen, Target};
use std::cell::RefCell;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;
use web_sys::{Document, HtmlElement, KeyboardEvent};

/// How long after a key frames are measured: the time focus takes to move
/// and the page to settle.
const SAMPLE_MS: f64 = 700.0;

/// A place of the application.
#[derive(Debug, Clone, PartialEq)]
enum Place {
    /// The menu, and what the household watches.
    Home,
    /// A place of the server, sent back to it as a screen carried it.
    Screen(Target),
    /// The diagnosis page.
    Diagnosis,
}

/// The application's own menu, on the home screen.
fn menu() -> [(&'static str, Place); 3] {
    [
        ("Overview", Place::Screen(module_place(Module::Overview))),
        ("Apps", Place::Screen(module_place(Module::Apps))),
        ("Diagnosis", Place::Diagnosis),
    ]
}

struct App {
    document: Document,
    settings: Settings,
    history: History<Place>,
    title: String,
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
}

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

    /// The bands of a place of the server: the menu above them at home.
    fn framed(&self, bands: Vec<Band>) -> Vec<Band> {
        let mut framed = Vec::new();
        if *self.history.current() == Place::Home {
            framed.push(Band::Menu(
                menu().iter().map(|(name, _)| (*name).to_owned()).collect(),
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
        if let Some(title) = self.element("title") {
            title.set_text_content(Some(&self.title));
        }
        if let Some(place) = self.element("where") {
            place.set_text_content(Some(self.settings.server.as_deref().unwrap_or("no server")));
        }
        self.focused = None;
        self.show_focus();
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
        match self.bands.get(at.row) {
            Some(Band::Menu(_)) => menu()
                .into_iter()
                .nth(at.column)
                .map_or(Act::Nothing, |(_, place)| Act::Go(place)),
            Some(Band::Part(Part::Row(row))) => {
                match row.items.get(at.column).map(|item| &item.leads) {
                    Some(Leads::Place(target)) => Act::Go(Place::Screen(target.clone())),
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
                    _ => Act::Nothing,
                }
            }
            Some(Band::Check(check)) => Act::Run(check.probe),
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
        let target = match app.history.current().clone() {
            Place::Diagnosis => {
                app.title = "Diagnosis".to_owned();
                app.put(app.check_bands(), true, true);
                app.say("Up and down move. The centre key runs a check again. Return goes back.");
                return None;
            }
            Place::Home => {
                app.title = "Home".to_owned();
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
        let bands = app.framed(vec![message(
            "",
            "Asking the server\u{2026}",
            Some(server.clone()),
            false,
        )]);
        app.put(bands, true, false);
        Some((app.shown, server, target))
    })
    .flatten();
    if let Some((shown, server, target)) = ask {
        spawn_local(load(shown, server, target));
    }
}

async fn load(shown: u32, server: String, target: Target) {
    let answer = match &target {
        // A module's own screen has an address of its own, read with GET.
        Target::Module { module } => match serde_json::to_value(module) {
            Ok(serde_json::Value::String(slug)) => {
                net::json::<Screen>("GET", &format!("{server}/api/v1/ui/{slug}"), None).await
            }
            _ => Err(net::Failure::Unreadable("a module with no name".to_owned())),
        },
        place => match serde_json::to_string(place) {
            Ok(body) => {
                net::json::<Screen>("POST", &format!("{server}/api/v1/ui/open"), Some(&body)).await
            }
            Err(problem) => Err(net::Failure::Unreadable(problem.to_string())),
        },
    };
    with(|app| {
        if app.shown != shown {
            return;
        }
        let bands = match answer {
            Ok(screen) => {
                let page = Page::from_screen(&screen);
                if *app.history.current() != Place::Home {
                    app.title = page.title;
                }
                if page.parts.is_empty() {
                    vec![message(
                        &screen.title,
                        "The server sent nothing this prototype draws.",
                        None,
                        false,
                    )]
                } else {
                    page.parts.into_iter().map(Band::Part).collect()
                }
            }
            Err(failure) => {
                let (text, detail) = failure.words();
                vec![message(&server, &text, detail, true)]
            }
        };
        let bands = app.framed(bands);
        app.put(bands, false, true);
    });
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

fn on_key(event: &KeyboardEvent) {
    let key = Key::from_code(event.key_code());
    if key == Key::Other {
        return;
    }
    event.prevent_default();
    sample();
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
        Some(Outcome::Open(at)) => match with(|app| app.act(at)) {
            Some(Act::Go(place)) => {
                with(|app| app.history.open(place, at));
                show();
            }
            Some(Act::Say(text)) => {
                with(|app| app.say(&text));
            }
            Some(Act::Run(probe)) => run(probe),
            Some(Act::Nothing) | None => {}
        },
        Some(Outcome::Back) => back(),
        Some(Outcome::Stayed | Outcome::Ignored) | None => {}
    }
}

fn back() {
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
    let settings = Settings::read(meta, &query);
    let mut history = History::new(Place::Home);
    if settings.start_at_diagnosis {
        history.open(Place::Diagnosis, Position::default());
    }

    let key_down = Closure::<dyn FnMut(KeyboardEvent)>::new(|event: KeyboardEvent| on_key(&event));
    let _ = document.add_event_listener_with_callback("keydown", key_down.as_ref().unchecked_ref());
    // The listener lives as long as the page.
    key_down.forget();
    ON_FRAME.with(|slot| *slot.borrow_mut() = Some(Closure::new(on_frame)));

    APP.with(|app| {
        *app.borrow_mut() = Some(App {
            document,
            settings,
            history,
            title: String::new(),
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
        });
    });
    show();
    report(probe::load(running_ms, now()));
    report(Frames::default().check());
    report(probe::engine());
    let settings = with(|app| app.settings.clone()).unwrap_or_default();
    report(probe::launch_info(&settings));
    run(Probe::Server);
    run(Probe::Player);
}
