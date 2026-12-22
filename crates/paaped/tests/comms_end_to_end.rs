//! Communications end to end: the real `paaped` binary with `[comms]` on
//! sends an operator's message to a webhook served by this test, signed,
//! and to the operator's own notification centre; refuses a viewer; and,
//! killed while the webhook holds a delivery open, never sends it again by
//! itself after the restart.

mod support;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::Router;
use paapeos_client::ClientError;
use paapeos_core::api::actions::CallRequest;
use paapeos_core::api::comms::CommsRefusalKind;
use paapeos_core::comms::{DeliveryState, Message, MessageKind, Priority, Recipient};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use support::{toml_string, Lab, LabOptions, TempDir};

const SECRET: &str = "an-hmac-secret-for-the-e2e-test";

/// The webhook's side: what it received, and whether it holds requests
/// open without answering.
#[derive(Default)]
struct Receiver {
    received: Mutex<Vec<(HeaderMap, String)>>,
    hold: AtomicBool,
}

async fn hook(
    State(receiver): State<Arc<Receiver>>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    receiver
        .received
        .lock()
        .unwrap()
        .push((headers, String::from_utf8_lossy(&body).into_owned()));
    if receiver.hold.load(Ordering::SeqCst) {
        std::future::pending::<()>().await;
    }
    StatusCode::NO_CONTENT
}

