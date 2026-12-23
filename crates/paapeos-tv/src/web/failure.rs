//! The screen of a failure (ADR 60), in the place of what the current place
//! would show: what happened in the viewer's language, what can be done, the
//! code, what the machine said, and the report a person may send. A kind that
//! passes by itself is asked again without a key.
//!
//! What it says and offers is [`crate::failure`].

use super::{back, js, net, show, with, App, Band, Part, Place, Position};
use crate::failure::{self as rules, Action, Outcome, Words};
use crate::nav::Entry;
use crate::page::{module_place, Item, Row, Shape};
use paapeos_core::failure::Report;
use paapeos_core::model::Module;
use paapeos_core::presentation::i18n::Lang;
use wasm_bindgen_futures::spawn_local;

/// Where a report that could not be sent waits for the next start.
const KEPT_REPORT: &str = "paapeos-tv-report";

/// Which of the screens of a failure is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    /// What happened and what can be done.
    Screen,
    /// What the machine said.
    Details,
    /// What would be sent.
    Report,
    /// What became of sending it, in a sentence.
    Told(&'static str),
}

/// The failure on the screen.
#[derive(Debug, Clone)]
pub(super) struct Shown {
    view: View,
    /// What failed; `None` for a report kept from before.
    outcome: Option<Outcome>,
    /// What the machine said.
    said: String,
    report: Report,
    /// The time of day under the code.
    time: String,
    /// The tiles on the screen.
    actions: Vec<Action>,
}

impl Shown {
    pub(super) fn action(&self, column: usize) -> Option<Action> {
        self.actions.get(column).copied()
    }

    /// Whether it is one of the screens a failure opens, not the first.
    pub(super) fn sheet(&self) -> bool {
        self.view != View::Screen
    }
}

fn lang() -> Lang {
    let tag = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.document_element())
        .and_then(|root| root.get_attribute("lang"));
    rules::lang(tag.as_deref().unwrap_or_default())
}

fn words() -> &'static Words {
    rules::words(lang())
}

fn outcome(failure: &net::Failure) -> Outcome {
    match failure {
        net::Failure::NoAnswer(_) => Outcome::NoAnswer,
        net::Failure::Status(status, _) => Outcome::Status(*status),
        net::Failure::Unreadable(_) => Outcome::Unreadable,
    }
}

/// A failure in one line, with its code, for a part of a place.
pub(super) fn line(place: &str, failure: &net::Failure) -> String {
    let outcome = outcome(failure);
    let (title, _) = rules::says(lang(), outcome.kind(), place);
    format!("{title} ({})", outcome.code())
}

/// What the television's own interface says it runs.
fn system() -> String {
    js::global(&["tizen", "systeminfo"])
        .and_then(|info| {
            let feature = "http://tizen.org/feature/platform.version";
            js::call(&info, "getCapability", &[feature.into()]).ok()
        })
        .and_then(|version| version.as_string())
        .map(|version| format!("Tizen {version}"))
        .or_else(|| js::android_bridge().map(|_| "Android TV".to_owned()))
        .unwrap_or_else(|| "unknown".to_owned())
}

/// Draws the screen of a failure where the current place would be, and asks
/// again in a while when it may pass by itself.
pub(super) fn screen(app: &mut App, failure: &net::Failure) {
    let outcome = outcome(failure);
    let (sentence, detail) = failure.words();
    let said = match detail {
        Some(detail) => format!("{sentence} {detail}"),
        None => sentence,
    };
    let code = outcome.code();
    app.mark("busy", false);
    app.waiting = false;
    match &mut app.failure {
        // The same failure, asked again by itself: the screen stays as it
        // is, and so does the focus.
        Some(shown) if shown.view == View::Screen && shown.report.code == code => {
            shown.said = said;
            app.drawn = app.shown;
        }
        _ => {
            let now = js_sys::Date::new_0();
            let report = rules::report(
                env!("CARGO_PKG_VERSION"),
                &system(),
                app.place_name(),
                &code,
                &String::from(now.to_iso_string()),
                &app.steps,
            );
            app.failure = Some(Shown {
                view: View::Screen,
                outcome: Some(outcome),
                said,
                report,
                time: format!("{:02}:{:02}", now.get_hours(), now.get_minutes()),
                actions: Vec::new(),
            });
            draw(app);
        }
    }
    again(app);
}

