//! What a person may be asked for in a form of an app beside text (ADR 87):
//! a day, an exact number, an amount, and a choice the app offers.

use super::forms::{field, fields_of, installed_with, sent, shown};
use super::members::{run, GOALS};
use super::*;
use crate::apps::exact_text;
use paapeos_core::presentation::forms::Values;
use paapeos_core::presentation::ui::{Command, FieldKind};

const READ: &str = r#"
[[actions]]
id = "read"
label = "Plan to read"
role = "member"
confirm = "Plan it for {by}?"
audit = { verb = "read.plan" }

[[actions.params]]
name = "folder"
type = "choice"
options = "app"

[[actions.params]]
name = "by"
type = "date"
from = "2027-01-01"
to = "2027-12-31"

[[actions.params]]
name = "minutes"
type = "decimal"
from = "0.5"
to = "600"
places = 1
step = "0.5"
unit = "min"

[[actions.params]]
name = "price"
type = "amount"
currency = "BRL"
required = false
"#;

async fn world_of_fields() -> World {
    installed_with(READ, &["read"]).await
}

fn choice(options: Value) -> Value {
    json!({ "type": "choice", "options": options })
}

fn good() -> Value {
    json!({ "folder": "work", "by": "2027-01-31", "minutes": "1.5" })
}

#[tokio::test]
async fn what_is_not_exact_is_refused_by_name_and_never_reaches_the_app() {
    let w = world_of_fields().await;
    w.app
        .json("/paapeos/v1/actions", json!({ "outcome": "succeeded" }));
    let kid = Asker::person(member());
    for (name, bad) in [
        ("by", json!("2027-02-30")),
        ("by", json!("2028-01-01")),
        ("by", json!(20_270_131)),
        ("minutes", json!("1,5")),
        ("minutes", json!("1.234,5")),
        ("minutes", json!("1.25")),
        ("minutes", json!("0.7")),
        ("minutes", json!("601")),
        ("minutes", json!(1.5)),
        ("price", json!("12.345")),
        ("folder", json!("../work")),
        ("folder", json!("x".repeat(65))),
    ] {
        let mut value = good();
        value[name] = bad.clone();
        let refused = refusal(run(&w.apps, &kid, "read", value).await.unwrap_err());
        assert_eq!(refused.kind, AppRefusalKind::Invalid, "{name}: {bad}");
        assert_eq!(refused.field.unwrap(), format!("params.{name}"), "{bad}");
    }
    assert!(w.app.seen("/paapeos/v1/actions").is_empty());
    run(&w.apps, &kid, "read", good()).await.unwrap();
    // As text, digit for digit.
    let body = w.app.seen("/paapeos/v1/actions")[0].body.clone().unwrap();
    assert_eq!(body["params"], good());
}

