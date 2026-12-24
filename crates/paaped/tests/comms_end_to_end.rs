//! Communications end to end: the real `paaped` binary with `[comms]` on
//! sends an operator's message to a webhook served by this test, signed,
//! and to the operator's own notification centre; refuses a viewer; and,
//! killed while the webhook holds a delivery open, never sends it again by
//! itself after the restart. A service that goes down and a disk that fails
//! are told once they are confirmed, and once each, through restarts.

mod support;

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::Router;
use paapeos_client::ClientError;
use paapeos_core::api::actions::CallRequest;
use paapeos_core::api::comms::CommsRefusalKind;
use paapeos_core::comms::{DeliveryState, Message, MessageKind, Priority, Recipient};
use paapeos_core::events::EventKind;
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
        place: None,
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
        text.contains("needs action") || text.contains("need action"),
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

/// The session cookie of a browser that signed in with `token`.
async fn browser(lab: &Lab, token: &str) -> String {
    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .post(format!("{}/login", lab.url()))
        .form(&[("token", token), ("next", "/")])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 303);
    response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| !value.contains("Max-Age=0"))
        .and_then(|value| value.split(';').next())
        .expect("a session cookie")
        .to_string()
}

/// The page at `path` for the browser holding `cookie`.
async fn page(lab: &Lab, path: &str, cookie: &str) -> (u16, String) {
    let response = reqwest::Client::new()
        .get(format!("{}/{path}", lab.url()))
        .header(reqwest::header::COOKIE, cookie)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.text().await.unwrap())
}

/// The command that the page's own form or button posts: the first one of
/// `action` whose arguments hold `wanted`.
fn command_of(html: &str, action: &str, wanted: (&str, u64)) -> String {
    html.split("name=\"command\" value=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .map(|value| {
            value
                .replace("&quot;", "\"")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&")
        })
        .find(|command| {
            let command: serde_json::Value = serde_json::from_str(command).unwrap();
            command["id"] == action && command["arguments"][wanted.0] == wanted.1
        })
        .unwrap_or_else(|| panic!("no {action} with {wanted:?} on the page: {html}"))
}

