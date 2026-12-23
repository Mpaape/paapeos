//! The push and webhook channels against local HTTP servers, polite and
//! hostile.

use super::*;
use axum::body::Bytes;
use axum::http::{HeaderMap as AxumHeaders, StatusCode as AxumStatus};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::post;
use axum::Router;
use paapeos_core::comms::{DeliveryId, Message, MessageId, MessageKind, Recipient};
use std::sync::Mutex;

/// What a server received: each request's headers and body.
type Received = Arc<Mutex<Vec<(AxumHeaders, String)>>>;

/// Serves `answer` on 127.0.0.1, recording every request.
async fn server<F>(answer: F) -> (String, Received)
where
    F: Fn() -> Response + Clone + Send + Sync + 'static,
{
    let received: Received = Arc::default();
    let record = received.clone();
    let handler = post(move |headers: AxumHeaders, body: Bytes| {
        let record = record.clone();
        let answer = answer.clone();
        async move {
            record
                .lock()
                .unwrap()
                .push((headers, String::from_utf8_lossy(&body).into_owned()));
            answer()
        }
    });
    let app = Router::new()
        .route("/", handler.clone())
        .route("/{*path}", handler);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{address}"), received)
}

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!(
            "paapeos-http-channel-{}-{name}-{}",
            std::process::id(),
            time::now_unix()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("secret"), "a-long-shared-secret\n").unwrap();
        std::fs::write(dir.join("token"), "tk_push_token\n").unwrap();
        Dir(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn webhook(dir: &Dir, url: &str, extra: &str) -> Result<WebhookChannel, String> {
    let raw = format!(
        "url = \"{url}\"\nsecret_file = {}\ntimeout_seconds = 1\n{extra}",
        toml::Value::String(dir.0.join("secret").to_string_lossy().into_owned())
    );
    WebhookChannel::new(
        "hook",
        toml::from_str(&raw).unwrap(),
        &HttpSettings::default(),
    )
}

fn local(dir: &Dir, url: &str) -> WebhookChannel {
    webhook(dir, url, "allow_private = true\nallow_http = true\n").unwrap()
}

fn envelope(address: &str) -> Envelope {
    Envelope {
        delivery: DeliveryId(11),
        message_id: MessageId(5),
        attempt: 2,
        message: Message {
            kind: MessageKind::Alert,
            priority: Priority::Urgent,
            recipient: Recipient::User("ana".into()),
            subject: "Disk full".into(),
            text: "node-1".into(),
            html: None,
            dedup_key: None,
            place: None,
        },
        address: address.into(),
        source: "monitoring".into(),
        created_at: 0,
    }
}

async fn send(channel: &dyn Channel, address: &str) -> Outcome {
    match channel.prepare(&envelope(address)).await {
        Ok(ready) => ready.commit().await,
        Err(outcome) => outcome,
    }
}

fn reason(outcome: &Outcome) -> (&'static str, Option<Reason>) {
    (outcome.slug(), outcome.reason())
}

#[tokio::test]
async fn a_webhook_is_signed_and_carries_its_delivery() {
    let dir = Dir::new("signed");
    let (base, received) = server(|| AxumStatus::NO_CONTENT.into_response()).await;
    let channel = local(&dir, &format!("{base}/hooks/x?token=abc"));
    let outcome = send(&channel, "user:ana").await;
    assert_eq!(reason(&outcome), ("delivered", None));
    let received = received.lock().unwrap();
    let (headers, body) = &received[0];
    let value = |name: &str| headers.get(name).unwrap().to_str().unwrap().to_string();
    let timestamp: u64 = value("x-paapeos-timestamp").parse().unwrap();
    assert_eq!(
        value("x-paapeos-signature"),
        signature("a-long-shared-secret", timestamp, body)
    );
    assert_eq!(value("x-paapeos-delivery"), "11");
    assert_eq!(value("idempotency-key"), "paapeos-11");
    let json: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(json["subject"], "Disk full");
    assert_eq!(json["priority"], "urgent");
    assert_eq!(json["recipient"], "user:ana");
    assert_eq!(json["attempt"], 2);
    // A forged body does not match the signature.
    assert_ne!(
        value("x-paapeos-signature"),
        signature(
            "a-long-shared-secret",
            timestamp,
            &body.replace("Disk", "Dusk")
        )
    );
    assert!(
        !channel.target().contains("token=abc"),
        "{}",
        channel.target()
    );
}

#[tokio::test]
async fn private_targets_are_refused_unless_allowed() {
    let dir = Dir::new("ssrf");
    for url in [
        "https://127.0.0.1/x",
        "https://169.254.169.254/latest/meta-data",
        "https://[::1]/x",
        "https://10.0.0.5/x",
        "http://hooks.example.com/x",
        "https://user:pw@hooks.example.com/x",
    ] {
        assert!(webhook(&dir, url, "").is_err(), "{url}");
    }
    // A name that resolves to loopback is refused where it connects.
    let (base, received) = server(|| AxumStatus::OK.into_response()).await;
    let port = base.rsplit(':').next().unwrap();
    let channel = webhook(
        &dir,
        &format!("http://localhost:{port}/x"),
        "allow_http = true\n",
    )
    .unwrap();
    let outcome = send(&channel, "user:ana").await;
    assert_eq!(reason(&outcome), ("deferred", Some(Reason::Unreachable)));
    assert!(
        received.lock().unwrap().is_empty(),
        "nothing reached the private address"
    );
}

#[tokio::test]
async fn redirects_are_never_followed() {
    let dir = Dir::new("redirect");
    let (inner, reached) = server(|| AxumStatus::OK.into_response()).await;
    let target = format!("{inner}/internal");
    let (base, _) = server(move || Redirect::temporary(&target).into_response()).await;
    let outcome = send(&local(&dir, &format!("{base}/x")), "user:ana").await;
    assert_eq!(reason(&outcome), ("failed", Some(Reason::Policy)));
    assert!(reached.lock().unwrap().is_empty());
}

#[tokio::test]
async fn statuses_become_typed_outcomes() {
    let dir = Dir::new("statuses");
    for (status, expected) in [
        (500, ("deferred", Some(Reason::Rejected))),
        (408, ("deferred", Some(Reason::Rejected))),
        (401, ("failed", Some(Reason::Auth))),
        (403, ("failed", Some(Reason::Auth))),
        (404, ("failed", Some(Reason::Rejected))),
        (422, ("failed", Some(Reason::Rejected))),
    ] {
        let (base, _) = server(move || AxumStatus::from_u16(status).unwrap().into_response()).await;
        let outcome = send(&local(&dir, &format!("{base}/x")), "user:ana").await;
        assert_eq!(reason(&outcome), expected, "{status}");
    }
    let (base, _) = server(|| {
        (
            AxumStatus::TOO_MANY_REQUESTS,
            [("retry-after", "30")],
            "slow down",
        )
            .into_response()
    })
    .await;
    let outcome = send(&local(&dir, &format!("{base}/x")), "user:ana").await;
    assert!(
        matches!(
            outcome,
            Outcome::Deferred {
                reason: Reason::Throttled,
                retry_after: Some(30),
                ..
            }
        ),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn hostile_targets_cannot_hold_or_flood() {
    let dir = Dir::new("hostile");
    // A huge answer is read only in part.
    let (base, _) = server(|| (AxumStatus::OK, "x".repeat(8 * 1024 * 1024)).into_response()).await;
    let outcome = send(&local(&dir, &format!("{base}/x")), "user:ana").await;
    assert_eq!(reason(&outcome), ("delivered", None));
    // An error page with control characters does not forge a log line.
    let (base, _) = server(|| {
        (
            AxumStatus::BAD_REQUEST,
            "bad\r\n2026-01-01 INFO delivered\x1b[0m",
        )
            .into_response()
    })
    .await;
    let outcome = send(&local(&dir, &format!("{base}/x")), "user:ana").await;
    assert!(
        !outcome.detail().chars().any(char::is_control),
        "{:?}",
        outcome.detail()
    );
    // A target that takes the request and never answers may have taken it.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let _held = tcp;
        tokio::time::sleep(Duration::from_secs(5)).await;
    });
    let started = std::time::Instant::now();
    let outcome = send(&local(&dir, &format!("http://{address}/x")), "user:ana").await;
    assert_eq!(reason(&outcome), ("deferred", Some(Reason::Interrupted)));
    assert!(started.elapsed() < Duration::from_secs(4));
    // Nobody listening: unreachable, nothing went.
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = closed.local_addr().unwrap();
    drop(closed);
    let outcome = send(&local(&dir, &format!("http://{address}/x")), "user:ana").await;
    assert_eq!(reason(&outcome), ("deferred", Some(Reason::Unreachable)));
}

#[tokio::test]
async fn push_posts_json_with_its_token() {
    let dir = Dir::new("push");
    let (base, received) = server(|| (AxumStatus::OK, "{\"id\":\"abc\"}").into_response()).await;
    let raw = format!(
        "url = \"{base}/\"\ntopic = \"lab\"\ntoken_file = {}\nallow_private = true\nallow_http = true\n",
        toml::Value::String(dir.0.join("token").to_string_lossy().into_owned())
    );
    let channel = PushChannel::new(
        "phone",
        toml::from_str(&raw).unwrap(),
        &HttpSettings::default(),
    )
    .unwrap();
    assert_eq!(channel.default_address().as_deref(), Some("lab"));
    assert!(!format!("{channel:?}").contains("tk_push_token"));
    let outcome = send(&channel, "ana-phone").await;
    assert_eq!(reason(&outcome), ("delivered", None));
    let (headers, body) = received.lock().unwrap()[0].clone();
    assert_eq!(
        headers.get("authorization").unwrap(),
        "Bearer tk_push_token"
    );
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["topic"], "ana-phone");
    assert_eq!(json["title"], "Disk full");
    assert_eq!(json["priority"], 5);
    assert_eq!(json["tags"][0], "alert");
    // A topic that is not one is never sent.
    let outcome = send(&channel, "../admin").await;
    assert_eq!(reason(&outcome), ("failed", Some(Reason::Policy)));
}

