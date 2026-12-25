//! The transport against a hostile app server: every misbehaviour is an
//! error, and the secret never leaves the installed address.

use super::*;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{header, HeaderMap as Headers, StatusCode as Status, Uri};
use axum::response::{IntoResponse, Response as AxumResponse};
use paapeos_core::model::{Principal, Role};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Seen {
    headers: Mutex<Vec<Headers>>,
    hits: AtomicUsize,
}

fn json(body: &str) -> AxumResponse {
    (
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        body.to_string(),
    )
        .into_response()
}

async fn hostile(
    State((seen, other)): State<(Arc<Seen>, String)>,
    uri: Uri,
    headers: Headers,
) -> AxumResponse {
    seen.hits.fetch_add(1, Ordering::SeqCst);
    seen.headers.lock().unwrap().push(headers);
    // Every protocol route ends in the name the test asks for.
    let name = uri
        .path()
        .trim_start_matches("/paapeos/v1/screens")
        .trim_start_matches("/paapeos/v1/actions");
    match name {
        "/ok" => json("{\"blocks\": []}"),
        "/html" => (
            [(header::CONTENT_TYPE, "text/html")],
            "<script>alert(1)</script>",
        )
            .into_response(),
        "/untyped" => "{}".into_response(),
        "/huge" => json(&" ".repeat(ANSWER_MAX_BYTES + 1)),
        "/stream" => {
            let chunks =
                (0..64).map(|_| Ok::<_, std::io::Error>(Bytes::from(vec![b' '; 16 * 1024])));
            let mut response = Body::from_stream(futures::stream::iter(chunks)).into_response();
            response
                .headers_mut()
                .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
            response
        }
        "/slow" => {
            tokio::time::sleep(Duration::from_secs(5)).await;
            json("{}")
        }
        "/same" => (
            Status::FOUND,
            [(header::LOCATION, "/paapeos/v1/screens/ok")],
        )
            .into_response(),
        "/loop" => (
            Status::FOUND,
            [(header::LOCATION, "/paapeos/v1/screens/loop")],
        )
            .into_response(),
        "/elsewhere" => (
            Status::FOUND,
            [(header::LOCATION, format!("{other}/paapeos/v1/screens/ok"))],
        )
            .into_response(),
        "/denied" => Status::UNAUTHORIZED.into_response(),
        "/broken" => Status::INTERNAL_SERVER_ERROR.into_response(),
        "/teapot" => (
            Status::IM_A_TEAPOT,
            [(header::CONTENT_TYPE, "application/json")],
            "{}",
        )
            .into_response(),
        _ => Status::NOT_FOUND.into_response(),
    }
}

async fn serve(other: String) -> (String, Arc<Seen>) {
    let seen = Arc::new(Seen::default());
    let app = axum::Router::new()
        .fallback(hostile)
        .with_state((seen.clone(), other));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    (format!("http://{address}"), seen)
}

fn client() -> HttpAppClient {
    let settings = HttpSettings {
        timeout_seconds: 1,
        ..HttpSettings::default()
    };
    HttpAppClient::new(&settings, "0.10.0").unwrap()
}

fn screen(name: &str) -> AppRequest<'_> {
    AppRequest::Screen {
        screen: name,
        item: None,
    }
}

fn actor() -> Principal {
    Principal {
        name: "owner".into(),
        role: Role::Operator,
    }
}

fn call<'a>(endpoint: &'a str, actor: &'a Principal) -> AppCall<'a> {
    AppCall {
        endpoint,
        secret: Some("paapeos_app_secret"),
        lang: "pt",
        actor: Some(actor),
        person: None,
        request_id: "r-1",
    }
}

