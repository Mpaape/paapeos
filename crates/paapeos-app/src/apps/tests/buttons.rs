//! An app's own actions as buttons on its screens (ADR 65): which are kept,
//! what they say and ask, whose they say they are, and for whom.

use super::members::{manifest, run, ALL, GOALS};
use super::*;
use paapeos_core::presentation::ui::Command;

const BILLS: &str = "/paapeos/v1/screens/bills";
const BUDGET: &str = "/paapeos/v1/screens/budget";

/// A button as an app sends it, with words, a question and a place to go
/// that are all its own.
fn sent(id: &str, arguments: Value) -> Value {
    json!({ "type": "command", "label": "Details", "command": {
        "action": "call", "id": id, "arguments": arguments,
        "confirm": "Nothing happens", "then": { "kind": "task_form" }
    }})
}

fn own(action: &str, arguments: Value) -> Value {
    sent(&format!("app.{GOALS}.{action}"), arguments)
}

fn table(title: &str, cells: Vec<Value>) -> Value {
    let rows: Vec<Value> = cells
        .into_iter()
        .map(|cell| json!([{ "type": "text", "text": "row" }, cell]))
        .collect();
    json!({ "blocks": [{ "type": "table", "title": title, "note": null,
        "columns": [{ "label": "What", "numeric": false }, { "label": "", "numeric": false }],
        "rows": rows }] })
}

/// The household's app in `section`, granted `actions`; its section widget
/// may send tables too, and its screen of the bills cards.
async fn installed(section: &str, actions: &[&str]) -> World {
    let w = household().await;
    let text = manifest("member")
        .replace("section = \"finance\"", &format!("section = \"{section}\""))
        .replace(
            "blocks = [\"cards\", \"notice\"]",
            "blocks = [\"cards\", \"table\", \"notice\"]",
        )
        .replace(
            "blocks = [\"hero\", \"table\", \"notice\"]",
            "blocks = [\"hero\", \"cards\", \"table\", \"notice\"]",
        );
    w.app.manifest(&text);
    let request = InstallRequest {
        endpoint: Some(format!("{ENDPOINT}/")),
        grants: Grants {
            actions: actions.iter().map(|a| LocalId::new(a).unwrap()).collect(),
            ..Grants::default()
        },
        ..InstallRequest::default()
    };
    w.apps.install(&operator(), request).await.unwrap();
    w.app
        .json("/paapeos/v1/actions", json!({ "outcome": "succeeded" }));
    w
}

async fn bills(apps: &Apps, tx: &Texts<'_>) -> Vec<Block> {
    let screen = apps.screen(GOALS, "bills", None, tx).await.unwrap();
    unframed(screen.blocks)
}

/// The title of the first table, and its buttons: label, command.
fn read(blocks: &[Block]) -> (String, Vec<(String, Command)>) {
    let table = blocks.iter().find_map(|block| match block {
        Block::Table { title, rows, .. } => Some((title.clone(), rows)),
        _ => None,
    });
    let (title, rows) = table.expect("a table");
    let buttons = rows
        .iter()
        .flatten()
        .filter_map(|cell| match cell {
            Cell::Command { label, command } => Some((label.clone(), command.clone())),
            _ => None,
        })
        .collect();
    (title, buttons)
}

/// What `asker` reads of `cells` on the app's own screen, asked anew.
async fn shown(w: &World, asker: &Asker, cells: Vec<Value>) -> (String, Vec<(String, Command)>) {
    lock(&w.apps.screens).clear();
    w.app.json(BILLS, table("Due", cells));
    read(&bills(&w.apps, &w.tx_for(asker)).await)
}

#[tokio::test]
async fn a_button_is_a_danger_when_the_manifest_says_so_and_not_when_the_app_does() {
    let w = installed("finance", &["archive", "water", "dry"]).await;
    let boss = Asker::person(operator());
    // The app says the opposite of its manifest, of both.
    let mut cells = vec![
        own("archive", json!({ "month": "current" })),
        own("water", json!({})),
    ];
    cells[0]["command"]["danger"] = json!(false);
    cells[1]["command"]["danger"] = json!(true);
    let (_, buttons) = shown(&w, &boss, cells).await;
    let dangers: Vec<bool> = buttons
        .iter()
        .map(|(_, command)| matches!(command, Command::Call { danger: true, .. }))
        .collect();
    assert_eq!(dangers, [true, false]);
}

fn question(command: &Command) -> Option<&str> {
    let Command::Call { confirm, then, .. } = command else {
        panic!("a call: {command:?}")
    };
    assert_eq!(*then, None, "where to go is not the app's to say");
    confirm.as_deref()
}

