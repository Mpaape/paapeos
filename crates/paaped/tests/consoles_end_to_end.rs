//! Consoles through a video converter end to end (ADR 61): the real `paaped`
//! binary and a converter this test plays, which speaks as the firmware's
//! source says. A console is chosen over the API, a setting changed and read
//! back, a change cut half-way put back, a viewer refused, and every attempt
//! audited. A real converter and a console's picture are not here.

mod support;

#[path = "../../paapeos-providers/src/gbs_control/stand_in.rs"]
mod stand_in;

use paapeos_client::{Called, ClientError};
use paapeos_core::api::actions::{CallRequest, ErrorKind, Operation, OperationState};
use paapeos_core::consoles::{ConverterEntry, ConvertersView};
use paapeos_core::model::AuditOutcome;
use paapeos_core::presentation::ui::{Block, Cell};
use serde_json::json;
use stand_in::StandIn;
use support::{Lab, LabOptions};

fn request(arguments: &serde_json::Value) -> CallRequest {
    CallRequest {
        arguments: arguments.as_object().cloned().unwrap(),
        ..CallRequest::default()
    }
}

async fn run(lab: &Lab, action: &str, arguments: serde_json::Value) -> Operation {
    let request = request(&arguments);
    match lab.operator.call_action(action, &request, None).await {
        Ok(Called::Ran(answer)) => answer.operation,
        other => panic!("{action} {arguments}: {other:?}\n{}", lab.server_log()),
    }
}

async fn converter(lab: &Lab) -> ConverterEntry {
    let view: ConvertersView = lab.operator.get("api/v1/games/consoles").await.unwrap();
    assert_eq!(view.converters.len(), 1);
    view.converters.into_iter().next().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_console_is_chosen_a_setting_changed_and_a_cut_change_put_back() {
    let device = StandIn::start().await;
    let extra = format!(
        r#"
[[services]]
id = "converter"
name = "Converter"
adapter = "gbs-control"
url = "http://127.0.0.1:{}"
[services.options]
socket_port = {}
consoles = [
  {{ name = "Console", slot = "A", input = "HDMI 1" }},
  {{ name = "Handheld", slot = "B", input = "HDMI 2" }},
]

[[sections]]
id = "games"
icon = "games"
order = 17
names = {{ en = "Games", es = "Juegos", pt = "Jogos" }}
"#,
        device.port, device.socket
    );
    let lab = Lab::start_with(
        "consoles",
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await;

    let before = converter(&lab).await;
    assert!(before.reachable && before.may_act, "{before:?}");
    assert_eq!(before.state.resolution.as_deref(), Some("1080p"));
    let current = |entry: &ConverterEntry| -> Vec<bool> {
        entry.consoles.iter().map(|one| one.current).collect()
    };
    assert_eq!(current(&before), [true, false]);

    // A viewer sees them and changes nothing.
    let handheld = json!({ "converter": "converter", "console": "console-2" });
    let view: ConvertersView = lab.viewer.get("api/v1/games/consoles").await.unwrap();
    assert!(!view.converters[0].may_act);
    let refused = lab
        .viewer
        .call_action("consoles_select", &request(&handheld), None)
        .await;
    assert!(
        matches!(&refused, Err(ClientError::Action { body, .. }) if body.kind == ErrorKind::Forbidden),
        "{refused:?}"
    );
    assert!(device.asked().is_empty());

    // The section has the button and names the input.
    let screen = lab.operator.games_screen().await.unwrap();
    let offered = screen.blocks.iter().any(|block| {
        matches!(block, Block::Table { rows, .. } if rows.iter().any(|row| {
            matches!(&row[2], Cell::Command { label, .. } if label == "Select")
                && row[3] == Cell::text("then choose HDMI 2 on the television")
        }))
    });
    assert!(offered, "{screen:?}");

    // Exactly its slot is sent, and the answer names the input.
    let done = run(&lab, "consoles_select", handheld.clone()).await;
    assert_eq!(done.state, OperationState::Succeeded, "{done:?}");
    assert_eq!(
        done.detail.as_deref(),
        Some("Handheld is ready: choose HDMI 2 on the television")
    );
    assert_eq!(done.result.unwrap()["console"]["input"], "HDMI 2");
    assert_eq!(device.asked(), ["/slot/set?slot=B", "/uc?3"]);
    assert_eq!(current(&converter(&lab).await), [false, true]);

    // A setting is changed and read back.
    let scanlines = json!({ "converter": "converter", "setting": "scanlines", "value": "on" });
    let done = run(&lab, "consoles_set", scanlines).await;
    assert_eq!(done.state, OperationState::Succeeded, "{done:?}");
    let changed = converter(&lab).await;
    assert!(changed.state.scanlines);
    device.asked();

    // The slot is chosen, then the converter fails: it is put back.
    device.device.lock().unwrap().fails = Some(("/uc?3", 1));
    let console = json!({ "converter": "converter", "console": "console-1" });
    let failed = run(&lab, "consoles_select", console).await;
    assert_eq!(failed.state, OperationState::Failed, "{failed:?}");
    let detail = failed.detail.unwrap();
    assert!(
        detail.contains("HTTP 500") && detail.contains("is as it was before"),
        "{detail}"
    );
    assert_eq!(converter(&lab).await, changed);

    // A redirect is not followed, and nothing changed.
    device.device.lock().unwrap().redirects = true;
    device.asked();
    let restore = json!({ "converter": "converter" });
    let failed = run(&lab, "consoles_restore", restore.clone()).await;
    assert_eq!(failed.state, OperationState::Failed, "{failed:?}");
    assert!(failed.detail.unwrap().contains("redirect"));
    assert_eq!(device.asked(), ["/gbs/restore-filters"]);
    device.device.lock().unwrap().redirects = false;
    let done = run(&lab, "consoles_restore", restore).await;
    assert_eq!(done.state, OperationState::Succeeded, "{done:?}");

    let audit = lab.audit().await;
    let has = |actor: &str, action: &str, target: &str, fits: fn(&AuditOutcome) -> bool| {
        assert!(
            audit
                .iter()
                .any(|event| (actor.is_empty() || event.actor == actor)
                    && event.action == action
                    && event.target == target
                    && fits(&event.outcome)),
            "{action} {target}: {audit:?}"
        );
    };
    let refused = |outcome: &AuditOutcome| matches!(outcome, AuditOutcome::Refused(_));
    let failed = |outcome: &AuditOutcome| matches!(outcome, AuditOutcome::Failed(_));
    let requested = |outcome: &AuditOutcome| *outcome == AuditOutcome::Requested;
    let succeeded = |outcome: &AuditOutcome| *outcome == AuditOutcome::Succeeded;
    has("viewer", "consoles.select", "converter/console-2", refused);
    has("", "consoles.select", "converter/console-2", requested);
    has("", "consoles.select", "converter/console-2", succeeded);
    has("", "consoles.set", "converter/scanlines=on", succeeded);
    has("", "consoles.select", "converter/console-1", failed);
    has("", "consoles.restore", "converter", failed);
}