/// Posts `command` as the page at hand does, with its token and what was
/// typed into the fields.
async fn press(lab: &Lab, cookie: &str, html: &str, command: &str, fields: &[(&str, &str)]) -> u16 {
    let csrf = html
        .split("name=\"csrf\" value=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("a form");
    let mut form = vec![("csrf", csrf), ("command", command)];
    form.extend_from_slice(fields);
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .post(format!("{}/actions/command", lab.url()))
        .header(reqwest::header::COOKIE, cookie)
        .header(reqwest::header::ORIGIN, lab.url())
        .form(&form)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

/// Sends route 1 to `channel` with the form of its own page.
async fn route_to(lab: &Lab, cookie: &str, channel: &str) {
    let (status, html) = page(lab, "settings/comms/1", cookie).await;
    assert_eq!(status, 200, "{html}");
    let command = command_of(&html, "settings_comms_route_set", ("index", 1));
    let fields = [
        ("kinds", "alert"),
        ("min_priority", "low"),
        ("channels", channel),
        ("digest", "false"),
        ("dry_run", "false"),
    ];
    let status = press(lab, cookie, &html, &command, &fields).await;
    assert_eq!(status, 200, "{}", lab.server_log());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_route_is_changed_from_the_page_and_undone_from_history() {
    let secrets = TempDir::new("comms-screen-secrets");
    let (_receiver, port) = receiver().await;
    let mut lab = lab("comms-screen", &secrets, port).await;
    let config = lab.dir.path().join("config.toml");
    let before = std::fs::read_to_string(&config).unwrap();
    let cookie = browser(&lab, support::OPERATOR_TOKEN).await;

    // A alone, then B alone: each takes the next alert, and only it.
    route_to(&lab, &cookie, "hook").await;
    assert_eq!(channels_of_an_alert(&lab, "one").await, ["hook"]);
    route_to(&lab, &cookie, "inbox").await;
    assert_eq!(channels_of_an_alert(&lab, "two").await, ["inbox"]);
    lab.restart().await;
    assert_eq!(channels_of_an_alert(&lab, "three").await, ["inbox"]);

    // A viewer reads the routes, gets no form or button, and is refused the
    // action itself.
    let viewer = browser(&lab, support::VIEWER_TOKEN).await;
    let (status, seen) = page(&lab, "settings/comms", &viewer).await;
    assert_eq!(status, 200, "{seen}");
    assert!(seen.contains("inbox"), "{seen}");
    assert!(!seen.contains("settings_comms_route"), "{seen}");
    assert!(!seen.contains("comms_test"), "{seen}");
    let refused = lab
        .viewer
        .call_action(
            "settings_comms_route_remove",
            &CallRequest {
                arguments: json!({ "index": 1, "version": 2 })
                    .as_object()
                    .cloned()
                    .unwrap(),
                dry_run: false,
            },
            None,
        )
        .await;
    assert!(refused.is_err(), "{refused:?}");

    // History brings the version with A back.
    let (status, history) = page(&lab, "settings/history", &cookie).await;
    assert_eq!(status, 200, "{history}");
    let restore = command_of(&history, "settings_restore", ("to", 1));
    assert_eq!(press(&lab, &cookie, &history, &restore, &[]).await, 200);
    assert_eq!(channels_of_an_alert(&lab, "four").await, ["hook"]);
    lab.restart().await;
    assert_eq!(channels_of_an_alert(&lab, "five").await, ["hook"]);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), before);
}

/// A house whose services say what the test wants: a site that answers or
/// does not, and a metrics server that reports a disk of the NAS.
#[derive(Default)]
struct House {
    site_down: AtomicBool,
    /// How many times the site was asked how it is: once a sample.
    asked: AtomicUsize,
    metrics_down: AtomicBool,
    /// The metrics server is there, and answers no query.
    queries_fail: AtomicBool,
    disk_failing: AtomicBool,
}

fn status(down: &AtomicBool) -> StatusCode {
    if down.load(Ordering::SeqCst) {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::OK
    }
}

async fn site(State(house): State<Arc<House>>) -> StatusCode {
    let answer = status(&house.site_down);
    house.asked.fetch_add(1, Ordering::SeqCst);
    answer
}

async fn metrics(State(house): State<Arc<House>>) -> StatusCode {
    status(&house.metrics_down)
}

/// An instant query, as Prometheus answers it.
async fn query(
    State(house): State<Arc<House>>,
    Query(asked): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let healthy = match house.disk_failing.load(Ordering::SeqCst) {
        true => "0",
        false => "1",
    };
    let of_disks = asked["query"].contains("smartmon_device_smart_healthy");
    let result = if of_disks {
        json!([{
            "metric": {
                "__name__": "smartmon_device_smart_healthy",
                "instance": "nas",
                "disk": "/dev/sdb",
            },
            "value": [1_766_000_000, healthy],
        }])
    } else {
        json!([])
    };
    let answer = json!({
        "status": "success",
        "data": { "resultType": "vector", "result": result },
    });
    let away = if house.queries_fail.load(Ordering::SeqCst) {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        status(&house.metrics_down)
    };
    (away, axum::Json(answer))
}

impl House {
    async fn served(self: &Arc<House>, router: Router<Arc<House>>) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let router = router.with_state(self.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        port
    }

    /// Waits until `samples` more were taken, each with the house as it is
    /// now, and told of.
    async fn sampled(&self, samples: usize) {
        let wanted = self.asked.load(Ordering::SeqCst) + samples;
        until("a sample", Duration::from_secs(90), || async {
            self.asked.load(Ordering::SeqCst) >= wanted
        })
        .await;
        // The sample is told a moment after its last answer, and the next
        // is ten seconds away.
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

/// What the webhook was sent, as recipient, kind, priority and subject.
fn sent(receiver: &Receiver) -> Vec<[String; 4]> {
    let received = receiver.received.lock().unwrap();
    let mut sent: Vec<[String; 4]> = received
        .iter()
        .map(|(_, body)| {
            let body: serde_json::Value = serde_json::from_str(body).unwrap();
            ["recipient", "kind", "priority", "subject"]
                .map(|key| body[key].as_str().unwrap().to_string())
        })
        .collect();
    sent.sort();
    sent
}

/// The events `client` may read: what changed, and how it is now.
async fn changes(client: &paapeos_client::Client) -> Vec<String> {
    let page = client.events(0, 100).await.unwrap();
    let mut changes: Vec<String> = page
        .events
        .into_iter()
        .filter_map(|event| match event.kind {
            EventKind::HealthChanged { subject, to, .. } => {
                Some(format!("{subject} {}", to.slug()))
            }
            EventKind::AttentionChanged { title, over, .. } => {
                Some(format!("{title} {}", if over { "over" } else { "begun" }))
            }
            _ => None,
        })
        .collect();
    changes.sort();
    changes
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_goes_down_is_told_once_confirmed_and_through_restarts() {
    let house = Arc::new(House::default());
    let site_port = house.served(Router::new().route("/", get(site))).await;
    let metrics_port = house
        .served(
            Router::new()
                .route("/", get(metrics))
                .route("/api/v1/query", get(query)),
        )
        .await;
    let secrets = TempDir::new("comms-attention-secrets");
    let (receiver, hook_port) = receiver().await;
    let secret = secrets.path().join("webhook-hmac");
    std::fs::write(&secret, format!("{SECRET}\n")).unwrap();
    let extra = format!(
        r#"
[[services]]
id = "site"
adapter = "web"
url = "http://127.0.0.1:{site_port}"

[[services]]
id = "metrics"
adapter = "prometheus"
url = "http://127.0.0.1:{metrics_port}"

[access.services.metrics.people]
operator = "operate"

[comms]
enabled = true

[comms.channels.hook]
adapter = "webhook"
url = "http://127.0.0.1:{hook_port}/hook"
secret_file = {secret}
allow_private = true
allow_http = true

[[comms.routes]]
channels = ["hook"]

[[comms.events]]
topics = ["health", "attention"]
kind = "alert"
priority = "urgent"
to = ["operator", "viewer"]
"#,
        secret = toml_string(&secret.display().to_string()),
    );
    let options = LabOptions {
        extra,
        history: true,
        ..LabOptions::default()
    };
    let mut lab = Lab::start_with("comms-attention", options).await;
    // The server speaks Portuguese to who has not chosen.
    lab.kill().await;
    let config = lab.dir.path().join("config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    let text = text.replacen("[server]\n", "[server]\ndefault_lang = \"pt\"\n", 1);
    std::fs::write(&config, text).unwrap();
    lab.restart().await;

    // Everything is well, then the site fails one probe: nobody is told.
    house.sampled(2).await;
    house.site_down.store(true, Ordering::SeqCst);
    house.sampled(1).await;
    house.site_down.store(false, Ordering::SeqCst);
    house.sampled(1).await;
    assert!(changes(&lab.operator).await.is_empty());
    assert!(sent(&receiver).is_empty(), "{}", lab.server_log());

    // It stays down, and a disk starts to fail.
    house.site_down.store(true, Ordering::SeqCst);
    house.disk_failing.store(true, Ordering::SeqCst);
    house.sampled(2).await;
    let begun = ["nas · sdb begun", "site down"];
    assert_eq!(changes(&lab.operator).await, begun);
    // Who may not read the metrics is not told of what they report.
    assert_eq!(changes(&lab.viewer).await, ["site down"]);
    let line = |who: &str, kind: &str, priority: &str, subject: &str| {
        [&format!("user:{who}"), kind, priority, subject].map(str::to_string)
    };
    let mut expected = vec![
        line(
            "operator",
            "alert",
            "urgent",
            "Problema de armazenamento: nas · sdb",
        ),
        line("operator", "alert", "urgent", "site: Fora do ar"),
        line("viewer", "alert", "urgent", "site: Fora do ar"),
    ];
    let delivered = |count: usize| {
        let receiver = receiver.clone();
        async move {
            until("the messages", Duration::from_secs(20), || async {
                sent(&receiver).len() >= count
            })
            .await;
        }
    };
    delivered(3).await;
    assert_eq!(sent(&receiver), expected);

    // The server restarts with both still so, and the metrics answer no
    // query while their health page does: that is told, once and as the
    // source; nothing else is told again, and nothing is over.
    lab.kill().await;
    house.queries_fail.store(true, Ordering::SeqCst);
    lab.restart().await;
    house.sampled(4).await;
    let refusing = ["metrics begun", "nas · sdb begun", "site down"];
    assert_eq!(changes(&lab.operator).await, refusing);
    assert_eq!(changes(&lab.viewer).await, ["site down"]);
    house.queries_fail.store(false, Ordering::SeqCst);
    house.sampled(2).await;
    let answering = [
        "metrics begun",
        "metrics over",
        "nas · sdb begun",
        "site down",
    ];
    assert_eq!(changes(&lab.operator).await, answering);
    expected.extend([
        line(
            "operator",
            "alert",
            "high",
            "Fonte de dados com falha: metrics",
        ),
        line("operator", "notice", "low", "Terminou: metrics"),
    ]);
    expected.sort();
    delivered(5).await;
    assert_eq!(sent(&receiver), expected);

    // Both are well again: one quiet notice each.
    house.site_down.store(false, Ordering::SeqCst);
    house.disk_failing.store(false, Ordering::SeqCst);
    house.sampled(2).await;
    expected.extend([
        line("operator", "notice", "low", "Terminou: nas · sdb"),
        line("operator", "notice", "low", "site: No ar"),
        line("viewer", "notice", "low", "site: No ar"),
    ]);
    expected.sort();
    delivered(8).await;
    assert_eq!(sent(&receiver), expected);

    // Both services go down while the server is off: each is told once when
    // it is back, the metrics' as their health and not as attention too.
    lab.kill().await;
    house.site_down.store(true, Ordering::SeqCst);
    house.metrics_down.store(true, Ordering::SeqCst);
    lab.restart().await;
    house.sampled(3).await;
    expected.extend([
        line("operator", "alert", "urgent", "metrics: Fora do ar"),
        line("operator", "alert", "urgent", "site: Fora do ar"),
        line("viewer", "alert", "urgent", "site: Fora do ar"),
    ]);
    expected.sort();
    delivered(11).await;
    assert_eq!(sent(&receiver), expected, "{}", lab.server_log());
    assert_eq!(
        changes(&lab.operator).await,
        [
            "metrics begun",
            "metrics down",
            "metrics over",
            "nas · sdb begun",
            "nas · sdb over",
            "site down",
            "site down",
            "site up"
        ]
    );
}
