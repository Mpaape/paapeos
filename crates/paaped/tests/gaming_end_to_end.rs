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