#[tokio::test]
async fn sends_the_protocol_headers_and_reads_json() {
    let (endpoint, seen) = serve(String::new()).await;
    let actor = actor();
    let body = client()
        .ask(call(&endpoint, &actor), screen("ok"))
        .await
        .unwrap();
    assert_eq!(body, b"{\"blocks\": []}");
    let headers = seen.headers.lock().unwrap()[0].clone();
    assert_eq!(headers["authorization"], "Bearer paapeos_app_secret");
    assert_eq!(headers["accept-language"], "pt");
    assert_eq!(headers["x-paapeos-version"], "0.10.0");
    assert_eq!(headers["x-paapeos-request"], "r-1");
    assert_eq!(headers["x-paapeos-actor"], "owner");
    assert_eq!(headers["x-paapeos-role"], "operator");
    assert!(headers.get("cookie").is_none());
    assert!(headers.get("x-paapeos-person").is_none());
}

#[tokio::test]
async fn sends_the_persons_key_when_the_call_is_made_for_one() {
    let (endpoint, seen) = serve(String::new()).await;
    let actor = actor();
    let call = AppCall {
        person: Some("0123456789abcdef0123456789abcdef"),
        ..call(&endpoint, &actor)
    };
    client().ask(call, screen("ok")).await.unwrap();
    let headers = seen.headers.lock().unwrap()[0].clone();
    assert_eq!(
        headers["x-paapeos-person"],
        "0123456789abcdef0123456789abcdef"
    );
}

#[tokio::test]
async fn refuses_what_is_not_json_or_too_large() {
    let (endpoint, _) = serve(String::new()).await;
    let actor = actor();
    let client = client();
    for path in [
        "/html", "/untyped", "/huge", "/stream", "/teapot", "/broken",
    ] {
        let error = client
            .ask(
                call(&endpoint, &actor),
                screen(path.trim_start_matches('/')),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(error, ProviderError::Invalid(_)),
            "{path}: {error:?}"
        );
    }
    assert!(matches!(
        client
            .ask(call(&endpoint, &actor), screen("denied"))
            .await
            .unwrap_err(),
        ProviderError::Unauthorized(_)
    ));
    assert!(matches!(
        client
            .ask(call(&endpoint, &actor), screen("missing"))
            .await
            .unwrap_err(),
        ProviderError::NotFound(_)
    ));
}

