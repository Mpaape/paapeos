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
    match uri.path() {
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
        "/same" => (Status::FOUND, [(header::LOCATION, "/ok")]).into_response(),
        "/loop" => (Status::FOUND, [(header::LOCATION, "/loop")]).into_response(),
        "/elsewhere" => {
            (Status::FOUND, [(header::LOCATION, format!("{other}/ok"))]).into_response()
        }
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
        request_id: "r-1",
    }
}

#[tokio::test]
async fn sends_the_protocol_headers_and_reads_json() {
    let (endpoint, seen) = serve(String::new()).await;
    let actor = actor();
    let body = client().get(call(&endpoint, &actor), "/ok").await.unwrap();
    assert_eq!(body, b"{\"blocks\": []}");
    let headers = seen.headers.lock().unwrap()[0].clone();
    assert_eq!(headers["authorization"], "Bearer paapeos_app_secret");
    assert_eq!(headers["accept-language"], "pt");
    assert_eq!(headers["x-paapeos-version"], "0.10.0");
    assert_eq!(headers["x-paapeos-request"], "r-1");
    assert_eq!(headers["x-paapeos-actor"], "owner");
    assert_eq!(headers["x-paapeos-role"], "operator");
    assert!(headers.get("cookie").is_none());
}

#[tokio::test]
async fn refuses_what_is_not_json_or_too_large() {
    let (endpoint, _) = serve(String::new()).await;
    let actor = actor();
    let client = client();
    for path in [
        "/html", "/untyped", "/huge", "/stream", "/teapot", "/broken",
    ] {
        let error = client.get(call(&endpoint, &actor), path).await.unwrap_err();
        assert!(
            matches!(error, ProviderError::Invalid(_)),
            "{path}: {error:?}"
        );
    }
    assert!(matches!(
        client
            .get(call(&endpoint, &actor), "/denied")
            .await
            .unwrap_err(),
        ProviderError::Unauthorized(_)
    ));
    assert!(matches!(
        client
            .get(call(&endpoint, &actor), "/missing")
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
        .get(call(&endpoint, &actor), "/slow")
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
    let body = client.get(call(&endpoint, &actor), "/same").await.unwrap();
    assert_eq!(body, b"{\"blocks\": []}");
    let error = client
        .get(call(&endpoint, &actor), "/elsewhere")
        .await
        .unwrap_err();
    assert!(matches!(error, ProviderError::Invalid(_)), "{error:?}");
    assert_eq!(
        elsewhere.hits.load(Ordering::SeqCst),
        0,
        "the other host was never asked"
    );
    let error = client
        .get(call(&endpoint, &actor), "/loop")
        .await
        .unwrap_err();
    assert!(matches!(error, ProviderError::Invalid(_)), "{error:?}");
}

#[tokio::test]
async fn paths_and_addresses_cannot_be_bent() {
    let actor = actor();
    let client = client();
    for (endpoint, path) in [
        ("http://192.0.2.40:8080", "//evil.example.com/x"),
        ("http://192.0.2.40:8080", "no-slash"),
        ("file:///etc", "/passwd"),
        ("not an address", "/x"),
    ] {
        let error = client.get(call(endpoint, &actor), path).await.unwrap_err();
        assert!(
            matches!(error, ProviderError::Invalid(_)),
            "{endpoint}{path}"
        );
    }
}

#[tokio::test]
async fn posts_json_and_checks_a_status_without_reading_it() {
    let (endpoint, seen) = serve(String::new()).await;
    let actor = actor();
    let client = client();
    let body = client
        .post(call(&endpoint, &actor), "/ok", b"{\"params\": {}}".to_vec())
        .await
        .unwrap();
    assert_eq!(body, b"{\"blocks\": []}");
    assert_eq!(
        seen.headers.lock().unwrap()[0]["content-type"],
        "application/json"
    );
    assert_eq!(
        client
            .status(&format!("{endpoint}/huge"), Duration::from_secs(1))
            .await
            .unwrap(),
        200
    );
    assert_eq!(
        client
            .status(&format!("{endpoint}/missing"), Duration::from_secs(1))
            .await
            .unwrap(),
        404
    );
    assert!(client
        .status("http://127.0.0.1:1/", Duration::from_secs(1))
        .await
        .is_err());
}
