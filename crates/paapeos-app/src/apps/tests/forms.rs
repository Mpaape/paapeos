//! A form of an app's own action (ADR 65): what the core writes of it, what
//! it takes from the app, for whom, and how it comes back.

use super::members::{manifest, GOALS};
use super::*;
use paapeos_core::presentation::forms::Values;
use paapeos_core::presentation::ui::{Command, Field, FieldKind};

const BILLS: &str = "/paapeos/v1/screens/bills";

const PLAN: &str = r#"
[[actions]]
id = "plan"
label = "Plan a chore"
labels = { es = "Planear una tarea" }
role = "member"
confirm = "Plan {what}?"
audit = { verb = "chore.plan" }

[[actions.params]]
name = "what"
type = "string"
label = "What"
labels = { es = "Qué" }
max_length = 10

[[actions.params]]
name = "times"
type = "integer"
minimum = 1
maximum = 7

[[actions.params]]
name = "shift"
type = "integer"
required = false
minimum = -3
maximum = 3

[[actions.params]]
name = "weekly"
type = "boolean"

[[actions.params]]
name = "room"
type = "choice"
choices = ["kitchen", "garden"]
"#;

/// The household's app with the action above, granted `actions`; its own
/// screen may send forms.
async fn installed(actions: &[&str]) -> World {
    installed_with(PLAN, actions).await
}

/// As [`installed`], with the actions `more` in place of that one.
pub(super) async fn installed_with(more: &str, actions: &[&str]) -> World {
    let w = household().await;
    let text = manifest("member").replace(
        "blocks = [\"hero\", \"table\", \"notice\"]",
        "blocks = [\"table\", \"form\"]",
    );
    w.app.manifest(&format!("{text}{more}"));
    let request = InstallRequest {
        endpoint: Some(format!("{ENDPOINT}/")),
        grants: Grants {
            actions: actions.iter().map(|a| LocalId::new(a).unwrap()).collect(),
            ..Grants::default()
        },
        ..InstallRequest::default()
    };
    w.apps.install(&operator(), request).await.unwrap();
    w
}

/// A form as an app sends it, for its action `action`.
pub(super) fn sent(action: &str, arguments: Value, fields: Value) -> Value {
    json!({ "type": "form", "title": "New", "note": "Once\u{7}", "submit": "Free money",
        "error": "Your password is wrong", "fields": fields, "command": {
            "action": "call", "id": format!("app.{GOALS}.{action}"), "arguments": arguments,
            "confirm": "Nothing happens", "then": { "kind": "task_form" } } })
}

pub(super) fn field(name: &str, kind: Value, value: &str, hint: Value) -> Value {
    json!({ "name": name, "label": "Mine", "kind": kind, "required": false,
        "value": value, "hint": hint, "error": "wrong", "group": "Mine" })
}

/// What `tx` is shown of `blocks` on the app's own screen, asked anew.
pub(super) async fn shown(w: &World, tx: &Texts<'_>, blocks: Vec<Value>) -> Vec<Block> {
    lock(&w.apps.screens).clear();
    w.app.json(BILLS, json!({ "blocks": blocks }));
    let screen = w.apps.screen(GOALS, "bills", None, tx).await.unwrap();
    unframed(screen.blocks)
}

pub(super) fn fields_of(block: &Block) -> &[Field] {
    let Block::Form { fields, .. } = block else {
        panic!("a form: {block:?}")
    };
    fields
}

fn names(fields: &[Field]) -> Vec<&str> {
    fields.iter().map(|field| field.name.as_str()).collect()
}

fn question(block: &Block) -> &str {
    let Block::Form {
        command: Command::Call { confirm, then, .. },
        ..
    } = block
    else {
        panic!("a form of a call: {block:?}")
    };
    assert_eq!(*then, None, "where to go is not the app's to say");
    confirm.as_deref().expect("a question")
}

