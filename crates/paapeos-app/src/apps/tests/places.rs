//! The screens of an app's own (ADR 87): what an app may name, its main
//! button, whose screen it is, and who opens it.

use super::members::{manifest, GOALS};
use super::*;
use paapeos_core::presentation::ui::Command;

const BILLS: &str = "/paapeos/v1/screens/bills";
const BUDGET: &str = "/paapeos/v1/screens/budget";

/// The household's app with two places and a detail, which may hold every
/// block that names a place, granted `actions`.
async fn installed(actions: &[&str]) -> World {
    let w = household().await;
    let text = manifest("member")
        .replace(
            "icon = \"wallet\"",
            "icon = \"wallet\"\nplaces = [\"bills\", \"year\"]",
        )
        .replace(
            "blocks = [\"hero\", \"table\", \"notice\"]",
            "blocks = [\"table\", \"cards\", \"form\"]",
        )
        .replace(
            "blocks = [\"cards\", \"notice\"]",
            "blocks = [\"cards\", \"table\", \"form\"]",
        );
    let more = r#"
[[widgets]]
id = "year"
placement = "screen"
title = "The whole of the year"
titles = { es = "El año" }
screen = "year"
blocks = ["cards"]

[[widgets]]
id = "one"
placement = "screen"
title = "One bill"
titles = { es = "Una factura" }
screen = "one"
blocks = ["table"]
"#;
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

fn target(app: &str, screen: &str, item: Value) -> Value {
    json!({ "kind": "app_screen", "app": app, "screen": screen, "item": item })
}

fn own(screen: &str, item: Option<&str>) -> Target {
    Target::AppScreen {
        app: GOALS.into(),
        screen: screen.into(),
        item: item.map(str::to_string),
    }
}

fn table(title: &str, cells: Vec<Value>) -> Value {
    json!({ "type": "table", "title": title, "note": null,
        "columns": [{ "label": "", "numeric": false }],
        "rows": cells.into_iter().map(|cell| vec![cell]).collect::<Vec<_>>() })
}

fn water(then: Value) -> Value {
    json!({ "action": "call", "id": format!("app.{GOALS}.water"), "arguments": {}, "then": then })
}

fn form(command: Value) -> Value {
    json!({ "type": "form", "title": "Now", "note": null, "command": command,
        "fields": [], "submit": "Mine", "error": null })
}

/// What `asker` is shown of `blocks` on the first place, asked anew.
async fn shown(w: &World, asker: &Asker, blocks: Vec<Value>) -> Vec<Block> {
    lock(&w.apps.screens).clear();
    w.app.json(BILLS, json!({ "blocks": blocks }));
    let tx = w.tx_for(asker);
    unframed(
        w.apps
            .screen(GOALS, "bills", None, &tx)
            .await
            .unwrap()
            .blocks,
    )
}

#[tokio::test]
async fn an_app_leads_to_its_own_screens_and_to_no_other_place() {
    let w = installed(&["water", "dry"]).await;
    let kid = Asker::person(member());
    for (what, sent, kept) in [
        (
            "its own",
            target(GOALS, "one", json!("p-7")),
            Some(own("one", Some("p-7"))),
        ),
        (
            "a thing that is none",
            target(GOALS, "one", json!("a/../b")),
            Some(own("one", None)),
        ),
        ("another app's", target("other", "one", Value::Null), None),
        ("undeclared", target(GOALS, "secrets", Value::Null), None),
        (
            "a widget of a section",
            target(GOALS, "budget", Value::Null),
            None,
        ),
        (
            "a module",
            json!({ "kind": "module", "module": "vault" }),
            None,
        ),
        ("a place of the core", json!({ "kind": "task_form" }), None),
    ] {
        let blocks = shown(
            &w,
            &kid,
            vec![
                table(
                    "Due",
                    vec![
                        json!({ "type": "open", "text": "Power", "target": sent }),
                        json!({ "type": "command", "label": "x", "command": water(sent.clone()) }),
                    ],
                ),
                json!({ "type": "cards", "title": "", "style": "row",
                    "cards": [{ "title": "Power", "lines": [], "meters": [], "target": sent }] }),
            ],
        )
        .await;
        let [Block::Table { rows, .. }, Block::Cards { cards, .. }] = &blocks[..] else {
            panic!("{what}: {blocks:?}")
        };
        let text = "Power".to_string();
        let cell = kept.clone().map_or_else(
            || Cell::Text { text: text.clone() },
            |target| Cell::Open {
                text: text.clone(),
                target,
            },
        );
        assert_eq!(rows[0][0], cell, "{what}");
        assert_eq!(cards[0].target, kept, "{what}");
        let Cell::Command {
            command: Command::Call { then, .. },
            ..
        } = &rows[1][0]
        else {
            panic!("{what}: {rows:?}")
        };
        assert_eq!(then.as_deref(), kept.as_ref(), "{what}");
    }
}

#[tokio::test]
async fn the_main_button_is_the_first_form_after_the_mark_and_only_one() {
    let w = installed(&["mark_paid", "archive", "tick", "untick", "water", "dry"]).await;
    let boss = Asker::person(operator());
    let mark = || json!({ "type": "main" });
    let archive =
        json!({ "action": "call", "id": format!("app.{GOALS}.archive"), "arguments": {} });
    let to = |screen: &str| {
        form(json!({ "action": "open", "target": target(GOALS, screen, Value::Null) }))
    };
    let words = |blocks: &[Block]| -> Vec<&'static str> {
        blocks
            .iter()
            .map(|block| match block {
                Block::Main => "main",
                Block::Form { .. } => "form",
                Block::Table { .. } => "table",
                other => panic!("{other:?}"),
            })
            .collect()
    };
    let act = || form(water(Value::Null));
    for (what, sent, kept) in [
        ("marked", vec![mark(), act()], vec!["main", "form"]),
        (
            "a second one",
            vec![mark(), act(), mark(), act()],
            vec!["main", "form", "form"],
        ),
        (
            "not directly before",
            vec![mark(), table("t", vec![]), act()],
            vec!["table", "form"],
        ),
        ("alone", vec![mark()], vec![]),
        (
            "before a broken block",
            vec![mark(), json!({ "type": 7 })],
            vec!["broken"],
        ),
        (
            "dangerous",
            vec![mark(), form(archive), act()],
            vec!["form"],
        ),
        ("a screen", vec![mark(), to("one")], vec!["main", "form"]),
        ("a screen without the mark", vec![to("one")], vec![]),
        (
            "a screen after another",
            vec![mark(), act(), mark(), to("one")],
            vec!["main", "form"],
        ),
        ("a widget of a section", vec![mark(), to("budget")], vec![]),
        (
            "a place of the core",
            vec![
                mark(),
                form(json!({ "action": "open", "target": { "kind": "task_form" } })),
            ],
            vec![],
        ),
    ] {
        let mut blocks = shown(&w, &boss, sent).await;
        if kept == ["broken"] {
            assert!(matches!(&blocks[..], [Block::Notice { .. }]), "{what}");
            continue;
        }
        assert_eq!(words(&blocks), kept, "{what}");
        if what == "a screen" {
            let expected = Block::Form {
                title: String::new(),
                note: None,
                command: Command::Open {
                    target: Box::new(own("one", None)),
                },
                fields: Vec::new(),
                submit: "One bill".into(),
                error: None,
            };
            assert_eq!(blocks.pop(), Some(expected), "in the core's words");
        }
    }
    // It needs no line in the widget's blocks, and `form` does.
    let tx = w.tx_for(&boss);
    w.app.json(
        "/paapeos/v1/screens/year",
        json!({ "blocks": [mark(), act()] }),
    );
    let year = w.apps.screen(GOALS, "year", None, &tx).await.unwrap();
    assert_eq!(unframed(year.blocks), []);
}

