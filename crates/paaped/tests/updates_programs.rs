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
/// A page about a version, on the host the index is read from.
const PAGE: &str = "http://127.0.0.1/notes";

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
               "page": PAGE, "server": {"min": "0.1.0"}, "files": files})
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

/// Serves the index and its files: the port, and the version it lists.
async fn publish() -> (u16, Published) {
    let published: Published = Arc::new(Mutex::new("1.0.0"));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let host = Router::new()
        .route("/index.json", get(index))
        .route("/files/{key}/{version}/{name}", get(file))
        .with_state(published.clone());
    tokio::spawn(async move { axum::serve(listener, host).await.unwrap() });
    (port, published)
}

/// A server that reads the index at `port`, with a member's token.
async fn lab_of(tag: &str, port: u16) -> Lab {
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
    Lab::start_with(
        tag,
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await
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
    let (port, published) = publish().await;
    let mut lab = lab_of("updates-programs", port).await;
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
    // The page is on the host of a private index: for who may act alone.
    assert_eq!(offer.page, None);
    let listed = phone.offers().await.unwrap().programs;
    assert!(listed.iter().all(|offer| offer.page.is_none()));
    let whole = lab.operator.offer("android").await.unwrap();
    assert_eq!(whole.page.as_deref(), Some(PAGE));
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

const ANDROID: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 \
                       (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
const IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) \
                      AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 \
                      Mobile/15E148 Safari/604.1";
const MAC: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
                   (KHTML, like Gecko) Version/18.1 Safari/605.1.15";

/// `/get` as the holder of `token` reads it with the browser `agent`.
async fn get_page(lab: &Lab, token: &str, agent: &str) -> String {
    page_at(lab, "/get", token, agent).await
}

async fn page_at(lab: &Lab, path: &str, token: &str, agent: &str) -> String {
    let response = reqwest::Client::new()
        .get(format!("{}{path}", lab.url()))
        .bearer_auth(token)
        .header("user-agent", agent)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    response.text().await.unwrap()
}

/// A form of the invitation's page, sent as its browser does.
async fn send_form(lab: &Lab, path: &str, form: &[(&str, &str)]) -> reqwest::Response {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .post(format!("{}{path}", lab.url()))
        .header("origin", lab.url())
        .header("sec-fetch-site", "same-origin")
        .header("user-agent", ANDROID)
        .form(form)
        .send()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn everybody_of_the_house_gets_the_applications_and_an_invited_phone_too() {
    const APP: &str = "/device/enrol/app";
    let (port, _published) = publish().await;
    let lab = lab_of("get-the-applications", port).await;
    let (status, made) = support::house::call(
        &lab,
        reqwest::Method::POST,
        "api/v1/device/invite",
        support::OPERATOR_TOKEN,
        Some(json!({"name": "Pocket", "role": "viewer"})),
    )
    .await;
    assert_eq!(status, 200, "{made}");
    let made: Value = serde_json::from_str(&made).unwrap();
    let ticket = made["url"].as_str().unwrap().split_once('#').unwrap().1;
    let live = [("ticket", ticket), ("platform", "android-arm64")];

    // Nothing is kept yet: a live invitation is told no more than a wrong
    // one, and the page leads to the project's release.
    let nothing = send_form(&lab, APP, &live).await;
    assert_eq!(nothing.status().as_u16(), 410);
    let nothing = nothing.text().await.unwrap();
    let release = format!(
        "paapeos-android-{}-arm64-v8a.apk",
        env!("CARGO_PKG_VERSION")
    );
    let page = get_page(&lab, MEMBER_TOKEN, ANDROID).await;
    assert!(page.contains(&release), "{page}");

    act(&lab, "updates_scan", json!({})).await.unwrap();
    for key in ["android", "player"] {
        let keep = json!({"index": "house", "key": key});
        act(&lab, "updates_keep", keep).await.unwrap();
    }

    // A member's phone reads its own file first, on the page and in the
    // place the shell opens, and downloads it whole.
    let own = "/api/v1/updates/programs/android/files/android-arm64";
    let page = get_page(&lab, MEMBER_TOKEN, ANDROID).await;
    let first = page.find("/api/v1/updates/programs/").unwrap();
    assert!(page[first..].starts_with(own), "{page}");
    assert!(page.contains("/files/android-x86_64"), "and every other");
    let place: Value = reqwest::Client::new()
        .post(format!("{}/api/v1/ui/open", lab.url()))
        .bearer_auth(MEMBER_TOKEN)
        .header("user-agent", ANDROID)
        .json(&json!({"kind": "programs"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(place["blocks"][0]["title"], "For this device");
    assert_eq!(place["blocks"][0]["rows"][0][0]["url"], own);
    let config = ClientConfig::new(&lab.url()).unwrap();
    let phone = Client::new(config.with_token(MEMBER_TOKEN)).unwrap();
    let offer = phone.offer("android").await.unwrap();
    let whole = content("android", "1.0.0", "android-arm64");
    assert_eq!(downloaded(&lab, &offer.files[0]).await, whole);

    // The shell is off here: who can change it reads which setting.
    let operator = get_page(&lab, support::OPERATOR_TOKEN, ANDROID).await;
    assert!(operator.contains("set shell = true in [server]"));
    assert!(!page.contains("shell = true"));

    // An iPhone has no package; a Mac may be an iPad.
    for agent in [IPHONE, MAC] {
        let page = get_page(&lab, MEMBER_TOKEN, agent).await;
        assert!(page.contains("href=\"/get/iphone\""), "{page}");
        // A computer may take the file for a phone.
        assert_eq!(page.contains(&release), agent == MAC, "{page}");
    }
    let iphone = page_at(&lab, "/get/iphone", MEMBER_TOKEN, IPHONE).await;
    assert!(iphone.contains("Add to Home Screen"));
    assert!(!iphone.contains("/files/") && !iphone.contains(".apk"));

    // Who was invited, and is not signed in, downloads the Android file
    // and nothing else, and the invitation still signs the phone in.
    let sent = send_form(&lab, APP, &live).await;
    assert_eq!(sent.status().as_u16(), 200);
    assert_eq!(sent.headers()["content-length"], whole.len().to_string());
    assert!(sent.headers()["content-disposition"]
        .to_str()
        .unwrap()
        .starts_with("attachment;"));
    assert_eq!(sent.bytes().await.unwrap().to_vec(), whole);
    let wrong = "ab".repeat(32);
    let refused = |form: [(&'static str, String); 2]| {
        let lab = &lab;
        async move {
            let form = form.each_ref().map(|(name, value)| (*name, value.as_str()));
            let answer = send_form(lab, APP, &form).await;
            assert_eq!(answer.status().as_u16(), 410, "{form:?}");
            answer.text().await.unwrap()
        }
    };
    for (ticket, platform) in [
        (wrong.as_str(), "android-arm64"),
        (ticket, "windows-x86_64"),
        (ticket, "../android-arm64"),
        (ticket, "android-other"),
    ] {
        let answer = refused([("ticket", ticket.into()), ("platform", platform.into())]).await;
        assert_eq!(answer, nothing, "{platform}: the same page");
    }
    let redeemed = send_form(&lab, "/device/enrol", &[("ticket", ticket)]).await;
    assert_eq!(redeemed.status().as_u16(), 303);
    let spent = refused([
        ("ticket", ticket.into()),
        ("platform", "android-arm64".into()),
    ])
    .await;
    assert_eq!(spent, nothing);
    let cookie = redeemed.headers()["set-cookie"].to_str().unwrap();
    let cookie = cookie.split(';').next().unwrap();
    let (status, page) = support::house::page(&lab, "device/enrol", cookie).await;
    assert_eq!(status, 409);
    assert!(page.contains("href=\"/get\""));

    // The ticket is in no line of the log nor of the audit.
    assert!(!lab.server_log().contains(ticket));
    let audit = serde_json::to_string(&lab.audit().await).unwrap();
    assert!(!audit.contains(ticket));
}

/// The project's releases as somebody else could serve them: an index of
/// this version with an Android client, and nothing that is signed. What
/// was asked for is written down.
async fn unsigned_releases() -> (u16, Arc<Mutex<Vec<String>>>) {
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = asked.clone();
    let host = Router::new().fallback(move |uri: axum::http::Uri| {
        seen.lock().unwrap().push(uri.path().to_string());
        async move {
            let version = env!("CARGO_PKG_VERSION");
            if uri.path() != format!("/v{version}/index.json") {
                return StatusCode::NOT_FOUND.into_response();
            }
            let bytes = content("android", version, "android-arm64");
            Json(json!({
                "format": 1, "id": "paapeos", "name": "paapeOS", "release": format!("v{version}"),
                "entries": [{
                    "key": "android", "kind": "program", "name": "Android", "version": version,
                    "server": {"min": version},
                    "files": [{"platform": "android-arm64", "url": "paapeos.apk",
                               "size": bytes.len(), "sha256": sum(&bytes)}],
                }],
            }))
            .into_response()
        }
    });
    tokio::spawn(async move { axum::serve(listener, host).await.unwrap() });
    (port, asked)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_asks_for_its_own_client_by_default_and_keeps_only_a_signed_one() {
    let start = async |tag: &str, port: u16, updates: &str| {
        let extra = format!("{updates}\n[pool.install]\nreleases = \"http://127.0.0.1:{port}\"\n");
        let options = LabOptions {
            extra,
            ..LabOptions::default()
        };
        Lab::start_with(tag, options).await
    };
    let index = format!("/v{}/index.json", env!("CARGO_PKG_VERSION"));
    let (port, asked) = unsigned_releases().await;
    // Updates are off, and nobody asked: its own version, at once.
    let on = start("keeps-its-client", port, "[updates]\nkeep_clients = true\n").await;
    eventually("why it is not kept", Duration::from_secs(30), || async {
        on.server_log().contains("keep_clients:").then_some(())
    })
    .await;
    assert!(asked.lock().unwrap().contains(&index), "{asked:?}");
    // Not signed: not kept, not offered, and none of its files was asked for.
    assert!(!asked
        .lock()
        .unwrap()
        .iter()
        .any(|path| path.ends_with(".apk")));
    let signed_out = async |lab: &Lab, path: &str| {
        let url = format!("{}{path}", lab.url());
        let asked = reqwest::Client::new()
            .get(url)
            .header("user-agent", ANDROID);
        let answer = asked.send().await.unwrap();
        (answer.status().as_u16(), answer.text().await.unwrap())
    };
    let (status, page) = signed_out(&on, "/get").await;
    assert_eq!(status, 200);
    assert!(page.contains("File from the project"), "{page}");
    assert_eq!(signed_out(&on, "/get/android/android-arm64").await.0, 404);
    drop(on);

    asked.lock().unwrap().clear();
    let off = start("keeps-no-client", port, "[updates]\nkeep_clients = false\n").await;
    assert_eq!(signed_out(&off, "/get").await.0, 200);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(*asked.lock().unwrap(), Vec::<String>::new());
    assert!(!off.server_log().contains("keep_clients:"));
}