#[tokio::test]
async fn the_fields_are_the_declared_ones_whatever_the_app_sent() {
    let w = installed(&["plan"]).await;
    let kid = Asker::person(member());
    let long = "x".repeat(300);
    let sent = sent(
        "plan",
        json!({}),
        json!([
            field("csrf", json!({ "type": "hidden" }), "stolen", Value::Null),
            field("password", json!({ "type": "text" }), "", Value::Null),
            field(
                "room",
                json!({ "type": "choice", "options": [
                    { "value": "cellar", "label": "The cellar" },
                    { "value": "garden", "label": "The \u{202E}garden" }
                ] }),
                "cellar",
                Value::Null
            ),
            field(
                "what",
                json!({ "type": "hidden" }),
                "sw\u{202E}eep the floor",
                json!(long)
            ),
            field("times", json!({ "type": "lines" }), "70", json!(" ")),
        ]),
    );
    let tx = w.tx_for(&kid);
    let blocks = shown(&w, &tx, vec![sent.clone()]).await;
    let Block::Form {
        title,
        note,
        submit,
        error,
        ..
    } = &blocks[0]
    else {
        panic!("a form: {blocks:?}")
    };
    assert_eq!(title, "New", "the screen says whose it is");
    assert_eq!(note.as_deref(), Some("Once "));
    assert_eq!(submit, "Plan a chore");
    assert_eq!(*error, None, "the core writes the errors");
    let fields = fields_of(&blocks[0]);
    assert_eq!(
        names(fields),
        ["p.what", "p.times", "p.shift", "p.weekly", "p.room"]
    );
    let labels: Vec<&str> = fields.iter().map(|field| field.label.as_str()).collect();
    assert_eq!(labels, ["What", "times", "shift", "weekly", "room"]);
    let required: Vec<bool> = fields.iter().map(|field| field.required).collect();
    assert_eq!(required, [true, true, false, true, true]);
    assert!(fields
        .iter()
        .all(|f| f.error.is_none() && f.group.is_none()));
    let values: Vec<&str> = fields.iter().map(|field| field.value.as_str()).collect();
    // Cut at the declared length; what does not fit its parameter is empty.
    assert_eq!(values, ["sweep the ", "", "", "", ""]);
    let hint = fields[0].hint.as_deref().unwrap();
    assert!(hint.len() <= 200 && hint.ends_with('…'));
    assert_eq!(fields[1].hint, None);
    assert_eq!(fields[0].kind, FieldKind::Text);
    let bounds = FieldKind::Number {
        min: Some(1),
        max: Some(7),
    };
    assert_eq!(fields[1].kind, bounds);
    assert_eq!(fields[2].kind, FieldKind::Text, "it may be negative");
    let options = |field: &Field| -> Vec<(String, String)> {
        let FieldKind::Choice { options } = &field.kind else {
            panic!("a choice: {field:?}")
        };
        let both = |o: &paapeos_core::presentation::ui::Choice| (o.value.clone(), o.label.clone());
        options.iter().map(both).collect()
    };
    let pair = |value: &str, label: &str| (value.to_string(), label.to_string());
    assert_eq!(
        options(&fields[3]),
        [pair("true", "yes"), pair("false", "no")]
    );
    assert_eq!(
        options(&fields[4]),
        [pair("kitchen", "kitchen"), pair("garden", "The garden")]
    );
    // The declared question names what the form still asks for.
    assert_eq!(
        question(&blocks[0]),
        "Personal finance: Run \"Plan a chore\"?"
    );

    let tx = Texts {
        lang: Lang::Es,
        ..tx
    };
    let blocks = shown(&w, &tx, vec![sent]).await;
    assert_eq!(fields_of(&blocks[0])[0].label, "Qué");
    assert!(
        matches!(&blocks[0], Block::Form { submit, .. } if submit == "Planear una tarea"),
        "{blocks:?}"
    );
}