#[tokio::test]
async fn a_screen_says_whose_it_is_and_an_app_never_does() {
    let w = installed(&["water", "dry"]).await;
    let kid = Asker::person(member());
    let fake = json!({ "type": "places", "app": "vault", "name": "Vault", "icon": "lock",
        "section": "apps", "places": [] });
    let cells = vec![json!({ "type": "command", "label": "x", "command": water(Value::Null) })];
    let sent = json!({ "blocks": [fake, table("Due", cells), form(water(Value::Null))] });
    let tx = Texts {
        lang: Lang::Es,
        ..w.tx_for(&kid)
    };
    w.app.json(BILLS, sent.clone());
    let screen = w.apps.screen(GOALS, "bills", None, &tx).await.unwrap();
    let Block::Places {
        app,
        name,
        icon,
        section,
        places,
    } = &screen.blocks[0]
    else {
        panic!("{screen:?}")
    };
    assert_eq!(
        [app, name, icon, section],
        [GOALS, "Finanzas personales", "wallet", "finance"]
    );
    let bar: Vec<(&str, bool)> = places
        .iter()
        .map(|place| (place.title.as_str(), place.current))
        .collect();
    assert_eq!(bar, [("Facturas", true), ("El año", false)]);
    assert_eq!(places[1].target, own("year", None));
    let titles = |blocks: &[Block]| -> Vec<String> {
        blocks
            .iter()
            .filter_map(|block| match block {
                Block::Table { title, .. } | Block::Form { title, .. } => Some(title.clone()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(screen.blocks.len(), 3, "the frame an app sent is dropped");
    assert_eq!(titles(&screen.blocks), ["Due", "Now"]);
    // The question keeps the name everywhere.
    let Block::Form {
        command: Command::Call {
            confirm: Some(asked),
            ..
        },
        ..
    } = &screen.blocks[2]
    else {
        panic!("{screen:?}")
    };
    assert!(asked.starts_with("Finanzas personales: "), "{asked}");

    // The same blocks among the core's own.
    w.app.json(BUDGET, sent);
    let section = w.apps.section_screen("finance", &tx).await.unwrap().blocks;
    assert_eq!(
        titles(&section),
        ["Finanzas personales: Due", "Finanzas personales: Now"]
    );
    assert!(!section.iter().any(|b| matches!(b, Block::Places { .. })));
    let Block::Cards { cards, .. } = &section[0] else {
        panic!("{section:?}")
    };
    assert_eq!(cards[0].target, Some(own("bills", None)));
    assert_eq!(cards[0].url, None, "its own screens come first");
    let Block::Cards { cards, style, .. } = &section[1] else {
        panic!("{section:?}")
    };
    assert_eq!(*style, CardStyle::Row);
    assert_eq!(cards.len(), 1, "a place of the bar is not listed again");
    assert_eq!(cards[0].title, "Una factura");
    assert_eq!(cards[0].target, Some(own("one", None)));

    // A button that only opens a screen says whose it is there as well.
    let to = json!({ "action": "open", "target": target(GOALS, "one", Value::Null) });
    lock(&w.apps.screens).clear();
    w.app
        .json(BUDGET, json!({ "blocks": [{ "type": "main" }, form(to)] }));
    let section = w.apps.section_screen("finance", &tx).await.unwrap().blocks;
    assert_eq!(titles(&section), ["Finanzas personales"]);

    // A detail is no place of the bar.
    w.app
        .json("/paapeos/v1/screens/one", json!({ "blocks": [] }));
    let one = w.apps.screen(GOALS, "one", Some("p-7"), &tx).await.unwrap();
    assert!(
        matches!(&one.blocks[..], [Block::Places { places, .. }]
            if places.len() == 2 && places.iter().all(|place| !place.current)),
        "{one:?}"
    );
}

#[tokio::test]
async fn a_form_that_is_refused_keeps_the_title_it_had() {
    let w = installed(&["water", "dry"]).await;
    let kid = Asker::person(member());
    let tx = w.tx_for(&kid);
    let sent = json!({ "blocks": [form(water(Value::Null))] });
    let title = |form: &Block| match form {
        Block::Form { title, .. } => title.clone(),
        other => panic!("{other:?}"),
    };
    w.app.json(BILLS, sent.clone());
    let screen = w.apps.screen(GOALS, "bills", None, &tx).await.unwrap();
    let Block::Form { command, .. } = &screen.blocks[1] else {
        panic!("{screen:?}")
    };
    let kept = w.apps.form_kept(command, &tx).unwrap();
    assert_eq!(title(&kept), "Now");
    // Among the core's own as well: the one that says whose it is.
    w.app.json(BUDGET, sent);
    w.apps.section_screen("finance", &tx).await.unwrap();
    let kept = w.apps.form_kept(command, &tx).unwrap();
    assert_eq!(title(&kept), "Personal finance: Now");
}

#[tokio::test]
async fn each_thing_of_a_list_is_an_answer_of_its_own() {
    let w = installed(&[]).await;
    let kid = Asker::person(member());
    let tx = w.tx_for(&kid);
    w.app
        .json("/paapeos/v1/screens/one", json!({ "blocks": [] }));
    for item in [
        Some("p-7"),
        Some("p-8"),
        Some("p-7"),
        None,
        // Not well formed: none, which was asked already.
        Some("../p"),
    ] {
        w.apps.screen(GOALS, "one", item, &tx).await.unwrap();
    }
    let asked: Vec<String> = w
        .app
        .seen("/paapeos/v1/screens/one")
        .into_iter()
        .map(|seen| seen.path)
        .collect();
    let of = |query: &str| format!("/paapeos/v1/screens/one{query}");
    assert_eq!(asked, [of("?item=p-7"), of("?item=p-8"), of("")]);
}

#[tokio::test]
async fn a_screen_that_is_not_the_readers_is_not_installed() {
    let w = installed(&[]).await;
    let kid = Asker::person(member());
    w.app.json(BILLS, json!({ "blocks": [] }));
    let ask = |apps: Apps, app: &'static str, screen: &'static str| {
        let tx = w.tx_for(&kid);
        async move { apps.place_screen((app, screen, None), &tx).await }
    };
    assert!(ask(w.apps.clone(), GOALS, "bills").await.is_ok());
    let hidden = ruled(
        &w,
        &format!("[apps.{GOALS}.people]\nkid = \"none\"\n"),
        &member(),
    );
    let gone = refusal(not_installed(GOALS));
    for (apps, screen) in [
        (w.apps.clone(), "nowhere"),
        (w.apps.clone(), "budget"),
        (hidden, "bills"),
    ] {
        let refused = refusal(ask(apps, GOALS, screen).await.unwrap_err());
        assert_eq!(refused, gone, "{screen}");
    }
    let unknown = refusal(ask(w.apps.clone(), "other", "bills").await.unwrap_err());
    assert_eq!(unknown.message, gone.message.replace(GOALS, "other"));
}
