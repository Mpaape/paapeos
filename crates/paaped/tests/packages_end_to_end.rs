//! Packages and images end to end (ADR 91): the real `paaped` binary reads a
//! container registry served by this test in the background, shows what it
//! holds in a section of its own, draws one repository apart from the others,
//! and keeps what it read when the registry goes away.

mod support;

use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use paapeos_core::api::actions::CallRequest;
use paapeos_core::packages::{Packages, RepositoryWays};
use paapeos_core::presentation::ui::{Block, Screen, Target};
use serde_json::{json, Map};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use support::{eventually, Lab, LabOptions};

fn digest(digit: char) -> String {
    format!("sha256:{}", digit.to_string().repeat(64))
}

/// A registry of `lab/<name>`, one tag with a layer every image has and one
/// of its own, of `size` bytes.
fn registry(uri: &Uri, name: &str, size: u64, own: char) -> Response {
    let path = uri.path();
    if path == "/v2/_catalog" {
        return axum::Json(json!({ "repositories": [format!("lab/{name}")] })).into_response();
    }
    if path == format!("/v2/lab/{name}/tags/list") {
        return axum::Json(json!({ "tags": ["1.0"] })).into_response();
    }
    if path == format!("/v2/lab/{name}/manifests/1.0") {
        let blob = |digit, size: u64| json!({ "digest": digest(digit), "size": size });
        return axum::Json(json!({
            "schemaVersion": 2,
            "config": blob('c', 10),
            "layers": [blob('b', 1_000), blob(own, size)],
        }))
        .into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}

async fn serve(name: &'static str, size: u64, own: char, down: Arc<AtomicBool>) -> String {
    let app = Router::new().fallback(move |uri: Uri| {
        let down = down.load(Ordering::SeqCst);
        async move {
            if down {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            registry(&uri, name, size, own)
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    url
}

fn sentence(screen: &Screen) -> &str {
    let found = screen.blocks.iter().find_map(|block| match block {
        Block::Hero { headline, .. } => Some(headline.as_str()),
        _ => None,
    });
    found.expect("an answer")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_registry_holds_is_read_drawn_and_kept() {
    let down = Arc::new(AtomicBool::new(false));
    let home = serve("site", 5_000, '1', down.clone()).await;
    let cloud = serve("reader", 7_000, '2', Arc::default()).await;
    let extra = format!(
        r#"
[[services]]
id = "home"
name = "Home images"
adapter = "oci"
url = "{home}"
[services.options]
public_url = "https://images.example.org"

[[services]]
id = "cloud"
name = "Cloud images"
adapter = "oci"
url = "{cloud}"
"#
    );
    let lab = Lab::start_with(
        "packages",
        LabOptions {
            extra,
            server: "shell = true\n".into(),
            ..LabOptions::default()
        },
    )
    .await;

    // Read by the server itself, with nobody asking.
    let read = eventually("the first reading", Duration::from_secs(30), || async {
        let view: Packages = lab.viewer.packages().await.ok()?;
        let all = view.repositories.iter().all(|one| one.read.is_some());
        all.then_some(view)
    })
    .await;
    assert_eq!(read.repositories.len(), 2);
    assert_eq!(read.repositories[0].address, "https://images.example.org");
    assert!(read.repositories[0].room.bytes() > 6_000);
    let largest: Vec<&str> = read.largest.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(largest, ["lab/reader", "lab/site"]);

    // A section nobody declared leads with it.
    let screen: Screen = lab
        .viewer
        .get("api/v1/sections/packages/apps")
        .await
        .unwrap();
    assert_eq!(sentence(&screen), "in 2 packages and images");

    // The figure of one repository is of that one alone.
    let drawn = |query: &'static str| {
        let url = format!("{}/shell/figure?{query}", lab.url());
        async move {
            let request = reqwest::Client::new().get(url);
            let answer = request
                .bearer_auth(support::OPERATOR_TOKEN)
                .send()
                .await
                .unwrap();
            assert!(answer.status().is_success(), "{query}: {}", answer.status());
            answer.text().await.unwrap()
        }
    };
    let whole = drawn("section=packages").await;
    assert!(whole.contains("site") && whole.contains("reader"));
    for query in ["repository=home", "repository=home&package=image:lab/site"] {
        let one = drawn(query).await;
        assert!(!one.contains("reader"), "{query}: {one}");
    }

    // The lines name the address of the devices, not the one the server asks.
    let ways: RepositoryWays = lab
        .viewer
        .get("api/v1/packages/repositories/home/ways?package=image:lab/site")
        .await
        .unwrap();
    let lines = serde_json::to_string(&ways).unwrap();
    assert!(
        lines.contains("docker pull images.example.org/lab/site:1.0"),
        "{lines}"
    );
    let gone = Target::Packages {
        repository: Some("home".into()),
        package: Some("image:lab/other".into()),
    };
    // A place that is not there answers 404 with a screen that says so.
    assert_eq!(lab.viewer.open(&gone).await.unwrap().status, 404);

    // Asked again while it is away: what was read stays, and it is said.
    down.store(true, Ordering::SeqCst);
    let again = CallRequest {
        arguments: Map::from_iter([("repository".to_string(), json!("home"))]),
        dry_run: false,
    };
    let refused = lab.viewer.call_action("packages_read", &again, None).await;
    assert!(refused.is_err(), "a viewer asks for nothing");
    lab.operator
        .call_action("packages_read", &again, None)
        .await
        .unwrap();
    let kept = lab.viewer.packages().await.unwrap();
    assert!(kept.repositories[0].failure.is_some());
    assert_eq!(kept.repositories[0].read, read.repositories[0].read);
    assert_eq!(kept.repositories[0].room, read.repositories[0].room);
    assert!(kept.repositories[1].failure.is_none());
    let screen = lab.viewer.packages_screen().await.unwrap();
    assert_eq!(sentence(&screen), "Home images does not answer");
}