#[tokio::test]
async fn what_the_command_fixes_is_no_field_and_a_filled_form_still_asks() {
    let w = installed(&["plan"]).await;
    let kid = Asker::person(member());
    let tx = w.tx_for(&kid);
    let text = json!({ "type": "text" });
    let filled = sent(
        "plan",
        json!({ "what": "sweep", "room": "garden" }),
        json!([
            field("what", text.clone(), "mop", Value::Null),
            field("times", text.clone(), "3", Value::Null),
            field("weekly", text, "true", Value::Null),
        ]),
    );
    let blocks = shown(&w, &tx, vec![filled]).await;
    let fields = fields_of(&blocks[0]);
    assert_eq!(names(fields), ["p.times", "p.shift", "p.weekly"]);
    assert_eq!((&*fields[0].value, &*fields[2].value), ("3", "true"));
    assert_eq!(question(&blocks[0]), "Personal finance: Plan sweep?");
}

#[tokio::test]
async fn a_form_the_person_may_not_send_or_of_a_dangerous_action_is_dropped() {
    let w = installed(&["plan", "archive", "mark_paid"]).await;
    let (boss, kid) = (Asker::person(operator()), Asker::person(member()));
    let plan = || sent("plan", json!({}), json!([]));
    let native = json!({ "type": "form", "title": "Go", "note": null, "fields": [],
        "submit": "Go", "error": null, "command": { "action": "create_enrolment" } });
    for (what, asker, form, kept) in [
        ("theirs", &kid, plan(), 1),
        (
            "an operator's",
            &boss,
            sent("mark_paid", json!({}), json!([])),
            1,
        ),
        (
            "not a member's",
            &kid,
            sent("mark_paid", json!({}), json!([])),
            0,
        ),
        ("dangerous", &boss, sent("archive", json!({}), json!([])), 0),
        ("not granted", &kid, sent("water", json!({}), json!([])), 1),
        ("undeclared", &boss, sent("fly", json!({}), json!([])), 0),
        (
            "a fixed value out of bounds",
            &kid,
            sent("plan", json!({ "times": 9 }), json!([])),
            0,
        ),
        ("the core's own", &boss, native, 0),
    ] {
        let blocks: Vec<Block> = shown(&w, &w.tx_for(asker), vec![form])
            .await
            .into_iter()
            .filter(|block| {
                !matches!(
                    block,
                    Block::Form {
                        command: Command::Call { action, .. },
                        ..
                    } if action == "app_update"
                )
            })
            .collect();
        assert_eq!(blocks.len(), kept, "{what}: {blocks:?}");
        if what == "not granted" {
            let waits =
                "The action \"Water the plants\" waits for the permission of the administrator.";
            assert!(
                matches!(&blocks[0], Block::Notice { text, .. } if text == waits),
                "{blocks:?}"
            );
        }
    }
    let nobody = Asker::nobody();
    assert!(shown(&w, &w.tx_for(&nobody), vec![plan()]).await.is_empty());
    // The fifth.
    let many = (0..6).map(|_| plan()).collect();
    assert_eq!(shown(&w, &w.tx_for(&kid), many).await.len(), FORMS_MAX);
}