#[tokio::test]
async fn a_comma_and_a_dot_are_one_value_and_each_mistake_has_its_words() {
    assert_eq!(exact_text("1,5"), exact_text("1.5"));
    let w = world_of_fields().await;
    let kid = Asker::person(member());
    let tx = Texts {
        lang: Lang::Pt,
        ..w.tx_for(&kid)
    };
    let command = Command::call(format!("app.{GOALS}.read"), json!({}));
    for (name, typed, said) in [
        (
            "by",
            "2027-02-30",
            "Escreva uma data que exista, por exemplo 2027-01-31.",
        ),
        (
            "by",
            "2026-12-31",
            "Escolha uma data entre 2027-01-01 e 2027-12-31.",
        ),
        (
            "minutes",
            "1.234,5",
            "Escreva o número sem separador de milhar.",
        ),
        (
            "minutes",
            "1,25",
            "Escreva um número com até 1 algarismos depois da vírgula.",
        ),
        ("minutes", "0,7", "Use intervalos de 0,5."),
        ("minutes", "0", "Escreva um número de 0,5 a 600."),
        (
            "price",
            "doze",
            "Escreva um número com até 2 algarismos depois da vírgula.",
        ),
    ] {
        let mut written: Values = [("folder", "work"), ("by", "2027-01-31"), ("minutes", "1,5")]
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .into();
        written.insert(name.into(), typed.into());
        let arguments = written.iter().map(|(name, text)| match name.as_str() {
            "minutes" | "price" => (name.clone(), json!(exact_text(text))),
            _ => (name.clone(), json!(text)),
        });
        let arguments: Map<String, Value> = arguments.collect();
        let again = w.apps.form_again(
            crate::apps::Filled {
                command: &command,
                values: &written,
                arguments: &arguments,
                before: None,
                answer: None,
                unsent: None,
            },
            &tx,
        );
        let again = again.await.expect("the form");
        for field in fields_of(&again.blocks[0]) {
            let wrong = field.name == format!("p.{name}");
            assert_eq!(field.error.as_deref(), wrong.then_some(said), "{typed}");
            if wrong {
                assert_eq!(field.value, typed, "as it was typed");
            }
            if let ("p.folder", FieldKind::Choice { options }) = (&*field.name, &field.kind) {
                assert_eq!(options[0].value, "work", "what was chosen is kept");
            }
        }
    }
}

#[tokio::test]
async fn the_app_offers_the_choices_and_the_last_value_and_the_core_checks_them() {
    let w = world_of_fields().await;
    let kid = Asker::person(member());
    let tx = w.tx_for(&kid);
    let mut options = vec![
        json!({ "value": "work", "label": "The \u{202E}work" }),
        json!({ "value": "work", "label": "Twice" }),
        json!({ "value": "a/b", "label": "A path" }),
        json!({ "value": "", "label": "Nothing" }),
        json!({ "value": "plain", "label": " " }),
        json!({ "value": "long", "label": "x".repeat(100) }),
    ];
    options.extend((0..40).map(|n| json!({ "value": format!("n{n}"), "label": "One" })));
    let text = json!({ "type": "text" });
    let form = sent(
        "read",
        json!({}),
        json!([
            field("folder", choice(json!(options)), "plain", Value::Null),
            field("by", text.clone(), "2027-13-01", Value::Null),
            field("minutes", text.clone(), "45.5", Value::Null),
            field("price", text, "1,5", Value::Null),
        ]),
    );
    let blocks = shown(&w, &tx, vec![form]).await;
    let fields = fields_of(&blocks[0]);
    let FieldKind::Choice { options } = &fields[0].kind else {
        panic!("a choice: {fields:?}")
    };
    assert_eq!(options.len(), 32);
    let first: Vec<(&str, &str)> = options
        .iter()
        .take(2)
        .map(|option| (option.value.as_str(), option.label.as_str()))
        .collect();
    assert_eq!(first, [("work", "The work"), ("plain", "plain")]);
    assert!(options.iter().all(|option| option.label.len() <= 60));
    let values: Vec<&str> = fields.iter().map(|field| field.value.as_str()).collect();
    // What the parameter does not take is left out.
    assert_eq!(values, ["plain", "", "45.5", ""]);
    let FieldKind::Decimal { step, unit, .. } = &fields[2].kind else {
        panic!("a number: {fields:?}")
    };
    assert_eq!(
        (step.as_deref(), unit.as_deref()),
        (Some("0.5"), Some("min"))
    );

    // Nothing to choose from is no form.
    for none in [
        json!([]),
        json!([field("folder", choice(json!([])), "", Value::Null)]),
        json!([field(
            "folder",
            choice(json!([{ "value": "a b", "label": "A" }])),
            "",
            Value::Null
        )]),
    ] {
        let blocks = shown(&w, &tx, vec![sent("read", json!({}), none)]).await;
        assert!(blocks.is_empty(), "{blocks:?}");
    }
}