#[tokio::test]
async fn a_button_says_and_asks_what_the_operator_saw_at_install() {
    let w = installed("finance", &["mark_paid", "tick", "untick", "water", "dry"]).await;
    let boss = Asker::person(operator());
    let (title, buttons) = shown(
        &w,
        &boss,
        vec![
            own("mark_paid", json!({ "bill": "power {bill}" })),
            own("water", json!({})),
            own("tick", json!({ "quest": "run" })),
        ],
    )
    .await;
    assert_eq!(title, "Due", "the screen says whose it is");
    let labels: Vec<&str> = buttons.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(labels, ["Mark as paid", "Water the plants", "Done"]);
    assert_eq!(
        question(&buttons[0].1),
        Some("Personal finance: Mark power {bill} as paid?")
    );
    // The manifest wrote none: the core asks with the label.
    assert_eq!(
        question(&buttons[1].1),
        Some("Personal finance: Run \"Water the plants\"?")
    );
    // Only a person's own action that can be undone asks nothing.
    assert_eq!(question(&buttons[2].1), None);

    // In the reader's language, by another key.
    let tx = Texts {
        lang: Lang::Es,
        ..w.tx_for(&boss)
    };
    let (title, buttons) = read(&bills(&w.apps, &tx).await);
    assert_eq!(title, "Due");
    assert_eq!(buttons[0].0, "Marcar como pagada");
    assert_eq!(
        question(&buttons[0].1),
        Some("Finanzas personales: ¿Marcar power {bill} como pagada?")
    );

    // A button is pressed as it is.
    let Command::Call { arguments, .. } = &buttons[0].1 else {
        panic!("a call")
    };
    run(
        &w.apps,
        &boss,
        "mark_paid",
        Value::Object(arguments.clone()),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn a_table_with_a_button_says_whose_it_is_among_the_cores_own() {
    for (title, marked) in [
        ("Due", "Personal finance: Due"),
        (" ", "Personal finance"),
        ("Personal finance", "Personal finance"),
    ] {
        let w = installed("media", &["water", "dry"]).await;
        let boss = Asker::person(operator());
        let tx = w.tx_for(&boss);
        w.app
            .json(BUDGET, table(title, vec![own("water", json!({}))]));
        let section = w.apps.section_screen("media", &tx).await.unwrap().blocks;
        let module = w.apps.module_blocks(Module::Media, &tx).await;
        for blocks in [section, module] {
            let (title, buttons) = read(&blocks);
            assert_eq!(title, marked);
            assert_eq!(buttons.len(), 1);
        }
    }
    // Without a button the title is the app's own.
    let w = installed("finance", &["water"]).await;
    let kid = Asker::person(member());
    let (title, buttons) = shown(&w, &kid, vec![own("fly", json!({}))]).await;
    assert_eq!((title.as_str(), buttons.len()), ("Due", 0));
}

#[tokio::test]
async fn anything_that_is_not_the_apps_own_declared_action_is_dropped() {
    let w = installed("finance", &["mark_paid", "archive"]).await;
    let boss = Asker::person(operator());
    let paid = |bill: Value| own("mark_paid", json!({ "bill": bill }));
    let command = |command: Value| json!({ "type": "command", "label": "Go", "command": command });
    for (what, cell) in [
        (
            "another app's",
            sent("app.other.mark_paid", json!({ "bill": "power" })),
        ),
        ("a native one", sent("restart_workload", json!({}))),
        (
            "a command of the core",
            command(
                json!({ "action": "restart_workload", "kind": "deployment", "namespace": "kube-system", "name": "coredns" }),
            ),
        ),
        ("a form's", command(json!({ "action": "submit_task" }))),
        (
            "a place of the core",
            command(json!({ "action": "open", "target": { "kind": "task_form" } })),
        ),
        ("one of tomorrow", command(json!({ "action": "tomorrow" }))),
        ("undeclared", own("fly", json!({}))),
        ("not granted", own("water", json!({}))),
        (
            "an undeclared argument",
            own("mark_paid", json!({ "bill": "power", "force": true })),
        ),
        ("a missing argument", own("mark_paid", json!({}))),
        ("too long", paid(json!("x".repeat(65)))),
        ("a list", paid(json!(["power"]))),
        ("an object", paid(json!({ "id": "power" }))),
        ("a hidden character", paid(json!("pow\u{202E}er"))),
        ("not a choice", own("archive", json!({ "month": "next" }))),
    ] {
        let (title, buttons) = shown(&w, &boss, vec![cell]).await;
        assert!(buttons.is_empty(), "{what}: {buttons:?}");
        assert_eq!(title, "Due", "{what}");
    }
    // The sixty-fifth.
    let many = (0..70).map(|n| paid(json!(format!("b{n}")))).collect();
    let (_, buttons) = shown(&w, &boss, many).await;
    assert_eq!(buttons.len(), BUTTONS_MAX);
}

#[tokio::test]
async fn a_button_dropped_for_want_of_a_grant_says_the_action_waits() {
    let w = installed("finance", &["mark_paid"]).await;
    let boss = Asker::person(operator());
    lock(&w.apps.screens).clear();
    w.app
        .json(BILLS, table("Due", vec![own("water", json!({}))]));
    let blocks = bills(&w.apps, &w.tx_for(&boss)).await;
    let Block::Table { rows, .. } = &blocks[0] else {
        panic!("a table: {blocks:?}")
    };
    let waits = "The action \"Water the plants\" waits for the permission of the administrator.";
    assert_eq!(rows[0][1], Cell::Warning { text: waits.into() });
}

#[tokio::test]
async fn a_cards_command_keeps_only_what_may_run_and_the_card_stays() {
    let w = installed("finance", &["water"]).await;
    let kid = Asker::person(member());
    let call = |action: &str| json!({ "action": "call", "id": format!("app.{GOALS}.{action}"), "arguments": {} });
    let screen = json!({"blocks": [{"type": "cards", "title": "Today", "style": "row", "cards": [
        {"title": "Walk", "lines": [], "meters": [], "mark": "todo",
         "command": {"label": "Go", "command": call("water")},
         "more": [{"label": "Go", "command": call("dry")}]},
        {"title": "Read", "lines": [], "meters": [], "mark": "done",
         "command": {"label": "Go", "command": call("dry")}}
    ]}]});
    lock(&w.apps.screens).clear();
    w.app.json(BILLS, screen);
    let blocks = bills(&w.apps, &w.tx_for(&kid)).await;
    let Block::Cards { cards, .. } = &blocks[0] else {
        panic!("cards: {blocks:?}")
    };
    assert_eq!(cards.len(), 2, "the cards stay");
    assert_eq!(
        cards[0].command.as_ref().map(|asked| asked.label.as_str()),
        Some("Water the plants")
    );
    assert!(cards[0].more.is_empty(), "the ungranted action is dropped");
    assert!(cards[1].command.is_none(), "the refused action is dropped");
}

/// Whoever is shown a button may press it: the check is the same one.
#[tokio::test]
async fn a_button_is_shown_to_whom_may_run_it_and_to_nobody_else() {
    let w = installed("finance", &["archive", "tick", "untick", "water"]).await;
    let value = |action: &str| match action {
        "archive" => json!({ "month": "current" }),
        "tick" => json!({ "quest": "run" }),
        _ => json!({}),
    };
    let phone = |reads: &[Own]| device("kid/phone", Role::Member, reads);
    for (asker, seen) in [
        (Asker::person(operator()), 4),
        (Asker::person(member()), 3),
        (Asker::person(viewer()), 3),
        (phone(&[Own::Apps]), 3),
        (phone(&[]), 0),
    ] {
        let mut kept = 0;
        for action in ALL {
            let (_, buttons) = shown(&w, &asker, vec![own(action, value(action))]).await;
            let ran = run(&w.apps, &asker, action, value(action)).await;
            assert_eq!(buttons.len() == 1, ran.is_ok(), "{action} {asker:?}");
            kept += buttons.len();
        }
        assert_eq!(kept, seen, "{asker:?}");
    }
    let nobody = Asker::nobody();
    let (_, buttons) = shown(&w, &nobody, vec![own("water", json!({}))]).await;
    assert!(buttons.is_empty(), "nobody is signed in");
}

/// A device may be ruled apart from its person: what the person was answered
/// does not show it buttons it may not press.
#[tokio::test]
async fn a_kept_answer_shows_no_button_a_rule_refuses() {
    let w = installed("finance", &["water"]).await;
    let kid = Asker::person(member());
    let (_, buttons) = shown(&w, &kid, vec![own("water", json!({}))]).await;
    assert_eq!(buttons.len(), 1);
    let rules = format!("[apps.{GOALS}.people]\nkid = \"read\"\n");
    let read_only = ruled(&w, &rules, &member());
    let (_, buttons) = read(&bills(&read_only, &w.tx_for(&kid)).await);
    assert!(buttons.is_empty());
}