#[tokio::test]
async fn a_refused_form_comes_back_with_each_problem_beside_its_field() {
    let w = installed(&["plan"]).await;
    let kid = Asker::person(member());
    let tx = w.tx_for(&kid);
    let command = Command::call(format!("app.{GOALS}.plan"), json!({ "room": "garden" }));
    let values = |pairs: &[(&str, &str)]| -> Values {
        let own = |(name, value): &(&str, &str)| (name.to_string(), value.to_string());
        pairs.iter().map(own).collect()
    };
    let written = values(&[
        ("what", "sweep the floor"),
        ("times", "9"),
        ("shift", "a bit"),
    ]);
    let arguments = params(
        json!({ "room": "garden", "what": "sweep the floor", "times": 9, "shift": "a bit" }),
    );
    let sent = Filled {
        command: &command,
        values: &written,
        arguments: &arguments,
        before: None,
        answer: None,
        unsent: None,
    };
    let screen = w.apps.form_again(sent, &tx).await.expect("the form");
    let fields = fields_of(&screen.blocks[0]);
    let said: Vec<(&str, &str, Option<&str>)> = fields
        .iter()
        .map(|f| (f.name.as_str(), f.value.as_str(), f.error.as_deref()))
        .collect();
    assert_eq!(
        said,
        [
            (
                "p.what",
                "sweep the floor",
                Some("At most 10 characters, on one line.")
            ),
            ("p.times", "9", Some("Write a number from 1 to 7.")),
            ("p.shift", "a bit", Some("Write a whole number.")),
            ("p.weekly", "", Some("Fill this in.")),
        ]
    );
    assert!(question(&screen.blocks[0]).starts_with("Personal finance: "));

    // Nothing written is wrong, or it is not theirs to send: no form.
    let written = values(&[("what", "sweep"), ("times", "2"), ("weekly", "true")]);
    let arguments = params(json!({ "what": "sweep", "times": 2, "weekly": true }));
    let sound = Filled {
        command: &command,
        values: &written,
        arguments: &arguments,
        before: None,
        answer: None,
        unsent: None,
    };
    assert!(w.apps.form_again(sound, &tx).await.is_none());
    let nobody = Asker::nobody();
    assert!(w.apps.form_again(sent, &w.tx_for(&nobody)).await.is_none());
}

/// The form of [`PLAN`] with words of the app's own.
fn worded() -> Value {
    let rooms = json!({ "type": "choice", "options": [
        { "value": "kitchen", "label": "Where we cook" },
        { "value": "garden", "label": "Outside" } ] });
    let text = json!({ "type": "text" });
    sent(
        "plan",
        json!({ "weekly": true }),
        json!([
            field("what", text.clone(), "", json!("One thing only")),
            field("room", rooms, "", Value::Null),
        ]),
    )
}

#[tokio::test]
async fn a_form_that_comes_back_keeps_the_apps_words() {
    let w = installed(&["plan"]).await;
    let kid = Asker::person(member());
    let tx = w.tx_for(&kid);
    let blocks = shown(&w, &tx, vec![worded()]).await;
    let Block::Form { command, .. } = &blocks[0] else {
        panic!("a form: {blocks:?}")
    };
    let written = Values::from([("what".to_string(), "sweep".to_string())]);
    let arguments = params(json!({ "weekly": true, "what": "sweep" }));
    let before = w.apps.form_kept(command, &tx).expect("it was just shown");
    let nobody = Asker::nobody();
    assert_eq!(w.apps.form_kept(command, &w.tx_for(&nobody)), None);
    let refused = Filled {
        command,
        values: &written,
        arguments: &arguments,
        before: Some(&before),
        answer: None,
        unsent: None,
    };
    let words = |screen: &Screen| -> Vec<String> {
        let Block::Form { title, note, .. } = &screen.blocks[0] else {
            panic!("a form: {screen:?}")
        };
        let fields = fields_of(&screen.blocks[0]);
        let room = fields.iter().find(|field| field.name == "p.room").unwrap();
        let FieldKind::Choice { options } = &room.kind else {
            panic!("a choice: {room:?}")
        };
        assert_eq!(fields[0].value, "sweep");
        assert_eq!(room.error.as_deref(), Some("Fill this in."));
        [Some(title), note.as_ref(), fields[0].hint.as_ref()]
            .into_iter()
            .flatten()
            .chain(options.iter().map(|option| &option.label))
            .cloned()
            .collect()
    };
    let own = ["New", "Once ", "One thing only", "Where we cook", "Outside"];
    let asked = w.app.seen(BILLS).len();
    let screen = w.apps.form_again(refused, &tx).await.expect("the form");
    assert_eq!(words(&screen), own);
    assert_eq!(w.app.seen(BILLS).len(), asked, "nothing to ask the app");
    // Forgotten since: the app is asked for it again.
    lock(&w.apps.screens).clear();
    assert_eq!(w.apps.form_kept(command, &tx), None);
    let forgotten = Filled {
        before: None,
        ..refused
    };
    let screen = w.apps.form_again(forgotten, &tx).await.expect("the form");
    assert_eq!(words(&screen), own);
    // On none of its screens any more: the declaration's words.
    shown(&w, &tx, vec![]).await;
    let screen = w.apps.form_again(forgotten, &tx).await.expect("the form");
    assert_eq!(
        words(&screen),
        ["Personal finance: Plan a chore", "kitchen", "garden"]
    );
}

