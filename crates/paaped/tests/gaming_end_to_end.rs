//! Gaming computers end to end (ADR 50): the real `paaped` binary reads
//! computers whose Sunshine this test plays, sends the magic packet to a
//! socket this test listens on, waits until the computer answers, gives up
//! at its wait, stops when told, refuses a viewer and audits every attempt.
//! A computer that sleeps is not here: that needs a real one.

mod support;

use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use paapeos_client::{Called, ClientError};
use paapeos_core::api::actions::{CallRequest, ErrorKind, Operation, OperationState};
use paapeos_core::gaming::{ComputerEntry, ComputerStatus};
use paapeos_core::model::AuditOutcome;
use paapeos_core::presentation::ui::{Block, Cell};
use paapeos_core::Section;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use support::{Lab, LabOptions, OPERATOR_TOKEN};
use tokio::net::{TcpListener, UdpSocket};

/// A computer's Sunshine: it answers nothing until it has booted.
async fn server_info(State(booted): State<Arc<AtomicBool>>) -> impl IntoResponse {
    if !booted.load(Ordering::SeqCst) {
        // Longer than paapeOS waits for one look, as a sleeping computer.
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/xml")],
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><root status_code=\"200\">\
         <hostname>tower</hostname><uniqueid>ABC-123</uniqueid>\
         <mac>00:00:00:00:00:00</mac><PairStatus>0</PairStatus>\
         <currentgame>0</currentgame><state>SUNSHINE_SERVER_FREE</state></root>",
    )
}

