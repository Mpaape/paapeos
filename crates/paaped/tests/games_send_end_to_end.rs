//! A game sent to a television end to end (ADR 50): the real `paaped`
//! binary, a television that signs in as one does and asks for itself, and
//! people who may and may not send something to it. The gaming computer
//! never answers: opening its stream is the television's own work.

mod support;

use paapeos_core::model::AuditOutcome;
use reqwest::Method;
use serde_json::{json, Value};
use support::house::{act_as, browser, call, get_as, mcp, named_device_of, page};
use support::{Lab, LabOptions, OPERATOR_TOKEN, VIEWER_TOKEN};

const SENT: &str = "api/v1/games/sent";

fn read(answer: (u16, String)) -> Value {
    assert_eq!(answer.0, 200, "{}", answer.1);
    serde_json::from_str(&answer.1).unwrap()
}

/// Sends the computer's Steam to `television` as the holder of `token`.
async fn send(lab: &Lab, token: &str, television: &str) -> (u16, Value) {
    let arguments = json!({ "source": "tower", "app": 1, "television": television });
    act_as(lab, "games_send", token, arguments, false).await
}

/// What the television says of the game `id`: the server's status.
async fn answer(lab: &Lab, television: &str, id: &str, answer: &str) -> u16 {
    let path = format!("{SENT}/{id}");
    let said = Some(json!({ "answer": answer }));
    call(lab, Method::POST, &path, television, said).await.0
}

/// What the sender reads of the operation `id`: its state and sentence.
async fn became(lab: &Lab, id: &str) -> (String, String) {
    let path = format!("api/v1/operations/{id}");
    let one = read(get_as(lab, &path, OPERATOR_TOKEN).await);
    let text = |key: &str| one[key].as_str().unwrap_or_default().to_owned();
    (text("state"), text("detail"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_game_is_sent_asked_about_and_what_became_of_it_is_read() {
    let extra = r#"
[[services]]
id = "tower"
adapter = "sunshine"
url = "http://127.0.0.1:1"
[services.options]
apps = ["Desktop", "Steam"]

[[sections]]
id = "games"
icon = "games"
order = 17
names = { en = "Games", es = "Juegos", pt = "Jogos" }

[access.televisions.bedroom]
people = { viewer = "operate" }
"#;
    let options = LabOptions {
        extra: extra.into(),
        ..LabOptions::default()
    };
    let lab = Lab::start_with("games-send", options).await;
    let living = named_device_of(&lab, "operator", "Living room").await;
    let bedroom = named_device_of(&lab, "operator", "Bedroom").await;

    // A device is a television once its application asked what waits for it.
    let list = "api/v1/games/televisions";
    let none = read(get_as(&lab, list, OPERATOR_TOKEN).await);
    assert_eq!(none["televisions"], json!([]));
    for television in [&living, &bedroom] {
        let nothing = read(get_as(&lab, SENT, television).await);
        assert_eq!(nothing["sent"], Value::Null);
    }
    let (status, body) = get_as(&lab, SENT, OPERATOR_TOKEN).await;
    assert_eq!(status, 403, "no television's own credential: {body}");
    let all = read(get_as(&lab, list, OPERATOR_TOKEN).await);
    let id_of = |name: &str| {
        let all = all["televisions"].as_array().unwrap();
        let one = all.iter().find(|one| one["name"] == name);
        let one = one.unwrap_or_else(|| panic!("{name}: {all:?}"));
        one["id"].as_str().unwrap().to_owned()
    };
    let (living_id, bedroom_id) = (id_of("Living room"), id_of("Bedroom"));
    let (_, listed) = mcp(
        &lab,
        VIEWER_TOKEN,
        "tools/call",
        json!({ "name": "games_televisions", "arguments": {} }),
    )
    .await;
    assert!(
        listed.contains("Bedroom") && !listed.contains("Living room"),
        "the rule names one alone: {listed}"
    );

    // Without the right nothing waits there, and the attempt is audited.
    let (status, refused) = send(&lab, VIEWER_TOKEN, &living_id).await;
    assert_eq!(status, 403, "{refused}");
    assert_eq!(read(get_as(&lab, SENT, &living).await)["sent"], Value::Null);
    let (status, sent) = send(&lab, VIEWER_TOKEN, &bedroom_id).await;
    assert_eq!(status, 202, "{sent}");
    let asked = read(get_as(&lab, SENT, &bedroom).await);
    assert_eq!(asked["sent"]["from"], "viewer");

    // The page of the application has a button for each television.
    let cookie = browser(&lab, OPERATOR_TOKEN).await;
    let place = "games/send?source=tower&app=1";
    let (status, body) = page(&lab, place, &cookie).await;
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("Play on Living room"), "{body}");

    // A newer one takes the place of the one before, whose sender reads it.
    let (status, first) = send(&lab, OPERATOR_TOKEN, &living_id).await;
    assert_eq!(status, 202, "{first}");
    let first = first["operation"]["id"].as_str().unwrap().to_owned();
    let (state, said) = became(&lab, &first).await;
    assert_eq!(state, "running");
    assert!(said.starts_with("Waiting for an answer on Living room"));
    let (_, second) = send(&lab, OPERATOR_TOKEN, &living_id).await;
    let second = second["operation"]["id"].as_str().unwrap().to_owned();
    let (state, said) = became(&lab, &first).await;
    assert_eq!(state, "failed");
    assert!(said.starts_with("Another game was sent"), "{said}");

    // One device alone is asked and answers.
    let asked = read(get_as(&lab, SENT, &living).await);
    assert_eq!(asked["sent"]["id"], second.as_str());
    let what = json!({ "kind": "computer", "id": "tower", "name": "tower", "app": "Steam" });
    assert_eq!(asked["sent"]["what"], what);
    assert_eq!(answer(&lab, &bedroom, &second, "play").await, 404);
    assert_eq!(answer(&lab, &living, &first, "play").await, 404);
    assert_eq!(answer(&lab, &living, &second, "play").await, 204);
    assert!(became(&lab, &second).await.1.contains("is being opened"));
    assert_eq!(answer(&lab, &living, &second, "opened").await, 204);
    let opened = "Steam was opened on Living room.";
    assert_eq!(
        became(&lab, &second).await,
        ("succeeded".to_owned(), opened.to_owned())
    );
    let (_, body) = page(&lab, place, &cookie).await;
    assert!(body.contains(opened), "{body}");

    // Not now has a sentence of its own.
    let (_, third) = send(&lab, OPERATOR_TOKEN, &living_id).await;
    let third = third["operation"]["id"].as_str().unwrap().to_owned();
    assert_eq!(answer(&lab, &living, &third, "not_now").await, 204);
    let (state, said) = became(&lab, &third).await;
    assert_eq!(state, "failed");
    assert_eq!(said, "Not now, was the answer on Living room.");

    let audit = lab.audit().await;
    let has = |actor: &str, action: &str, ok: fn(&AuditOutcome) -> bool| {
        audit
            .iter()
            .any(|one| one.actor == actor && one.action == action && ok(&one.outcome))
    };
    assert!(has("viewer", "games.send", |end| matches!(
        end,
        AuditOutcome::Refused(_)
    )));
    assert!(has("operator", "games.send", |end| *end
        == AuditOutcome::Succeeded));
    assert!(
        audit
            .iter()
            .any(|one| one.action == "games.sent" && one.outcome == AuditOutcome::Succeeded),
        "{audit:?}"
    );
    let audit = format!("{audit:?}");
    assert!(!audit.contains("Steam"), "the audit names no game: {audit}");
}
