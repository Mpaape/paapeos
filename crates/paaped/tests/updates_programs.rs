//! Programs kept for the house's devices, end to end (ADR 59): the real
//! `paaped` binary, and an index with its files served by the test.
//!
//! An operator keeps two programs; a member reads what is offered and
//! downloads a file that is the index's, byte by byte. When the index
//! publishes higher versions, the old ones stay offered until an operator
//! updates one, and then only that one changes.

mod support;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use paapeos_client::{Client, ClientConfig, ClientError};
use paapeos_core::updates::index::{Offer, OfferFile};
use paapeos_core::updates::run::{Run, RunState};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::{eventually, Lab, LabOptions};

const MEMBER_TOKEN: &str = "pe_test_member_0123456789abcdef0123456789abcdef";
const PLATFORMS: [&str; 2] = ["android-arm64", "android-x86_64"];

/// The file of `key` at `version` for `platform`: larger than one piece of
/// a download.
fn content(key: &str, version: &str, platform: &str) -> Vec<u8> {
    format!("{key} {version} {platform}\n")
        .into_bytes()
        .repeat(8000)
}

fn sum(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The version the index lists of every program.
type Published = Arc<Mutex<&'static str>>;

async fn index(State(published): State<Published>) -> Json<Value> {
    let version = *published.lock().unwrap();
    let entry = |key: &str| {
        let files: Vec<Value> = PLATFORMS
            .iter()
            .map(|platform| {
                let bytes = content(key, version, platform);
                json!({
                    "platform": platform,
                    "url": format!("files/{key}/{version}/{platform}.apk"),
                    "size": bytes.len(),
                    "sha256": sum(&bytes),
                })
            })
            .collect();
        json!({"key": key, "kind": "program", "name": key, "version": version,
               "server": {"min": "0.1.0"}, "files": files})
    };
    Json(json!({"format": 1, "id": "house", "name": "The house",
                "entries": [entry("android"), entry("player")]}))
}

async fn file(Path((key, version, name)): Path<(String, String, String)>) -> Response {
    match name.strip_suffix(".apk") {
        Some(platform) => Bytes::from(content(&key, &version, platform)).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn act(lab: &Lab, id: &str, args: Value) -> Result<Value, ClientError> {
    let Value::Object(args) = args else {
        panic!("arguments are an object")
    };
    let args: Map<String, Value> = args;
    let answer = lab.operator.updates_action(id, args).await?;
    Ok(answer.operation.result.unwrap_or(Value::Null))
}

/// `path` as the member's device asks for it.
async fn fetch(lab: &Lab, path: &str) -> reqwest::Response {
    reqwest::Client::new()
        .get(format!("{}{path}", lab.url()))
        .bearer_auth(MEMBER_TOKEN)
        .send()
        .await
        .unwrap()
}

/// Downloads `file`, and checks it as a device does.
async fn downloaded(lab: &Lab, file: &OfferFile) -> Vec<u8> {
    let response = fetch(lab, &file.url).await;
    assert_eq!(response.status().as_u16(), 200);
    let header = |name: &str| {
        let value = response.headers().get(name);
        value.map(|value| value.to_str().unwrap().to_string())
    };
    assert_eq!(header("content-length"), Some(file.size.to_string()));
    assert_eq!(
        header("content-type").as_deref(),
        Some("application/octet-stream")
    );
    assert_eq!(
        header("content-disposition"),
        Some(format!("attachment; filename=\"{}\"", file.name))
    );
    let bytes = response.bytes().await.unwrap().to_vec();
    assert_eq!(
        (bytes.len() as u64, sum(&bytes)),
        (file.size, file.sha256.clone())
    );
    bytes
}

fn versions(offers: &[Offer]) -> Vec<(String, String)> {
    offers
        .iter()
        .map(|offer| (offer.key.clone(), offer.version.to_string()))
        .collect()
}

fn pairs(expected: [(&str, &str); 2]) -> Vec<(String, String)> {
    expected.map(|(key, v)| (key.into(), v.into())).into()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn programs_are_kept_served_and_updated_each_on_its_own() {
    let published: Published = Arc::new(Mutex::new("1.0.0"));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let host = Router::new()
        .route("/index.json", get(index))
        .route("/files/{key}/{version}/{name}", get(file))
        .with_state(published.clone());
    tokio::spawn(async move { axum::serve(listener, host).await.unwrap() });

    let extra = format!(
        r#"
[updates]
enabled = true
apply = true

[[updates.indexes]]
id = "house"
address = "http://127.0.0.1:{port}/index.json"

[[auth.tokens]]
name = "phone"
role = "member"
sha256 = "{}"
"#,
        paapeos_web::auth::hash_token(MEMBER_TOKEN)
    );
    let mut lab = Lab::start_with(
        "updates-programs",
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await;
    let member = |lab: &Lab| {
        let config = ClientConfig::new(&lab.url()).unwrap();
        Client::new(config.with_token(MEMBER_TOKEN)).unwrap()
    };
    let phone = member(&lab);
    assert!(phone.offers().await.unwrap().programs.is_empty());

    // Kept by an operator, and by nobody else.
    act(&lab, "updates_scan", json!({})).await.unwrap();
    let keep = |key: &str| json!({"index": "house", "key": key});
    let Value::Object(asked) = keep("android") else {
        unreachable!()
    };
    assert!(lab
        .viewer
        .updates_action("updates_keep", asked)
        .await
        .is_err());
    for key in ["android", "player"] {
        act(&lab, "updates_keep", keep(key)).await.unwrap();
    }

    // A member's device reads the offer and downloads the index's file.
    let offer = phone.offer("android").await.unwrap();
    assert_eq!(offer.index, "house");
    let platforms: Vec<_> = offer.files.iter().map(|file| &file.platform).collect();
    assert_eq!(platforms, PLATFORMS);
    for file in &offer.files {
        let bytes = downloaded(&lab, file).await;
        assert_eq!(bytes, content("android", "1.0.0", &file.platform));
    }
    for path in [
        "/api/v1/updates/programs/android/files/windows-x86_64",
        "/api/v1/updates/programs/android/files/..%2Fandroid-arm64.apk",
        "/api/v1/updates/programs/..%2Fandroid/files/android-arm64",
        "/api/v1/updates/programs/nothing",
    ] {
        assert_eq!(fetch(&lab, path).await.status().as_u16(), 404, "{path}");
    }
    let nobody = reqwest::get(format!("{}{}", lab.url(), offer.files[0].url));
    assert_eq!(nobody.await.unwrap().status().as_u16(), 401);

    // Higher versions of both: each item shows its own, and what is offered
    // stays until an operator updates one.
    *published.lock().unwrap() = "1.1.0";
    act(&lab, "updates_scan", json!({})).await.unwrap();
    let overview = lab.viewer.updates().await.unwrap();
    let scan = overview.scan.unwrap();
    for key in ["android", "player"] {
        let item = format!("program:programs/house/{key}");
        let status = scan
            .items
            .iter()
            .find(|status| status.installed.item.to_string() == item)
            .unwrap_or_else(|| panic!("no {item}"));
        let candidate = status.candidate.as_ref().expect("a newer version");
        assert_eq!(candidate.version, "1.1.0");
        assert!(candidate
            .target
            .starts_with(&format!("{key}:1.1.0@sha256:")));
    }
    let offers = phone.offers().await.unwrap().programs;
    assert_eq!(
        versions(&offers),
        pairs([("android", "1.0.0"), ("player", "1.0.0")])
    );
    let item = "program:programs/house/android";
    act(&lab, "updates_apply", json!({"item": item}))
        .await
        .unwrap();
    let run: Run = eventually("the run", Duration::from_secs(60), || async {
        let runs = lab.viewer.updates_runs(Some(item), 1).await.ok()?;
        runs.into_iter().next().filter(|run| run.state.ended())
    })
    .await;
    assert_eq!(run.state, RunState::Succeeded, "{run:?}");
    let changed = pairs([("android", "1.1.0"), ("player", "1.0.0")]);
    let offers = phone.offers().await.unwrap().programs;
    assert_eq!(versions(&offers), changed);
    for offer in &offers {
        let bytes = downloaded(&lab, &offer.files[0]).await;
        let version = offer.version.to_string();
        assert_eq!(bytes, content(&offer.key, &version, PLATFORMS[0]));
    }

    // All of it outlives a restart.
    lab.restart().await;
    let phone = member(&lab);
    let offers = phone.offers().await.unwrap().programs;
    assert_eq!(versions(&offers), changed);
    downloaded(&lab, &offers[0].files[1]).await;
    act(&lab, "updates_forget", json!({"key": "player"}))
        .await
        .unwrap();
    assert_eq!(phone.offers().await.unwrap().programs.len(), 1);
}
