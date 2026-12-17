//! The smart home end to end (ADR 26): the real `paaped` binary reads a
//! Home Assistant served by this test through the real adapter, shows it in
//! the declared section `home`, and acts only on what `[home] allow` names:
//! a pattern never reaches a lock, the exact id does with a confirmation,
//! a viewer acts on nothing, and every attempt is audited.

mod support;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use paapeos_core::home::{ActionKind, DeviceKind, HomeActionRequest};
use paapeos_core::model::AuditOutcome;
use paapeos_core::presentation::ui::{Block, Screen};
use paapeos_core::Section;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use support::{toml_string, Lab, LabOptions, TempDir};

const HA_TOKEN: &str = "a-long-lived-access-token-for-the-test";

/// The fake server: the service calls it received.
#[derive(Default)]
struct Ha {
    calls: Mutex<Vec<(String, Value)>>,
}

fn authorized(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        == Some(&format!("Bearer {HA_TOKEN}"))
}

async fn states(headers: HeaderMap) -> impl IntoResponse {
    if !authorized(&headers) {
        return (StatusCode::UNAUTHORIZED, Json(json!({"message": "no"})));
    }
    (
        StatusCode::OK,
        Json(json!([
            {"entity_id": "light.kitchen", "state": "on",
             "attributes": {"friendly_name": "Kitchen light", "brightness": 255}},
            {"entity_id": "lock.front_door", "state": "locked",
             "attributes": {"friendly_name": "Front door"}},
            {"entity_id": "lock.back_door", "state": "jammed",
             "attributes": {"friendly_name": "Back door", "battery_level": 9}},
            {"entity_id": "cover.garage", "state": "closed",
             "attributes": {"friendly_name": "Garage", "device_class": "garage"}}
        ])),
    )
}

async fn template(headers: HeaderMap) -> impl IntoResponse {
    if !authorized(&headers) {
        return (StatusCode::UNAUTHORIZED, String::new());
    }
    // Home Assistant answers a template as plain text.
    (
        StatusCode::OK,
        json!({
            "areas": ["Kitchen", "Entrance"],
            "entities": [
                ["light.kitchen", "Kitchen", "d1"],
                ["lock.front_door", "Entrance", "d2"],
                ["lock.back_door", "Entrance", "d3"],
                ["cover.garage", "", ""]
            ]
        })
        .to_string(),
    )
}