async fn fake_sunshine() -> (Arc<AtomicBool>, u16) {
    let booted = Arc::new(AtomicBool::new(false));
    let app = Router::new()
        .route("/serverinfo", get(server_info))
        .with_state(booted.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (booted, port)
}

fn computer(id: &str, port: u16, broadcast: u16, wait: u64) -> String {
    format!(
        r#"
[[services]]
id = "{id}"
adapter = "sunshine"
url = "http://127.0.0.1:{port}"
[services.options]
mac = "02:00:5e:10:00:01"
broadcast = "127.0.0.1:{broadcast}"
apps = ["Desktop", "Steam"]
wake_seconds = {wait}
"#
    )
}

fn request(id: &str) -> CallRequest {
    CallRequest {
        arguments: serde_json::json!({ "computer": id })
            .as_object()
            .cloned()
            .unwrap(),
        ..CallRequest::default()
    }
}

async fn run(lab: &Lab, action: &str, id: &str) -> Operation {
    match lab.operator.call_action(action, &request(id), None).await {
        Ok(Called::Ran(answer)) => answer.operation,
        other => panic!("{action} {id}: {other:?}\n{}", lab.server_log()),
    }
}

async fn ended(lab: &Lab, operation: &Operation) -> Operation {
    let began = Instant::now();
    loop {
        let now = lab.operator.operation(&operation.id.0).await.unwrap();
        if now.state.is_final() {
            return now;
        }
        assert!(
            began.elapsed() < Duration::from_secs(40),
            "still {now:?}\n{}",
            lab.server_log()
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn status(computer: &ComputerEntry) -> Option<ComputerStatus> {
    match &computer.state {
        Section::Ready(state) => Some(state.status),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_computer_is_woken_waited_for_timed_out_and_let_go() {
    let (booted, tower) = fake_sunshine().await;
    let (_never, attic) = fake_sunshine().await;
    let (_never_either, cellar) = fake_sunshine().await;
    let packets = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let to = packets.local_addr().unwrap().port();
    let extra = format!(
        "{}{}{}\n[[sections]]\nid = \"games\"\nicon = \"games\"\norder = 17\nnames = {{ en = \"Games\", es = \"Juegos\", pt = \"Jogos\" }}\n",
        computer("tower", tower, to, 60),
        computer("attic", attic, to, 4),
        computer("cellar", cellar, to, 600),
    );
    let lab = Lab::start_with(
        "gaming",
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await;

    // All off; an operator may wake them, a viewer may not.
    let view = lab.operator.gaming_computers().await.unwrap();
    assert_eq!(view.computers.len(), 3);
    for one in &view.computers {
        assert_eq!(status(one), Some(ComputerStatus::Off), "{one:?}");
        assert!(one.may_wake && !one.waking);
        assert_eq!(one.program, "Moonlight");
        assert_eq!(one.apps, ["Desktop", "Steam"]);
    }
    let view = lab.viewer.gaming_computers().await.unwrap();
    assert!(view.computers.iter().all(|one| !one.may_wake));
    let refused = lab
        .viewer
        .call_action("gaming_wake", &request("tower"), None)
        .await;
    assert!(
        matches!(&refused, Err(ClientError::Action { body, .. }) if body.kind == ErrorKind::Forbidden),
        "{refused:?}"
    );
    let audit = lab.audit().await;
    assert!(
        audit.iter().any(|event| event.actor == "viewer"
            && event.action == "gaming.wake"
            && event.target == "tower"
            && matches!(event.outcome, AuditOutcome::Refused(_))),
        "{audit:?}"
    );

    // The magic packet for the declared address arrives.
    let wake = run(&lab, "gaming_wake", "tower").await;
    assert_eq!(wake.state, OperationState::Running);
    let mut packet = [0u8; 200];
    let length = tokio::time::timeout(Duration::from_secs(10), packets.recv(&mut packet))
        .await
        .expect("a packet")
        .unwrap();
    let mac = [0x02, 0x00, 0x5e, 0x10, 0x00, 0x01];
    let expected = [[0xff; 6].to_vec(), mac.repeat(16)].concat();
    assert_eq!(length, 102);
    assert_eq!(&packet[..length], expected.as_slice());

    // One wait per computer.
    let twice = lab
        .operator
        .call_action("gaming_wake", &request("tower"), None)
        .await;
    assert!(
        matches!(&twice, Err(ClientError::Action { body, .. }) if body.kind == ErrorKind::Conflict),
        "{twice:?}"
    );

    // It boots after a while, and the wait succeeds.
    tokio::time::sleep(Duration::from_secs(2)).await;
    booted.store(true, Ordering::SeqCst);
    let done = ended(&lab, &wake).await;
    assert_eq!(done.state, OperationState::Succeeded, "{done:?}");
    let view = lab.operator.gaming_computers().await.unwrap();
    assert_eq!(status(&view.computers[0]), Some(ComputerStatus::Free));

    // One that never answers fails at its wait.
    let wake = run(&lab, "gaming_wake", "attic").await;
    let done = ended(&lab, &wake).await;
    assert_eq!(done.state, OperationState::Failed, "{done:?}");
    assert!(done.detail.unwrap().contains("after 4 s"));

    // A wait that is stopped ends, and says the packet stays sent.
    let wake = run(&lab, "gaming_wake", "cellar").await;
    let screen = lab.operator.games_screen().await.unwrap();
    let stop = screen.blocks.iter().any(|block| {
        matches!(block, Block::Table { rows, .. } if rows.iter().any(|row| {
            matches!(row.last(), Some(Cell::Command { label, .. }) if label == "Stop waiting")
        }))
    });
    assert!(stop, "{screen:?}");
    let cancel = run(&lab, "gaming_wake_cancel", "cellar").await;
    assert_eq!(cancel.state, OperationState::Succeeded, "{cancel:?}");
    assert!(cancel.detail.unwrap().contains("cannot be withdrawn"));
    let done = ended(&lab, &wake).await;
    assert_eq!(done.state, OperationState::Failed, "{done:?}");
    assert!(done.detail.unwrap().starts_with("cancelled"));

    // The page that hands over names the program and no host.
    let page = reqwest::Client::new()
        .get(format!("{}/games/computers/tower/play?app=1", lab.url()))
        .bearer_auth(OPERATOR_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), 200);
    let page = page.text().await.unwrap();
    assert!(
        page.contains("Open Moonlight on this device and choose Steam on tower."),
        "{page}"
    );
    assert!(!page.contains(&format!("127.0.0.1:{tower}")), "{page}");

    let audit = lab.audit().await;
    for (action, target, ok) in [
        ("gaming.wake", "tower", true),
        ("gaming.wake_ready", "tower", true),
        ("gaming.wake_ready", "attic", false),
        ("gaming.wake_ready", "cellar", false),
        ("gaming.wake_cancel", "cellar", true),
    ] {
        assert!(
            audit.iter().any(|event| event.action == action
                && event.target == target
                && (event.outcome == AuditOutcome::Succeeded) == ok),
            "{action} {target}: {audit:?}"
        );
    }
}

/// A computer this test plays, with its web interface: asleep it answers
/// nothing, and the packet that wakes it makes it free.
#[derive(Default)]
struct Played {
    /// `off`, `FREE` or `BUSY`.
    state: std::sync::Mutex<&'static str>,
    closed: std::sync::atomic::AtomicUsize,
}

impl Played {
    fn is(&self, state: &'static str) {
        *self.state.lock().unwrap() = state;
    }

    fn closed(&self) -> usize {
        self.closed.load(Ordering::SeqCst)
    }
}

async fn its_state(State(computer): State<Arc<Played>>) -> impl IntoResponse {
    let state = *computer.state.lock().unwrap();
    if state == "off" {
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><root status_code=\"200\">\
         <hostname>played</hostname><uniqueid>ABC-123</uniqueid>\
         <state>SUNSHINE_SERVER_{state}</state></root>"
    );
    ([(header::CONTENT_TYPE, "application/xml")], xml)
}

/// `POST /api/apps/close`, as `confighttp.cpp` answers it.
async fn its_close(
    State(computer): State<Arc<Played>>,
    headers: axum::http::HeaderMap,
) -> (StatusCode, &'static str) {
    // "admin:secret"
    let known = headers.get(header::AUTHORIZATION);
    if known.is_none_or(|value| value != "Basic YWRtaW46c2VjcmV0") {
        return (StatusCode::UNAUTHORIZED, r#"{"status":false}"#);
    }
    computer.closed.fetch_add(1, Ordering::SeqCst);
    computer.is("FREE");
    (StatusCode::OK, r#"{"status":true}"#)
}

/// Starts it, `state` first: itself, its port, and the one its packet is
/// waited for at.
async fn play_computer(state: &'static str) -> (Arc<Played>, u16, u16) {
    let computer = Arc::new(Played::default());
    computer.is(state);
    let app = Router::new()
        .route("/serverinfo", get(its_state))
        .route("/api/apps/close", axum::routing::post(its_close))
        .with_state(computer.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let packets = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let wakes = packets.local_addr().unwrap().port();
    let woken = computer.clone();
    tokio::spawn(async move {
        let mut packet = [0u8; 200];
        while packets.recv(&mut packet).await.is_ok() {
            tokio::time::sleep(Duration::from_secs(1)).await;
            woken.is("FREE");
        }
    });
    (computer, port, wakes)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_game_is_played_on_the_computer_that_can_and_the_computer_given_back() {
    use serde_json::{json, Value};
    use support::house::{act, act_as, browser_of, get_as, mcp, named_device_of, page, version};

    let (tower, tower_port, tower_wakes) = play_computer("BUSY").await;
    let (attic, attic_port, attic_wakes) = play_computer("off").await;
    let secrets = support::TempDir::new("gaming-games");
    let password = secrets.path().join("password");
    std::fs::write(&password, "secret\n").unwrap();
    let password = support::toml_string(&password.display().to_string());
    let one = |id: &str, port: u16, wakes: u16, apps: &str| {
        format!(
            r#"
[[services]]
id = "{id}"
name = "{id}"
adapter = "sunshine"
url = "http://127.0.0.1:{port}"
token_file = {password}
[services.options]
mac = "02:00:5e:10:00:01"
broadcast = "127.0.0.1:{wakes}"
apps = {apps}
wake_seconds = 60
username = "admin"
admin_url = "http://127.0.0.1:{port}"
[access.services.{id}]
people = {{ operator = "operate" }}
"#
        )
    };
    let extra = format!(
        "{}{}\n[[sections]]\nid = \"games\"\nicon = \"games\"\norder = 17\naudience = \"member\"\nnames = {{ en = \"Games\", es = \"Juegos\", pt = \"Jogos\" }}\n",
        one("tower", tower_port, tower_wakes, r#"["Desktop", "Ação Total"]"#),
        one(
            "attic",
            attic_port,
            attic_wakes,
            r#"["Desktop", { name = "launcher.exe", game = "ACAO TOTAL" }]"#
        ),
    );
    let options = LabOptions {
        extra,
        ..LabOptions::default()
    };
    let lab = Lab::start_with("gaming-games", options).await;
    for name in ["ana", "bo"] {
        let version = version(&lab).await;
        let member = json!({ "version": version, "name": name, "role": "member" });
        let (status, added) = act(&lab, "people_add", member).await;
        assert_eq!(status, 200, "{added}");
    }
    for id in ["tower", "attic"] {
        for (person, may) in [("ana", "operate"), ("bo", "read")] {
            let version = version(&lab).await;
            let rule = json!({
                "version": version, "kind": "service", "id": id, "person": person, "may": may
            });
            let (status, set) = act(&lab, "access_set", rule).await;
            assert_eq!(status, 200, "{set}");
        }
    }
    let ana = named_device_of(&lab, "ana", "Phone").await;
    let bo = named_device_of(&lab, "bo", "Phone").await;
    let read = |(status, body): (u16, String)| -> Value {
        assert_eq!(status, 200, "{body}");
        serde_json::from_str(&body).unwrap()
    };
    let list = "api/v1/games/play";

    // One tile, the desktops left out; looking wakes nothing.
    let games = read(get_as(&lab, list, &ana).await);
    assert_eq!(games["games"].as_array().unwrap().len(), 1, "{games}");
    let tile = &games["games"][0];
    assert_eq!(
        (&tile["id"], &tile["name"]),
        (&json!("acao total"), &json!("Ação Total"))
    );
    assert_eq!(tile["computer"], "attic", "{tile}");
    assert_eq!(tile["text"], "attic is off: it will be woken");
    assert_eq!(
        tile["computers"][0]["text"],
        "tower is being used by somebody else"
    );
    let (_, told) = mcp(
        &lab,
        OPERATOR_TOKEN,
        "tools/call",
        json!({ "name": "gaming_games", "arguments": {} }),
    )
    .await;
    assert!(told.contains("acao total"), "{told}");
    // Who may not wake reads why, and wakes nothing.
    let wants = json!({ "game": "Acao Total" });
    let alone = json!({ "game": "Acao Total", "computer": "attic" });
    let (status, refused) = act_as(&lab, "gaming_play", &bo, alone.clone(), false).await;
    assert_eq!(status, 403, "{refused}");
    let why = refused["message"].as_str().unwrap();
    assert!(
        why.starts_with("attic is off, and you may not wake it"),
        "{why}"
    );
    assert_eq!(*attic.state.lock().unwrap(), "off");

    // She plays: the one asleep is woken, and the page goes on from there.
    let hers = browser_of(&lab, "ana").await;
    let place = "games/play?game=acao%20total";
    let (_, body) = page(&lab, place, &hers).await;
    assert!(
        body.contains("Wake attic and play") && body.contains("Change computer"),
        "{body}"
    );
    let (status, answer) = act_as(&lab, "gaming_play", &ana, wants.clone(), false).await;
    assert_eq!(status, 202, "{answer}");
    let operation = &answer["operation"];
    assert_eq!(operation["result"]["computer"], "attic");
    assert_eq!(operation["result"]["app"], 1);
    let id = operation["id"].as_str().unwrap();
    let path = format!("api/v1/operations/{id}");
    let done = support::eventually("the computer woke", Duration::from_secs(40), || async {
        let now = read(get_as(&lab, &path, &ana).await);
        (now["state"] == "succeeded").then_some(now)
    })
    .await;
    assert_eq!(done["result"]["computer"], "attic", "{done}");

    // It streams: hers to go on and to give back, and nobody else's.
    attic.is("BUSY");
    let (_, body) = page(&lab, place, &hers).await;
    assert!(body.contains("On attic, where you left it"), "{body}");
    assert!(body.contains("/games/computers/attic/play?app=1"), "{body}");
    assert!(body.contains("Give it back"), "{body}");
    // Both are in use for him: nothing is taken, and the sentence says it.
    let (status, refused) = act_as(&lab, "gaming_play", &bo, wants, false).await;
    assert_eq!(status, 409, "{refused}");
    let every = "Every computer that has it is being used by somebody else";
    assert_eq!(refused["message"], every);
    let back = json!({ "computer": "attic", "confirm": true });
    let (status, refused) = act_as(&lab, "gaming_release", &bo, back, false).await;
    assert_eq!(status, 403, "{refused}");
    assert_eq!((tower.closed(), attic.closed()), (0, 0));
    let back = json!({ "computer": "attic" });
    // An operator who did not start it is asked first.
    let (status, asked) = act(&lab, "gaming_release", back.clone()).await;
    assert_eq!(
        (status, &asked["needs"]),
        (400, &json!("confirm")),
        "{asked}"
    );
    let (status, given) = act_as(&lab, "gaming_release", &ana, back, false).await;
    assert_eq!(status, 200, "{given}");
    assert_eq!(given["operation"]["detail"], "attic is free");
    assert_eq!((tower.closed(), attic.closed()), (0, 1));

    // Free, he may play there; and she changes the computer.
    let (status, answer) = act_as(&lab, "gaming_play", &bo, alone, false).await;
    assert_eq!(status, 200, "{answer}");
    tower.is("FREE");
    let changed = json!({ "game": "acao total", "computer": "tower" });
    let (status, answer) = act_as(&lab, "gaming_play", &ana, changed, false).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["operation"]["result"]["computer"], "tower");

    // Sent to a television without a computer: whoever is signed in there
    // decides what can be woken, and what opens is theirs.
    attic.is("BUSY");
    let television = named_device_of(&lab, "bo", "Bedroom").await;
    let sent = "api/v1/games/sent";
    assert_eq!(
        read(get_as(&lab, sent, &television).await)["sent"],
        Value::Null
    );
    let all = read(get_as(&lab, "api/v1/games/televisions", OPERATOR_TOKEN).await);
    let to = all["televisions"][0]["id"].clone();
    let game = json!({ "play": "acao total", "television": to });
    let (status, answer) = act(&lab, "games_send", game.clone()).await;
    assert_eq!(status, 202, "{answer}");
    let waits = read(get_as(&lab, sent, &television).await);
    let what = json!({ "kind": "computer", "id": "attic", "name": "attic", "app": "launcher.exe" });
    assert_eq!(waits["sent"]["what"], what, "what he left running: {waits}");
    attic.is("off");
    tower.is("off");
    let (status, refused) = act(&lab, "games_send", game).await;
    assert_eq!(status, 403, "{refused}");
    let why = refused["message"].as_str().unwrap();
    assert!(why.contains("signed in on Bedroom may not wake"), "{why}");
    assert_eq!(*tower.state.lock().unwrap(), "off");

    let audit = lab.audit().await;
    for (actor, action, target) in [
        ("ana", "gaming.play", "attic"),
        ("ana", "gaming.wake", "attic"),
        ("ana", "gaming.release", "attic"),
    ] {
        assert!(
            audit.iter().any(|event| event.actor == actor
                && event.action == action
                && event.target == target
                && event.outcome == AuditOutcome::Succeeded),
            "{actor} {action} {target}: {audit:?}"
        );
    }
    let audit = format!("{audit:?}").to_lowercase();
    assert!(!audit.contains("total"), "the audit names no game: {audit}");
}
