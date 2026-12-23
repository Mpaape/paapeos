//! The consoles of the house on a television (ADR 61): a tile for each, from
//! what the server says of the video converter they are on, and the screen of
//! choosing one. Nothing is said to have worked before the server's answer,
//! and what that answer names is the input to choose: the television is not
//! switched.

use crate::games::Play;
use crate::page::{Item, Leads};
use crate::watch::{Mark, Screen as Told};
use crate::words::Tr;
use paapeos_core::api::actions::{CallAnswer, ErrorBody, ErrorKind, OperationState};
use paapeos_core::consoles::ConvertersView;
use paapeos_core::model::Health;

/// The action of the server's catalogue that chooses a console (ADR 61).
pub const SELECT: &str = "consoles_select";

/// How long the answer is waited for, in milliseconds. The converter
/// confirms about once a second, and the server gives a change 40 seconds
/// and as long again to put it back.
pub const PATIENCE_MS: i32 = 90_000;

/// A console, as the server has it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Console {
    /// Its converter's id.
    pub converter: String,
    /// Its id there.
    pub id: String,
    /// The name people read.
    pub name: String,
    /// The television's input it is seen on.
    pub input: String,
    /// Whether it is the one chosen.
    pub current: bool,
    /// Whether its converter answers.
    pub answers: bool,
    /// Whether this television may choose it.
    pub may_choose: bool,
}

/// The consoles of every converter, in the server's order.
#[must_use]
pub fn consoles(view: &ConvertersView) -> Vec<Console> {
    view.converters
        .iter()
        .flat_map(|converter| {
            converter.consoles.iter().map(|entry| Console {
                converter: converter.id.clone(),
                id: entry.console.id.clone(),
                name: entry.console.name.clone(),
                input: entry.console.input.clone(),
                current: entry.current,
                answers: converter.reachable,
                may_choose: converter.may_act,
            })
        })
        .collect()
}

/// `console` as `view` has it, or as it was when it is not there.
#[must_use]
pub fn now(view: &ConvertersView, console: Console) -> Console {
    consoles(view)
        .into_iter()
        .find(|one| one.converter == console.converter && one.id == console.id)
        .unwrap_or(console)
}

/// The tile of a console: its name, and whether it can be chosen here.
#[must_use]
pub fn tile(console: Console, tr: Tr) -> Item {
    let on = |words: &str| words.replace("{input}", &console.input);
    let status = if !console.answers {
        (Health::Down, tr.its_converter_does_not_answer.to_owned())
    } else if console.current {
        (Health::Up, on(tr.chosen_on_input))
    } else if console.may_choose {
        (Health::Unknown, on(tr.on_input))
    } else {
        (Health::Unknown, tr.who_looks_after_chooses.to_owned())
    };
    Item {
        title: console.name.clone(),
        status: Some(status),
        leads: Leads::Play(Play::Console(console)),
        ..Item::default()
    }
}

/// What choosing a console does first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Begin {
    /// Ask the server for it.
    Choose,
    /// Its converter did not answer: look whether it does now.
    Look,
    /// This television may not: nothing is asked.
    NotAllowed,
}

/// Where choosing `console` begins.
#[must_use]
pub fn begin(console: &Console) -> Begin {
    match (console.may_choose, console.answers) {
        (false, _) => Begin::NotAllowed,
        (true, false) => Begin::Look,
        (true, true) => Begin::Choose,
    }
}

/// Where choosing a console stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Looking whether its converter answers.
    Looking,
    /// The server was asked, and has not answered.
    Choosing,
    /// Its profile is loaded, and this is the input to choose.
    Chosen(String),
    /// Somebody else chooses the consoles.
    NotAllowed,
    /// Its converter does not answer: nothing was sent to it.
    Silent,
    /// The converter is at another change.
    Busy,
    /// Too many changes were asked for in a short time.
    TooMany,
    /// It was tried, and the converter did not do it.
    Failed,
    /// No answer came: it may have been chosen.
    Unknown,
}