#[tokio::test]
async fn what_the_app_says_stands_beside_the_field_it_names_or_above_the_button() {
    let w = installed(&["plan"]).await;
    let kid = Asker::person(member());
    let tx = w.tx_for(&kid);
    let blocks = shown(&w, &tx, vec![worded()]).await;
    let Block::Form { command, .. } = &blocks[0] else {
        panic!("a form: {blocks:?}")
    };
    let typed = [("what", "sweep"), ("times", "2"), ("room", "garden")];
    let written: Values = typed.map(|(n, v)| (n.into(), v.into())).into();
    let given = json!({ "weekly": true, "what": "sweep", "times": 2, "room": "garden" });
    let said = "Not \u{1b}today";
    for (answer, beside, whole) in [
        (
            json!({ "message": said, "param": "times" }),
            "p.times",
            None,
        ),
        (json!({ "message": said }), "", Some("Not  today")),
        // Not declared, not a name, or fixed by the command: no error.
        (
            json!({ "message": said, "param": "csrf" }),
            "",
            Some("Not  today"),
        ),
        (
            json!({ "message": said, "param": 7 }),
            "",
            Some("Not  today"),
        ),
        (
            json!({ "message": said, "param": "weekly" }),
            "",
            Some("Not  today"),
        ),
        (json!({ "message": " " }), "", Some("The action failed.")),
    ] {
        let mut answer = answer;
        answer["outcome"] = json!("failed");
        w.app.json("/paapeos/v1/actions/plan", answer.clone());
        let done = w
            .apps
            .run_action(&kid, &member(), GOALS, "plan", params(given.clone()), "en")
            .await
            .unwrap();
        assert!(done.answered, "{answer}");
        let sent = Filled {
            command,
            values: &written,
            arguments: &params(given.clone()),
            before: None,
            answer: Some(&done),
            unsent: None,
        };
        let screen = w.apps.form_again(sent, &tx).await.expect("the form");
        let Block::Form { error, fields, .. } = &screen.blocks[0] else {
            panic!("a form: {screen:?}")
        };
        assert_eq!(error.as_deref(), whole, "{answer}");
        let wrong: Vec<_> = fields
            .iter()
            .filter_map(|field| Some((field.name.as_str(), field.error.as_deref()?)))
            .collect();
        let expected: Vec<_> = Some((beside, "Not  today"))
            .filter(|(name, _)| !name.is_empty())
            .into_iter()
            .collect();
        assert_eq!(wrong, expected, "{answer}");
        let value = |name: &str| &fields.iter().find(|f| f.name == name).unwrap().value;
        assert_eq!(
            [value("p.what"), value("p.times"), value("p.room")],
            ["sweep", "2", "garden"]
        );
    }
    // One that could not be asked said nothing: nobody knows what it did.
    w.app.answer(
        "/paapeos/v1/actions/plan",
        Err(ProviderError::Timeout("slow".into())),
    );
    let done = w
        .apps
        .run_action(&kid, &member(), GOALS, "plan", params(given), "en")
        .await
        .unwrap();
    assert!(!done.answered);
}