const REPEAT: &str = r#"
[[actions]]
id = "plan"
label = "Plan"
role = "member"
confirm = "Plan it?"
audit = { verb = "plan" }

[[actions.params]]
name = "repeat"
type = "choice"
choices = ["never", "weekly"]

[[actions.params]]
name = "days"
type = "many"
choices = ["mon", "wed", "fri"]
when = { param = "repeat", is = ["weekly"] }
"#;

#[tokio::test]
async fn what_is_not_asked_for_never_reaches_the_app_and_several_arrive_in_order() {
    let w = installed_with(REPEAT, &["plan"]).await;
    w.app
        .json("/paapeos/v1/actions", json!({ "outcome": "succeeded" }));
    let kid = Asker::person(member());
    for (given, name) in [
        (json!({ "repeat": "weekly" }), "days"),
        (json!({ "repeat": "weekly", "days": "sun" }), "days"),
        (json!({ "repeat": "weekly", "days": "mon,mon" }), "days"),
        (json!({ "repeat": "often", "days": "mon" }), "repeat"),
    ] {
        let refused = refusal(run(&w.apps, &kid, "plan", given.clone()).await.unwrap_err());
        assert_eq!(refused.kind, AppRefusalKind::Invalid, "{given}");
        assert_eq!(refused.field.unwrap(), format!("params.{name}"), "{given}");
    }
    assert!(w.app.seen("/paapeos/v1/actions").is_empty());
    for (given, received) in [
        // What an older client shows and sends anyway is accepted, and dropped.
        (
            json!({ "repeat": "never", "days": "mon" }),
            json!({ "repeat": "never" }),
        ),
        (
            json!({ "repeat": "never", "days": "not a day" }),
            json!({ "repeat": "never" }),
        ),
        (json!({ "repeat": "never" }), json!({ "repeat": "never" })),
        (
            json!({ "repeat": "weekly", "days": "fri,mon" }),
            json!({ "repeat": "weekly", "days": "mon,fri" }),
        ),
    ] {
        run(&w.apps, &kid, "plan", given.clone()).await.unwrap();
        let seen = w.app.seen("/paapeos/v1/actions");
        let body = seen[seen.len() - 1].body.clone().unwrap();
        assert_eq!(body["params"], received, "{given}");
    }
}

#[tokio::test]
async fn a_field_says_when_it_is_asked_for_and_what_the_command_fixes_decides() {
    let w = installed_with(REPEAT, &["plan"]).await;
    let kid = Asker::person(member());
    let tx = w.tx_for(&kid);
    let many = json!({ "type": "many", "options": [
        { "value": "mon", "label": "Monday" },
        { "value": "sun", "label": "Sunday" }
    ] });
    let fields = json!([field("days", many, "fri,mon", Value::Null)]);
    let blocks = shown(&w, &tx, vec![sent("plan", json!({}), fields.clone())]).await;
    let drawn = fields_of(&blocks[0]);
    assert_eq!(drawn.len(), 2, "{drawn:?}");
    assert_eq!(
        (drawn[0].name.as_str(), &drawn[0].when),
        ("p.repeat", &None)
    );
    // Under the name the other field is sent with.
    let when = drawn[1].when.as_ref().expect("when it is asked for");
    assert_eq!(
        (when.field.as_str(), when.is.as_slice()),
        ("p.repeat", ["weekly".to_string()].as_slice())
    );
    assert_eq!(
        (drawn[1].name.as_str(), drawn[1].required),
        ("p.days", true)
    );
    assert_eq!(drawn[1].value, "fri,mon");
    // The app's words for the choices it declared, and no choice of its own.
    let FieldKind::Many { options } = &drawn[1].kind else {
        panic!("several: {drawn:?}")
    };
    let said: Vec<(&str, &str)> = options
        .iter()
        .map(|option| (option.value.as_str(), option.label.as_str()))
        .collect();
    assert_eq!(said, [("mon", "Monday"), ("wed", "wed"), ("fri", "fri")]);

    // With the value it depends on fixed, it is always asked for, or never.
    let fixed = sent("plan", json!({ "repeat": "weekly" }), fields.clone());
    let blocks = shown(&w, &tx, vec![fixed]).await;
    let drawn = fields_of(&blocks[0]);
    assert_eq!(drawn.len(), 1, "{drawn:?}");
    assert_eq!((drawn[0].name.as_str(), &drawn[0].when), ("p.days", &None));
    let fixed = sent("plan", json!({ "repeat": "never" }), fields);
    let blocks = shown(&w, &tx, vec![fixed]).await;
    let asks = |block: &Block| matches!(block, Block::Form { fields, .. } if !fields.is_empty());
    assert!(!blocks.iter().any(asks), "{blocks:?}");
}