async fn service(
    State(ha): State<Arc<Ha>>,
    headers: HeaderMap,
    Path((domain, service)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if !authorized(&headers) {
        return (StatusCode::UNAUTHORIZED, Json(json!({})));
    }
    ha.calls
        .lock()
        .unwrap()
        .push((format!("{domain}.{service}"), body));
    (StatusCode::OK, Json(json!([])))
}

async fn fake_home_assistant() -> (Arc<Ha>, u16) {
    let ha = Arc::new(Ha::default());
    let app = Router::new()
        .route("/api/states", get(states))
        .route("/api/template", post(template))
        .route("/api/services/{domain}/{service}", post(service))
        .with_state(ha.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (ha, port)
}

fn act(device: &str, action: ActionKind, value: Option<f64>, confirm: bool) -> HomeActionRequest {
    HomeActionRequest {
        device: device.into(),
        action,
        value,
        confirm,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_home_is_read_and_acted_on_only_as_allowed() {
    let secrets = TempDir::new("home-secrets");
    let token = secrets.path().join("ha-token");
    std::fs::write(&token, format!("{HA_TOKEN}\n")).unwrap();
    let (ha, port) = fake_home_assistant().await;
    let extra = format!(
        r#"
[[services]]
id = "house"
adapter = "home-assistant"
url = "http://127.0.0.1:{port}"
token_file = {token}

[home]
allow = ["light.*", "lock.*", "cover.*", "lock.front_door"]

[[sections]]
id = "home"
icon = "home"
order = 15
names = {{ en = "Home", es = "Casa", pt = "Casa" }}
"#,
        token = toml_string(&token.display().to_string()),
    );
    let lab = Lab::start_with(
        "home",
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await;

    // A viewer reads every device, and may do nothing.
    let view = lab.viewer.home().await.unwrap();
    let Section::Ready(state) = &view.home else {
        panic!("the home reads: {view:?}\n{}", lab.server_log());
    };
    assert_eq!(state.areas, ["Kitchen", "Entrance"]);
    assert_eq!(state.devices.len(), 4);
    assert!(state.devices.iter().all(|device| device.actions.is_empty()));
    let back = state
        .devices
        .iter()
        .find(|device| device.id == "lock.back_door")
        .unwrap();
    assert_eq!(back.kind, DeviceKind::Lock);
    assert_eq!(back.battery, Some(9));

    // An operator sees the actions it may ask for: none on a lock or a
    // garage door that only a pattern names.
    let view = lab.operator.home().await.unwrap();
    let Section::Ready(state) = &view.home else {
        panic!("ready");
    };
    let actions = |id: &str| {
        state
            .devices
            .iter()
            .find(|device| device.id == id)
            .unwrap()
            .actions
            .clone()
    };
    assert_eq!(
        actions("light.kitchen"),
        [ActionKind::On, ActionKind::Off, ActionKind::Dim]
    );
    assert!(actions("lock.back_door").is_empty());
    assert!(actions("cover.garage").is_empty());
    assert_eq!(
        actions("lock.front_door"),
        [ActionKind::On, ActionKind::Off]
    );

    // A light dims.
    let done = lab
        .operator
        .home_act(&act("light.kitchen", ActionKind::Dim, Some(40.0), false))
        .await
        .unwrap();
    assert_eq!(done.status, 200, "{done:?}");
    // A viewer is refused, and so is a lock a pattern names.
    let viewer = lab
        .viewer
        .home_act(&act("light.kitchen", ActionKind::Off, None, false))
        .await
        .unwrap();
    assert_eq!(viewer.status, 403);
    for device in ["lock.back_door", "cover.garage"] {
        let refused = lab
            .operator
            .home_act(&act(device, ActionKind::Off, None, true))
            .await
            .unwrap();
        assert_eq!(refused.status, 403, "{device}: {refused:?}");
    }
    // The lock the configuration names asks for a confirmation first.
    let unconfirmed = lab
        .operator
        .home_act(&act("lock.front_door", ActionKind::Off, None, false))
        .await
        .unwrap();
    assert_eq!(unconfirmed.status, 409);
    assert!(unconfirmed.answer.needs_confirmation);
    let confirmed = lab
        .operator
        .home_act(&act("lock.front_door", ActionKind::Off, None, true))
        .await
        .unwrap();
    assert_eq!(confirmed.status, 200, "{confirmed:?}");

    // The server was asked exactly twice.
    let calls = ha.calls.lock().unwrap().clone();
    assert_eq!(
        calls,
        [
            (
                "light.turn_on".to_string(),
                json!({"entity_id": "light.kitchen", "brightness_pct": 40})
            ),
            (
                "lock.unlock".to_string(),
                json!({"entity_id": "lock.front_door"})
            ),
        ]
    );

    // Every attempt is in the audit log.
    let audit = lab.audit().await;
    let home: Vec<_> = audit
        .iter()
        .filter(|event| event.action.starts_with("home."))
        .collect();
    assert_eq!(
        home.iter()
            .filter(|event| event.outcome == AuditOutcome::Succeeded)
            .count(),
        2
    );
    assert_eq!(
        home.iter()
            .filter(|event| matches!(event.outcome, AuditOutcome::Refused(_)))
            .count(),
        4
    );

    // The declared section `home` leads with the home.
    let screen: Screen = lab.viewer.get("api/v1/sections/home/apps").await.unwrap();
    assert!(
        matches!(&screen.blocks[0], Block::Hero { .. }),
        "{screen:?}"
    );
    // A viewer's screen has no button; an operator's has one per device it
    // may act on, and pressing it runs the action, as a page or the shell
    // does (ADR 32).
    let buttons = |screen: &Screen| -> Vec<(String, paapeos_core::presentation::ui::Command)> {
        screen
            .blocks
            .iter()
            .flat_map(|block| match block {
                Block::Table { rows, .. } => rows.clone(),
                _ => Vec::new(),
            })
            .filter_map(|row| match (row.first(), row.last()) {
                (
                    Some(paapeos_core::presentation::ui::Cell::Text { text }),
                    Some(paapeos_core::presentation::ui::Cell::Command { command, .. }),
                ) => Some((text.clone(), command.clone())),
                _ => None,
            })
            .collect()
    };
    let viewed: Screen = lab.viewer.get("api/v1/home/ui").await.unwrap();
    assert!(buttons(&viewed).is_empty());
    let operated: Screen = lab.operator.get("api/v1/home/ui").await.unwrap();
    let pressable = buttons(&operated);
    let (_, light) = pressable
        .iter()
        .find(|(name, _)| name.contains("Kitchen") || name.contains("kitchen"))
        .unwrap_or_else(|| panic!("a button on the kitchen light: {pressable:?}"));
    let (_, lock) = pressable
        .iter()
        .find(|(_, command)| {
            serde_json::to_string(command)
                .unwrap()
                .contains("lock.front_door")
        })
        .unwrap_or_else(|| panic!("a button on the front door: {pressable:?}"));
    let paapeos_core::presentation::ui::Command::Call {
        confirm, arguments, ..
    } = lock
    else {
        panic!("a call: {lock:?}")
    };
    assert!(confirm.is_some(), "what opens the house asks first");
    assert_eq!(arguments["confirm"], json!(true));
    let before = ha.calls.lock().unwrap().len();
    for command in [light, lock] {
        let ran = lab
            .operator
            .run_command(command, &std::collections::BTreeMap::new())
            .await
            .unwrap();
        assert_eq!(ran.status, 200, "{ran:?}");
    }
    assert_eq!(ha.calls.lock().unwrap().len(), before + 2);
    // Pressed by a viewer, the same command is refused and recorded.
    let refused = lab
        .viewer
        .run_command(light, &std::collections::BTreeMap::new())
        .await;
    assert!(
        refused.as_ref().map_or(true, |ran| ran.status >= 400),
        "{refused:?}"
    );
    assert_eq!(ha.calls.lock().unwrap().len(), before + 2);
}