async fn receiver() -> (Arc<Receiver>, u16) {
    let receiver = Arc::new(Receiver::default());
    let app = Router::new()
        .route("/hook", post(hook))
        .with_state(receiver.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (receiver, port)
}

async fn lab(tag: &str, secrets: &TempDir, hook_port: u16) -> Lab {
    let secret = secrets.path().join("webhook-hmac");
    std::fs::write(&secret, format!("{SECRET}\n")).unwrap();
    let extra = format!(
        r#"
[comms]
enabled = true

[comms.channels.hook]
adapter = "webhook"
url = "http://127.0.0.1:{hook_port}/hook"
secret_file = {secret}
timeout_seconds = 60
allow_private = true
allow_http = true

[comms.channels.inbox]
adapter = "centre"

[[comms.routes]]
kinds = ["alert"]
channels = ["hook", "inbox"]
"#,
        secret = toml_string(&secret.display().to_string()),
    );
    Lab::start_with(
        tag,
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await
}

fn alert(subject: &str) -> Message {
    Message {
        kind: MessageKind::Alert,
        priority: Priority::High,
        recipient: Recipient::User("operator".into()),
        subject: subject.into(),
        text: "node-1 is at 97%".into(),
        html: None,
        dedup_key: None,
    }
}

async fn until<F, Fut>(what: &str, within: Duration, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = Instant::now() + within;
    while !check().await {
        assert!(
            Instant::now() < deadline,
            "{what} did not happen in {within:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_reaches_a_signed_webhook_and_the_centre() {
    let secrets = TempDir::new("comms-secrets");
    let (receiver, port) = receiver().await;
    let lab = lab("comms", &secrets, port).await;

    let refused = lab
        .viewer
        .comms_send(&alert("Disk full"))
        .await
        .unwrap_err();
    assert!(
        matches!(&refused, ClientError::CommsRefused { refusal, .. } if refusal.kind == CommsRefusalKind::Forbidden),
        "{refused}"
    );
    let sent = lab.operator.comms_send(&alert("Disk full")).await.unwrap();
    assert_eq!(sent.deliveries.len(), 2);

    until("the webhook's request", Duration::from_secs(20), || async {
        !receiver.received.lock().unwrap().is_empty()
    })
    .await;
    let (headers, body) = receiver.received.lock().unwrap()[0].clone();
    let timestamp = headers["x-paapeos-timestamp"].to_str().unwrap();
    let expected = format!(
        "v1={}",
        hex(&paapeos_providers::comms::hmac_sha256(
            SECRET.as_bytes(),
            format!("{timestamp}.{body}").as_bytes()
        ))
    );
    assert_eq!(headers["x-paapeos-signature"].to_str().unwrap(), expected);
    assert!(body.contains("Disk full"));

    until("both deliveries", Duration::from_secs(20), || async {
        let outbox = lab
            .viewer
            .comms_outbox(Some("delivered"), None, 10)
            .await
            .unwrap();
        outbox.entries.len() == 2
    })
    .await;
    let notifications = lab.operator.notifications(false).await.unwrap();
    assert_eq!(notifications.notifications.len(), 1, "{}", lab.server_log());
    let channels = lab.viewer.comms_channels().await.unwrap();
    assert!(channels.channels.iter().all(|c| c.stats.delivered == 1));
    assert!(!channels.channels.iter().any(|c| c.target.contains(SECRET)));
    assert!(
        !lab.server_log().contains(SECRET),
        "the secret never reaches the log"
    );
    let audit = lab.audit().await;
    assert!(audit
        .iter()
        .any(|event| event.action == "comms.send" && event.actor == "viewer"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_killed_mid_delivery_never_sends_it_twice() {
    let secrets = TempDir::new("comms-crash-secrets");
    let (receiver, port) = receiver().await;
    receiver.hold.store(true, Ordering::SeqCst);
    let mut lab = lab("comms-crash", &secrets, port).await;
    let sent = lab
        .operator
        .comms_send(&alert("Backup failed"))
        .await
        .unwrap();
    until("the webhook's request", Duration::from_secs(20), || async {
        !receiver.received.lock().unwrap().is_empty()
    })
    .await;
    // The webhook took the request and holds it: the server dies now.
    lab.kill().await;
    receiver.hold.store(false, Ordering::SeqCst);
    lab.restart().await;

    let outbox = lab.viewer.comms_outbox(None, None, 10).await.unwrap();
    let hook = outbox
        .entries
        .iter()
        .find(|entry| entry.delivery.channel == "hook")
        .unwrap();
    assert_eq!(
        hook.delivery.state,
        DeliveryState::Uncertain,
        "{}",
        lab.server_log()
    );
    assert!(sent.deliveries.contains(&hook.delivery.id));
    // Several passes of the worker later, it was still not sent again.
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(receiver.received.lock().unwrap().len(), 1);
    // The outbox screen says it needs a person: to an operator with the
    // subject and a button that asks first, saying it may arrive twice; to
    // a viewer with neither (ADR 18, 32).
    let operated: serde_json::Value = lab
        .operator
        .get_json("api/v1/comms/outbox/ui?state=uncertain")
        .await
        .unwrap();
    let text = operated.to_string();
    assert!(text.contains("Backup failed"), "{text}");
    assert!(
        text.contains("comms_retry") && text.contains("twice"),
        "{text}"
    );
    let viewed: serde_json::Value = lab
        .viewer
        .get_json("api/v1/comms/outbox/ui?state=uncertain")
        .await
        .unwrap();
    let text = viewed.to_string();
    assert!(
        text.contains("needs you") || text.contains("need you"),
        "{text}"
    );
    assert!(
        !text.contains("Backup failed") && !text.contains("comms_retry"),
        "{text}"
    );
    // The operator decides: the copy carries the same delivery header.
    lab.operator.comms_retry(hook.delivery.id).await.unwrap();
    until("the second request", Duration::from_secs(20), || async {
        receiver.received.lock().unwrap().len() == 2
    })
    .await;
    let received = receiver.received.lock().unwrap().clone();
    assert_eq!(
        received[0].0["x-paapeos-delivery"],
        received[1].0["x-paapeos-delivery"]
    );
}

async fn call(lab: &Lab, id: &str, args: serde_json::Value, dry_run: bool) -> Result<(), String> {
    let request = CallRequest {
        arguments: args.as_object().cloned().unwrap(),
        dry_run,
    };
    lab.operator
        .call_action(id, &request, None)
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

async fn channels_of_an_alert(lab: &Lab, subject: &str) -> Vec<String> {
    let sent = lab.operator.comms_send(&alert(subject)).await.unwrap();
    let outbox = lab.operator.comms_outbox(None, None, 100).await.unwrap();
    let mut channels: Vec<String> = outbox
        .entries
        .into_iter()
        .filter(|entry| sent.deliveries.contains(&entry.delivery.id))
        .map(|entry| entry.delivery.channel)
        .collect();
    channels.sort();
    channels
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_route_changed_from_paapeos_applies_at_once_and_after_a_restart() {
    let secrets = TempDir::new("comms-routes-secrets");
    let (_receiver, port) = receiver().await;
    let mut lab = lab("comms-routes", &secrets, port).await;
    let only_inbox = |version: u64| json!({ "index": 1, "kinds": ["alert"], "channels": "inbox", "version": version });

    // A dry run changes nothing, and a channel the file does not have is
    // refused.
    call(&lab, "settings_comms_route_set", only_inbox(0), true)
        .await
        .unwrap();
    let unknown = json!({ "channels": ["pager"], "version": 0 });
    let refused = call(&lab, "settings_comms_route_set", unknown, false)
        .await
        .unwrap_err();
    assert!(refused.contains("pager"), "{refused}");
    assert_eq!(channels_of_an_alert(&lab, "one").await, ["hook", "inbox"]);

    call(&lab, "settings_comms_route_set", only_inbox(0), false)
        .await
        .unwrap();
    assert_eq!(channels_of_an_alert(&lab, "two").await, ["inbox"]);
    lab.restart().await;
    assert_eq!(channels_of_an_alert(&lab, "three").await, ["inbox"]);

    let remove = json!({ "index": 1, "version": 1 });
    call(&lab, "settings_comms_route_remove", remove, false)
        .await
        .unwrap();
    assert!(lab.operator.comms_send(&alert("four")).await.is_err());
    let reset = json!({ "key": "comms.routes", "version": 2 });
    call(&lab, "settings_reset", reset, false).await.unwrap();
    assert_eq!(channels_of_an_alert(&lab, "five").await, ["hook", "inbox"]);
}