#[tokio::test]
async fn a_refused_form_says_nothing_of_a_field_that_is_not_asked_for() {
    let w = installed_with(REPEAT, &["plan"]).await;
    let kid = Asker::person(member());
    let tx = w.tx_for(&kid);
    let command = Command::call(format!("app.{GOALS}.plan"), json!({}));
    for (repeat, wrong) in [
        ("never", None),
        ("often", Some("p.repeat")),
        ("weekly", Some("p.days")),
    ] {
        let written: Values = [("repeat".to_string(), repeat.to_string())].into();
        let arguments: Map<String, Value> = written
            .iter()
            .map(|(name, text)| (name.clone(), json!(text)))
            .collect();
        let again = w.apps.form_again(
            crate::apps::Filled {
                command: &command,
                values: &written,
                arguments: &arguments,
                before: None,
                answer: None,
                unsent: None,
            },
            &tx,
        );
        let again = again.await;
        let marked: Vec<String> = again
            .iter()
            .flat_map(|screen| fields_of(&screen.blocks[0]))
            .filter(|field| field.error.is_some())
            .map(|field| field.name.clone())
            .collect();
        assert_eq!(marked, wrong.into_iter().collect::<Vec<_>>(), "{repeat}");
    }
}

#[tokio::test]
async fn a_card_shows_a_picture_of_the_app_by_its_id_alone() {
    let w = world_of_fields().await;
    let kid = Asker::person(member());
    let card = |id: &str, private: bool| {
        json!({ "title": "A", "lines": [], "meters": [], "image": "/logout", "picture": {
            "id": id, "path": "/logout", "alt": "The \u{202E}cover", "private": private } })
    };
    let mut cards = vec![
        card("cover-7", false),
        card("scan", true),
        card("../x", false),
    ];
    cards.extend((0..20).map(|n| card(&format!("c{n}"), false)));
    let screen =
        json!({ "blocks": [{ "type": "cards", "title": "", "style": "panel", "cards": cards }] });
    lock(&w.apps.screens).clear();
    w.app.json("/paapeos/v1/screens/", screen);
    let tx = w.tx_for(&kid);
    // The widget of the fixture that lists cards.
    let screen = w.apps.screen(GOALS, "budget", None, &tx).await.unwrap();
    let Block::Cards { cards, .. } = &screen.blocks[0] else {
        panic!("cards: {screen:?}")
    };
    let path = format!("/api/v1/apps/installed/{GOALS}/pictures/cover-7");
    let first = cards[0].picture.as_ref().unwrap();
    assert_eq!(first.path.as_deref(), Some(&*path));
    assert_eq!((first.id.as_ref(), &*first.alt), (None, "The cover"));
    assert_eq!(cards[0].image.as_deref(), Some(&*path));
    // A private one is named only where its cover is known of.
    assert!(cards[1].picture.as_ref().unwrap().private);
    assert_eq!(cards[1].image, None);
    assert_eq!((&cards[2].picture, &cards[2].image), (&None, &None));
    let kept = cards.iter().filter(|card| card.picture.is_some()).count();
    assert_eq!(kept, 12);
}