impl Step {
    /// Whether nothing else happens by itself after this step.
    #[must_use]
    pub fn is_last(&self) -> bool {
        !matches!(self, Step::Looking | Step::Choosing)
    }
}

/// Reads the server's answer to choosing `console`: the operation, or a
/// refusal.
#[must_use]
pub fn answered(body: &str, console: &Console) -> Step {
    if let Ok(answer) = serde_json::from_str::<CallAnswer>(body) {
        return match answer.operation.state {
            OperationState::Succeeded => {
                let input = answer
                    .operation
                    .result
                    .as_ref()
                    .and_then(|result| result["console"]["input"].as_str());
                Step::Chosen(input.unwrap_or(&console.input).to_owned())
            }
            OperationState::Failed => Step::Failed,
            _ => Step::Unknown,
        };
    }
    match serde_json::from_str::<ErrorBody>(body).map(|refusal| refusal.kind) {
        Ok(ErrorKind::Forbidden | ErrorKind::NotGranted) => Step::NotAllowed,
        // What the server says when it could not read it first.
        Ok(ErrorKind::Failed) => Step::Silent,
        Ok(ErrorKind::Conflict) => Step::Busy,
        Ok(ErrorKind::TooMany) => Step::TooMany,
        // The change may be made and only its record have failed.
        Ok(ErrorKind::Unavailable) => Step::Unknown,
        Ok(_) => Step::Failed,
        Err(_) => Step::Unknown,
    }
}