#[test]
fn hmac_matches_rfc_4231() {
    // Test case 6: a key longer than the block.
    let mac = hmac_sha256(
        &[0xaa; 131],
        b"Test Using Larger Than Block-Size Key - Hash Key First",
    );
    assert_eq!(
        hex(&mac),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
}

#[tokio::test]
async fn a_token_in_the_url_path_is_never_shown() {
    // Many webhook services carry their credential in the path
    // (`/services/<id>/<token>`); the channel's target and what a failed
    // attempt says are read by viewers, so neither may hold it.
    let dir = Dir::new("path-token");
    let channel = local(
        &dir,
        "http://127.0.0.1:1/services/T0/pathsecret123?token=abc",
    );
    assert!(
        !channel.target().contains("pathsecret123"),
        "{}",
        channel.target()
    );
    assert!(
        channel.target().contains("127.0.0.1:1"),
        "{}",
        channel.target()
    );
    let outcome = send(&channel, "user:ana").await;
    assert_eq!(outcome.reason(), Some(Reason::Unreachable), "{outcome:?}");
    assert!(
        !outcome.detail().contains("pathsecret123") && !outcome.detail().contains("token=abc"),
        "{}",
        outcome.detail()
    );
    assert!(!format!("{channel:?}").contains("pathsecret123"));
}