#[tokio::test]
async fn a_slow_app_times_out() {
    let (endpoint, _) = serve(String::new()).await;
    let actor = actor();
    let started = std::time::Instant::now();
    let error = client()
        .ask(call(&endpoint, &actor), screen("slow"))
        .await
        .unwrap_err();
    assert!(matches!(error, ProviderError::Timeout(_)), "{error:?}");
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[tokio::test]
async fn redirects_stay_on_the_same_origin_and_the_secret_with_them() {
    let (other, elsewhere) = serve(String::new()).await;
    let (endpoint, _) = serve(other).await;
    let actor = actor();
    let client = client();
    let body = client
        .ask(call(&endpoint, &actor), screen("same"))
        .await
        .unwrap();
    assert_eq!(body, b"{\"blocks\": []}");
    let error = client
        .ask(call(&endpoint, &actor), screen("elsewhere"))
        .await
        .unwrap_err();
    assert!(matches!(error, ProviderError::Invalid(_)), "{error:?}");
    assert_eq!(
        elsewhere.hits.load(Ordering::SeqCst),
        0,
        "the other host was never asked"
    );
    let error = client
        .ask(call(&endpoint, &actor), screen("loop"))
        .await
        .unwrap_err();
    assert!(matches!(error, ProviderError::Invalid(_)), "{error:?}");
}

#[tokio::test]
async fn names_and_addresses_cannot_be_bent() {
    let actor = actor();
    let client = client();
    for endpoint in ["file:///etc", "not an address"] {
        let error = client
            .ask(call(endpoint, &actor), screen("ok"))
            .await
            .unwrap_err();
        assert!(matches!(error, ProviderError::Invalid(_)), "{endpoint}");
    }
    // A name is one path segment, whatever it holds.
    let (endpoint, seen) = serve(String::new()).await;
    let _ = client
        .ask(call(&endpoint, &actor), screen("../../admin?x=1#y"))
        .await;
    let asked = seen.headers.lock().unwrap().len();
    assert_eq!(asked, 1);
    let search = AppRequest::Search {
        query: "a b&c",
        limit: 5,
    };
    assert_eq!(route(search).0, "/paapeos/v1/search?q=a%20b%26c&limit=5");
    assert_eq!(route(screen("../x")).0, "/paapeos/v1/screens/..%2Fx");
    let one = AppRequest::Screen {
        screen: "one",
        item: Some("a&b=c"),
    };
    assert_eq!(route(one).0, "/paapeos/v1/screens/one?item=a%26b%3Dc");
}

#[tokio::test]
async fn posts_an_action_and_checks_health_without_reading_it() {
    let (endpoint, seen) = serve(String::new()).await;
    let actor = actor();
    let client = client();
    let action = AppRequest::Action {
        action: "ok",
        body: b"{\"params\": {}}",
    };
    let body = client.ask(call(&endpoint, &actor), action).await.unwrap();
    assert_eq!(body, b"{\"blocks\": []}");
    assert_eq!(
        seen.headers.lock().unwrap()[0]["content-type"],
        "application/json"
    );
    let check = |expect: Vec<u16>| HealthCheck {
        expect_status: expect,
        timeout_seconds: Some(1),
        ..HealthCheck::default()
    };
    assert!(client
        .is_up(&format!("{endpoint}/huge"), &check(vec![]))
        .await
        .unwrap());
    assert!(!client
        .is_up(&format!("{endpoint}/missing"), &check(vec![]))
        .await
        .unwrap());
    assert!(client
        .is_up(&format!("{endpoint}/missing"), &check(vec![404]))
        .await
        .unwrap());
    assert!(!client
        .is_up("http://127.0.0.1:1/", &check(vec![]))
        .await
        .unwrap());
    assert!(client
        .is_up("not an address", &check(vec![]))
        .await
        .is_err());
}

#[test]
fn addresses_no_app_lives_at_are_refused() {
    for refused in [
        "127.0.0.1",
        "0.0.0.0",
        "169.254.169.254",
        "224.0.0.1",
        "::1",
        "fe80::1",
        "::ffff:127.0.0.1",
    ] {
        assert!(refused_address(refused.parse().unwrap()), "{refused}");
    }
    for allowed in ["192.0.2.40", "10.0.0.5", "2001:db8::1"] {
        assert!(!refused_address(allowed.parse().unwrap()), "{allowed}");
    }
}

#[tokio::test]
async fn a_name_that_resolves_to_loopback_is_not_contacted() {
    let (endpoint, seen) = serve(String::new()).await;
    let port = endpoint.rsplit(':').next().unwrap();
    let actor = actor();
    // `localhost` resolves to loopback: the call never reaches the server.
    let named = format!("http://localhost:{port}");
    let error = client()
        .ask(call(&named, &actor), screen("ok"))
        .await
        .unwrap_err();
    assert!(matches!(error, ProviderError::Unreachable(_)), "{error:?}");
    assert!(seen.headers.lock().unwrap().is_empty());
    // The same server, written as an address, is reached.
    assert!(client()
        .ask(call(&endpoint, &actor), screen("ok"))
        .await
        .is_ok());
}

#[test]
fn the_extra_certificate_authorities_of_http_are_read() {
    let settings = HttpSettings {
        extra_ca_files: vec![std::path::PathBuf::from("/nonexistent/paapeos-ca.pem")],
        ..HttpSettings::default()
    };
    let error = HttpAppClient::new(&settings, "0.10.0")
        .err()
        .expect("refused");
    assert!(
        matches!(&error, ProviderError::Invalid(m) if m.contains("paapeos-ca.pem")),
        "{error:?}"
    );
}