/// Draws what [`App::failure`] says is shown.
fn draw(app: &mut App) {
    let Some(mut shown) = app.failure.take() else {
        return;
    };
    let words = words();
    let mut code_line = words
        .code_line
        .replace("{code}", &shown.report.code)
        .replace("{time}", &shown.time);
    let (title, text) = match (shown.view, shown.outcome) {
        (View::Screen, Some(outcome)) => {
            let can_back = app.history.trail().nth(1).is_some();
            let overview = Place::Screen(module_place(Module::Overview));
            let can_status =
                app.account.may_open(Entry::System) && *app.history.current() != overview;
            shown.actions = rules::actions(outcome.kind(), can_back, can_status);
            rules::says(lang(), outcome.kind(), &shown.report.place)
        }
        (View::Details, _) => {
            shown.actions = vec![Action::Back];
            (words.details.to_owned(), shown.said.clone())
        }
        (View::Told(told), _) => {
            shown.actions = vec![Action::Back];
            (words.report.to_owned(), told.to_owned())
        }
        // A report kept from before is a screen of its own.
        (View::Report, outcome) | (View::Screen, outcome @ None) => {
            let (title, other) = match outcome {
                Some(_) => (words.preview, Action::Back),
                None => {
                    code_line.clear();
                    (words.waiting, Action::Discard)
                }
            };
            shown.actions = vec![Action::Send, other];
            (
                title.to_owned(),
                rules::lines(words, &shown.report).join("\n"),
            )
        }
    };
    let tiles = shown
        .actions
        .iter()
        .map(|action| Item {
            title: action.label(words).to_owned(),
            ..Item::default()
        })
        .collect();
    let bands = vec![
        Band::Message {
            title,
            text,
            detail: (!code_line.is_empty()).then_some(code_line),
            wrong: true,
        },
        Band::Part(Part::Row(Row {
            title: String::new(),
            note: None,
            shape: Shape::Panel,
            items: tiles,
        })),
    ];
    app.failure = Some(shown);
    app.say("");
    app.place_bands(bands, true, false);
}

/// Asks the place again after the wait, unless the person left it or is
/// reading something of the failure.
fn again(app: &mut App) {
    let Some(outcome) = app.failure.as_ref().and_then(|shown| shown.outcome) else {
        return;
    };
    if !outcome.kind().recovers() {
        return;
    }
    let shown = app.shown;
    let wait = i32::try_from(rules::wait_secs(app.tries).saturating_mul(1000)).unwrap_or(i32::MAX);
    spawn_local(async move {
        js::sleep(wait).await;
        let due = with(|app| {
            let due = app.shown == shown && app.failure.as_ref().is_some_and(|f| !f.sheet());
            if due {
                app.tries = app.tries.saturating_add(1);
                app.quiet = true;
            }
            due
        });
        if due == Some(true) {
            show();
        }
    });
}

/// Turns to another screen of the failure. Tries on their way are dropped.
fn turn(app: &mut App, view: View) {
    if let Some(shown) = &mut app.failure {
        shown.view = view;
        app.shown += 1;
        app.waiting = false;
        draw(app);
    }
}

/// The return key on the screens a failure opens leads back to it. `false`
/// anywhere else.
pub(super) fn close() -> bool {
    with(|app| {
        let open = app
            .failure
            .as_ref()
            .is_some_and(|shown| shown.sheet() && shown.outcome.is_some());
        if open {
            turn(app, View::Screen);
            again(app);
        }
        open
    }) == Some(true)
}

fn open(place: Place, left_at: Position) {
    with(|app| app.history.open(place, left_at));
    show();
}

/// What the tiles do.
pub(super) fn choose(action: Action, at: Position) {
    match action {
        Action::Retry => show(),
        Action::Back => back(),
        Action::SignIn => open(Place::SignIn, at),
        Action::Status => open(Place::Screen(module_place(Module::Overview)), at),
        Action::Details => {
            with(|app| turn(app, View::Details));
        }
        Action::Report => {
            with(|app| turn(app, View::Report));
        }
        Action::Send => send(),
        Action::Discard => {
            let server = with(|app| app.settings.server.clone()).flatten();
            if let (Some(server), Some(storage)) = (server, storage()) {
                let _ = storage.remove_item(&key(&server));
            }
            back();
        }
    }
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

fn key(server: &str) -> String {
    format!("{KEPT_REPORT}:{server}")
}

/// The report that waits to be sent to `server`, cleaned again.
pub(super) fn stored(server: &str) -> Option<Report> {
    let data = storage()?.get_item(&key(server)).ok().flatten()?;
    serde_json::from_str::<Report>(&data)
        .ok()
        .map(Report::cleaned)
}

/// Draws the report kept from before, to be sent only if the person says so.
pub(super) fn kept(app: &mut App) {
    let Some(report) = app.settings.server.as_deref().and_then(stored) else {
        app.put(Vec::new(), true, true);
        return;
    };
    app.failure = Some(Shown {
        view: View::Report,
        outcome: None,
        said: String::new(),
        report,
        time: String::new(),
        actions: Vec::new(),
    });
    draw(app);
}

/// Sends the report on the screen, and says what became of it. One that did
/// not arrive is kept, only one.
fn send() {
    let sending = with(|app| {
        let server = app.settings.server.clone()?;
        let report = app.failure.as_ref()?.report.clone();
        turn(app, View::Told(words().sending));
        Some((app.shown, server, app.settings.credential.clone(), report))
    });
    let Some((shown, server, token, report)) = sending.flatten() else {
        return;
    };
    spawn_local(async move {
        let Ok(body) = serde_json::to_string(&report) else {
            return;
        };
        let url = format!("{server}/api/v1/reports");
        let answer = net::text("POST", &url, Some(&body), token.as_deref(), None).await;
        let words = words();
        let told = match answer {
            Ok((200..=299, _)) => words.sent,
            Ok((404, _)) => words.not_taken,
            _ => words.not_sent,
        };
        if let Some(storage) = storage() {
            if told == words.not_sent {
                let _ = storage.set_item(&key(&server), &body);
            } else if stored(&server).as_ref() == Some(&report) {
                let _ = storage.remove_item(&key(&server));
            }
        }
        with(|app| {
            if app.shown == shown {
                turn(app, View::Told(told));
            }
        });
    });
}