/// The screen of a step of choosing `console`.
#[must_use]
pub fn told(console: &Console, step: &Step, tr: Tr) -> Told {
    let named = |words: &str| words.replace("{console}", &console.name);
    let mut steps = Vec::new();
    let (heading, words) = match step {
        Step::Looking => {
            steps.push((Mark::Doing, tr.looking_for_its_converter.to_owned()));
            (named(tr.choosing_console), String::new())
        }
        Step::Choosing => {
            steps.push((Mark::Doing, tr.loading_its_profile.to_owned()));
            (named(tr.choosing_console), String::new())
        }
        Step::Chosen(input) => {
            steps.push((Mark::Done, tr.its_profile_is_loaded.to_owned()));
            (
                named(tr.console_is_ready),
                tr.choose_the_input.replace("{input}", input),
            )
        }
        Step::NotAllowed => (
            named(tr.console_was_not_chosen),
            tr.consoles_are_chosen_by.to_owned(),
        ),
        Step::Silent => (
            named(tr.console_was_not_chosen),
            tr.converter_is_silent.to_owned(),
        ),
        Step::Busy => (
            named(tr.console_was_not_chosen),
            tr.converter_is_busy.to_owned(),
        ),
        Step::TooMany => (
            named(tr.console_was_not_chosen),
            tr.too_many_changes.to_owned(),
        ),
        Step::Failed => (
            named(tr.console_was_not_chosen),
            tr.converter_did_not_do_it.to_owned(),
        ),
        Step::Unknown => (
            named(tr.not_known_whether_chosen),
            tr.go_back_to_see_which.to_owned(),
        ),
    };
    Told {
        heading,
        title: words,
        steps,
        leave: if *step == Step::Choosing {
            tr.it_goes_on_if_you_return.to_owned()
        } else {
            String::new()
        },
        ..Told::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::i18n::Lang;
    use serde_json::{json, Value};

    const EN: Tr = crate::words::words(Lang::En);

    fn view(reachable: bool, may_act: bool) -> ConvertersView {
        serde_json::from_value(json!({"converters": [{
        "id": "converter", "name": "Converter", "reachable": reachable,
        "slot": reachable.then_some("A"), "resolution": null, "scanlines": false,
        "filters": [], "resolutions": [], "may_act": may_act, "error": null,
        "consoles": [
            {"id": "console-1", "name": "Dreamcast", "slot": "A", "input": "HDMI 1",
             "current": reachable},
            {"id": "console-2", "name": "Saturn", "slot": "B", "input": "HDMI 2",
             "current": false},
        ]}]}))
        .expect("the server's answer")
    }

    fn saturn(reachable: bool, may_act: bool) -> Console {
        consoles(&view(reachable, may_act)).remove(1)
    }

    fn status(console: Console) -> (Health, String) {
        tile(console, EN).status.expect("a state")
    }

    #[test]
    fn a_tile_says_which_is_chosen_and_promises_nothing_it_may_not() {
        let mut found = consoles(&view(true, true));
        assert_eq!(
            status(found.remove(0)),
            (Health::Up, "Chosen now, on HDMI 1".into())
        );
        assert_eq!(
            status(found.remove(0)),
            (Health::Unknown, "On HDMI 2".into())
        );
        assert_eq!(
            status(saturn(true, false)).1,
            "Ask who looks after the house"
        );
        assert_eq!(
            status(saturn(false, true)),
            (Health::Down, "Its converter is not answering".into())
        );
    }

    #[test]
    fn only_what_may_be_chosen_is_asked_for() {
        assert_eq!(begin(&saturn(true, true)), Begin::Choose);
        assert_eq!(begin(&saturn(false, true)), Begin::Look);
        assert_eq!(begin(&saturn(true, false)), Begin::NotAllowed);
        assert_eq!(begin(&saturn(false, false)), Begin::NotAllowed);
        // What the server says now replaces what the tile said.
        let console = now(&view(true, true), saturn(false, true));
        assert_eq!(begin(&console), Begin::Choose);
        assert_eq!(
            now(&ConvertersView::default(), console.clone()),
            console,
            "one that is gone stays as it was"
        );
    }

    fn operation(state: &str, result: Value) -> String {
        json!({"operation": {"id": "op-0000000000000001", "action": SELECT, "actor": "tv",
            "state": state, "result": result, "created_unix": 1, "updated_unix": 1}})
        .to_string()
    }

    fn refusal(kind: ErrorKind) -> String {
        serde_json::to_string(&ErrorBody::new(kind, "why")).expect("a refusal")
    }

    #[test]
    fn the_answer_names_the_input_and_each_refusal_is_told_apart() {
        let console = saturn(true, true);
        let read = |body: String| answered(&body, &console);
        let moved = json!({"console": {"id": "console-2", "input": "HDMI 3"}});
        assert_eq!(
            read(operation("succeeded", moved)),
            Step::Chosen("HDMI 3".into()),
            "the server's word, not the tile's"
        );
        assert_eq!(read(operation("failed", Value::Null)), Step::Failed);
        assert_eq!(read(operation("uncertain", Value::Null)), Step::Unknown);
        assert_eq!(read(refusal(ErrorKind::Forbidden)), Step::NotAllowed);
        assert_eq!(read(refusal(ErrorKind::Failed)), Step::Silent);
        assert_eq!(read(refusal(ErrorKind::Conflict)), Step::Busy);
        assert_eq!(read(refusal(ErrorKind::TooMany)), Step::TooMany);
        assert_eq!(read(refusal(ErrorKind::Unavailable)), Step::Unknown);
        assert_eq!(read(refusal(ErrorKind::NotFound)), Step::Failed);
        assert_eq!(read("<html>".into()), Step::Unknown);
    }

    #[test]
    fn nothing_is_said_to_have_worked_before_the_answer() {
        let console = saturn(true, true);
        let say = |step: &Step| told(&console, step, EN);
        for step in [Step::Looking, Step::Choosing] {
            let told = say(&step);
            assert!(!step.is_last());
            assert_eq!(told.heading, "Choosing Saturn…");
            assert!(told.steps.iter().all(|(mark, _)| *mark == Mark::Doing));
        }
        let ready = say(&Step::Chosen("HDMI 2".into()));
        assert_eq!(ready.heading, "Saturn is ready");
        assert_eq!(ready.title, "Choose HDMI 2 with the television's remote.");
        for step in [
            Step::NotAllowed,
            Step::Silent,
            Step::Busy,
            Step::TooMany,
            Step::Failed,
            Step::Unknown,
        ] {
            let told = say(&step);
            assert!(step.is_last() && told.steps.is_empty(), "{step:?}");
            assert!(!told.heading.contains("ready") && !told.title.is_empty());
        }
    }
}
