//! Settings end to end (ADR 30): the real `paaped` binary, changed through
//! the action catalog over HTTP. A service added here is served at once and
//! is still there after a restart; a save on an older version is refused;
//! viewers and agents are refused; a credential is never sent to an
//! address it was not given again for; the last operator's way in stays;
//! and a setting that does not fit the file any more never stops the server,
//! which leaves out that one alone and says why.

mod support;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::routing::get;
use axum::{Json, Router};
use paapeos_client::{Client, ClientConfig, ClientError};
use paapeos_core::api::actions::CallRequest;
use paapeos_core::credentials::{ActorKind, NewCredential};
use paapeos_core::model::Role;
use serde_json::{json, Map, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::{toml_string, Lab, LabOptions, TempDir};

const CODE_TOKEN: &str = "a-token-for-the-first-code-host-only";

/// A fake service: the requests it received, with their `Authorization`.
#[derive(Default)]
struct Seen {
    requests: Mutex<Vec<(String, Option<String>)>>,
}

async fn record(
    State(seen): State<Arc<Seen>>,
    uri: Uri,
    headers: HeaderMap,
) -> (StatusCode, Json<Value>) {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    seen.requests
        .lock()
        .unwrap()
        .push((uri.path().to_string(), auth));
    (StatusCode::OK, Json(json!([])))
}

/// Serves `seen` on a free port of the loopback interface.
async fn fake() -> (String, Arc<Seen>) {
    let seen = Arc::new(Seen::default());
    let app = Router::new().fallback(get(record)).with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (address, seen)
}

fn arguments(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

async fn call(client: &Client, id: &str, args: Value) -> Result<Value, ClientError> {
    let request = CallRequest {
        arguments: arguments(args),
        dry_run: false,
    };
    client
        .call_action(id, &request, None)
        .await
        .map(|called| match called {
            paapeos_client::Called::Ran(answer) => serde_json::to_value(answer).unwrap(),
            paapeos_client::Called::DryRun(tried) => serde_json::to_value(tried).unwrap(),
            _ => Value::Null,
        })
}

async fn version(client: &Client) -> u64 {
    client.get_json("api/v1/settings").await.unwrap()["version"]
        .as_u64()
        .unwrap()
}

async fn service_ids(client: &Client) -> Vec<String> {
    let services = client.get_json("api/v1/services").await.unwrap();
    services
        .as_array()
        .or_else(|| services["services"].as_array())
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap().to_string())
        .collect()
}

fn status(error: &ClientError) -> u16 {
    match error {
        ClientError::Forbidden(_) => 403,
        ClientError::NotFound(_) => 404,
        ClientError::Status { status, .. } => *status,
        ClientError::Action { status, .. } => *status,
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn a_service_added_here_is_served_survives_a_restart_and_says_where_it_comes_from() {
    let (wiki, seen) = fake().await;
    let mut lab = Lab::start("settings-service").await;
    let operator = &lab.operator;
    assert!(!service_ids(operator).await.contains(&"wiki".to_string()));
    let v = version(operator).await;
    // Tried first: nothing changes, and the service answers.
    let tried = operator
        .call_action(
            "settings_service_set",
            &CallRequest {
                arguments: arguments(
                    json!({ "id": "wiki", "adapter": "web", "url": wiki, "version": v }),
                ),
                dry_run: true,
            },
            None,
        )
        .await
        .unwrap();
    let paapeos_client::Called::DryRun(tried) = tried else {
        panic!("a dry run answers what it would do");
    };
    let tried = serde_json::to_value(tried).unwrap();
    assert!(tried["reason"].as_str().unwrap().contains("up"), "{tried}");
    assert!(!service_ids(operator).await.contains(&"wiki".to_string()));
    assert!(
        !seen.requests.lock().unwrap().is_empty(),
        "the test asked it"
    );
    // Saved: served at once.
    call(
        operator,
        "settings_service_set",
        json!({ "id": "wiki", "adapter": "web", "url": wiki, "version": v }),
    )
    .await
    .unwrap();
    assert!(service_ids(operator).await.contains(&"wiki".to_string()));
    let settings = operator.get_json("api/v1/settings").await.unwrap();
    assert_eq!(settings["version"], v + 1);
    let value = settings["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["key"] == "services.wiki")
        .unwrap()
        .clone();
    assert_eq!(value["origin"], "here");
    assert!(value["file"].is_null());
    // The audit says who changed what, old and new.
    let audit = lab.audit().await;
    assert!(audit.iter().any(|event| event.action == "settings.change"
        && event.actor == "operator"
        && event.target.starts_with("services.wiki: (not set) -> ")));
    // Still there after a restart.
    lab.restart().await;
    let operator = &lab.operator;
    assert!(service_ids(operator).await.contains(&"wiki".to_string()));
    assert_eq!(version(operator).await, v + 1);
    // The screens show it, a list then a detail.
    let opened = operator
        .open(&paapeos_core::presentation::ui::Target::Settings {
            part: paapeos_core::settings::SettingsPart::Services,
            item: Some("wiki".into()),
        })
        .await
        .unwrap();
    let text = format!("{opened:?}");
    assert!(text.contains(&wiki), "{text}");
    // Back to the file: gone again, live.
    let v = version(operator).await;
    call(
        operator,
        "settings_service_remove",
        json!({ "id": "wiki", "version": v }),
    )
    .await
    .unwrap();
    assert!(!service_ids(operator).await.contains(&"wiki".to_string()));
}

#[tokio::test]
async fn a_save_on_an_older_version_is_refused_and_viewers_and_agents_are_refused() {
    let lab = Lab::start("settings-refusals").await;
    let operator = &lab.operator;
    let v = version(operator).await;
    let lang = |code: &str, version: u64| json!({ "default_lang": code, "version": version });
    let (first, second) = tokio::join!(
        call(operator, "settings_interface_set", lang("pt", v)),
        call(operator, "settings_interface_set", lang("es", v)),
    );
    assert!(first.is_ok() != second.is_ok(), "{first:?} {second:?}");
    let refused = first.err().or(second.err()).unwrap();
    assert_eq!(status(&refused), 409, "{refused:?}");
    assert_eq!(version(operator).await, v + 1);
    // A viewer reads the settings but changes nothing.
    assert!(lab.viewer.get_json("api/v1/settings").await.is_ok());
    let viewer = call(&lab.viewer, "settings_interface_set", lang("en", v + 1))
        .await
        .unwrap_err();
    assert_eq!(status(&viewer), 403, "{viewer:?}");
    // An agent's credential, even an operator's, reads but does not change.
    let issued = operator
        .issue_credential(&NewCredential {
            reads: Vec::new(),
            name: "helper".into(),
            kind: ActorKind::Agent,
            role: Role::Operator,
            expires_in_days: None,
        })
        .await
        .unwrap();
    let agent = Client::new(
        ClientConfig::new(&lab.url())
            .unwrap()
            .with_token(&issued.token)
            .with_timeout(Duration::from_secs(30)),
    )
    .unwrap();
    assert!(agent.get_json("api/v1/settings").await.is_ok());
    let refused = call(&agent, "settings_interface_set", lang("en", v + 1))
        .await
        .unwrap_err();
    assert_eq!(status(&refused), 403, "{refused:?}");
    assert_eq!(version(operator).await, v + 1);
}

#[tokio::test]
async fn a_credential_is_not_sent_to_an_address_it_was_not_given_again_for() {
    let (first, first_seen) = fake().await;
    let (second, second_seen) = fake().await;
    let dir = TempDir::new("settings-token");
    let token_file = dir.path().join("code.token");
    std::fs::write(&token_file, CODE_TOKEN).unwrap();
    let lab = Lab::start_with(
        "settings-credential",
        LabOptions {
            extra: format!(
                "[[services]]\nid = \"code\"\nadapter = \"forgejo\"\nurl = {}\ntoken_file = {}\n",
                toml_string(&first),
                toml_string(&token_file.display().to_string())
            ),
            ..LabOptions::default()
        },
    )
    .await;
    let operator = &lab.operator;
    // The first host gets the token, as the file says.
    operator.get_json("api/v1/ui/code").await.unwrap();
    assert!(first_seen
        .requests
        .lock()
        .unwrap()
        .iter()
        .any(|(_, auth)| auth.as_deref() == Some(&format!("token {CODE_TOKEN}"))));
    // Moving the address without naming the file again is refused.
    let v = version(operator).await;
    let refused = call(
        operator,
        "settings_service_set",
        json!({ "id": "code", "url": second, "version": v }),
    )
    .await
    .unwrap_err();
    assert_eq!(status(&refused), 400, "{refused:?}");
    assert!(format!("{refused:?}").contains("token_file"));
    // Neither is a file the configuration does not allow.
    let refused = call(
        operator,
        "settings_service_set",
        json!({ "id": "code", "url": second, "token_file": "/etc/passwd", "version": v }),
    )
    .await
    .unwrap_err();
    assert_eq!(status(&refused), 400, "{refused:?}");
    // Moved with no credential: the second host gets none.
    call(
        operator,
        "settings_service_set",
        json!({ "id": "code", "url": second, "token_file": "", "version": v }),
    )
    .await
    .unwrap();
    operator.get_json("api/v1/ui/code").await.unwrap();
    let requests = second_seen.requests.lock().unwrap().clone();
    assert!(!requests.is_empty(), "the second host is asked now");
    assert!(
        requests.iter().all(|(_, auth)| auth.is_none()),
        "{requests:?}"
    );
}

#[tokio::test]
async fn the_last_way_an_operator_has_in_is_not_revoked() {
    let mut lab = Lab::start("settings-last-operator").await;
    let issued = lab
        .operator
        .issue_credential(&NewCredential {
            reads: Vec::new(),
            name: "phone".into(),
            kind: ActorKind::Client,
            role: Role::Operator,
            expires_in_days: None,
        })
        .await
        .unwrap();
    let id = issued.credential.id.clone();
    // The file takes away its operator token: the phone is the only way in.
    let config = lab.dir.path().join("config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    let without = text.replacen(
        "name = \"operator\"\nrole = \"operator\"",
        "name = \"operator\"\nrole = \"viewer\"",
        1,
    );
    assert_ne!(text, without);
    std::fs::write(&config, without).unwrap();
    lab.restart().await;
    let phone = Client::new(
        ClientConfig::new(&lab.url())
            .unwrap()
            .with_token(&issued.token)
            .with_timeout(Duration::from_secs(30)),
    )
    .unwrap();
    let refused = call(&phone, "people_revoke_credential", json!({ "id": id }))
        .await
        .unwrap_err();
    assert_eq!(status(&refused), 409, "{refused:?}");
    assert!(phone
        .credentials()
        .await
        .unwrap()
        .iter()
        .any(|c| c.id == id));
}

#[tokio::test]
async fn a_broken_overlay_never_stops_the_server_and_can_be_left_out_or_reset() {
    let (metrics, _seen) = fake().await;
    let other_token = "test-second-viewer-0123456789abcdef";
    let mut lab = Lab::start_with(
        "settings-broken",
        LabOptions {
            extra: format!(
                "[[auth.tokens]]\nname = \"other\"\nrole = \"viewer\"\nsha256 = \"{}\"\n\n[[services]]\nid = \"metrics\"\nadapter = \"web\"\nurl = {}\n",
                paapeos_web::auth::hash_token(other_token),
                toml_string(&metrics)
            ),
            ..LabOptions::default()
        },
    )
    .await;
    let v = version(&lab.operator).await;
    call(
        &lab.operator,
        "settings_service_disable",
        json!({ "id": "metrics", "disabled": true, "version": v }),
    )
    .await
    .unwrap();
    assert!(!service_ids(&lab.operator)
        .await
        .contains(&"metrics".to_string()));
    let v = version(&lab.operator).await;
    call(
        &lab.operator,
        "people_remove",
        json!({ "name": "viewer", "version": v }),
    )
    .await
    .unwrap();
    let v = version(&lab.operator).await;
    call(
        &lab.operator,
        "people_set",
        json!({"name": "other", "role": "member", "version": v}),
    )
    .await
    .unwrap();
    let v = version(&lab.operator).await;
    call(
        &lab.operator,
        "settings_interface_set",
        json!({ "default_lang": "pt", "version": v }),
    )
    .await
    .unwrap();
    // The file drops the service the overlay disables: that change no longer
    // fits, and the server starts without it and with every other.
    let config = lab.dir.path().join("config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    let start = text.find("[[services]]\nid = \"metrics\"").unwrap();
    std::fs::write(&config, &text[..start]).unwrap();
    lab.restart().await;
    assert!(
        lab.viewer.get_json("api/v1/whoami").await.is_err(),
        "a broken overlay cannot restore a removed token"
    );
    let other: Value = reqwest::Client::new()
        .get(format!("{}/api/v1/whoami", lab.url()))
        .bearer_auth(other_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(other["role"], "member", "{other}");
    let settings = lab.operator.get_json("api/v1/settings").await.unwrap();
    assert_eq!(settings["applied"], false, "{settings}");
    assert!(
        settings["ignored"]
            .as_str()
            .unwrap()
            .contains("services.metrics"),
        "{settings}"
    );
    assert_eq!(settings["left_out"][0]["key"], "services.metrics");
    assert!(lab.server_log().contains("does not fit the file"));
    let value = |settings: &Value, key: &str| {
        let values = settings["values"].as_array().unwrap().iter();
        let mut found = values.filter(|value| value["key"] == key);
        found.next().map(|value| value["value"].clone())
    };
    assert_eq!(
        value(&settings, "server.default_lang"),
        Some(json!("\"pt\"")),
        "what fits is in force: {settings}"
    );
    // It keeps nothing else from being changed, and going back to the file's
    // value repairs it.
    let v = version(&lab.operator).await;
    call(
        &lab.operator,
        "people_set",
        json!({ "name": "other", "display": "Other", "version": v }),
    )
    .await
    .unwrap();
    let settings = lab.operator.get_json("api/v1/settings").await.unwrap();
    assert_eq!(settings["left_out"][0]["key"], "services.metrics");
    call(
        &lab.operator,
        "settings_reset",
        json!({ "key": "services.metrics", "version": v + 1 }),
    )
    .await
    .unwrap();
    let settings = lab.operator.get_json("api/v1/settings").await.unwrap();
    assert_eq!(settings["applied"], true, "{settings}");
    // --ignore-settings starts on the file alone, and says so.
    lab.kill().await;
    lab.boot_with(&["--ignore-settings"]).await;
    let settings = lab.operator.get_json("api/v1/settings").await.unwrap();
    assert!(settings["ignored"]
        .as_str()
        .unwrap()
        .contains("--ignore-settings"));
    // `paaped settings reset` forgets the overlay, keeping its history.
    lab.kill().await;
    let reset = std::process::Command::new(env!("CARGO_BIN_EXE_paaped"))
        .arg("--config")
        .arg(&config)
        .args(["settings", "reset"])
        .output()
        .unwrap();
    assert!(reset.status.success(), "{reset:?}");
    lab.boot_with(&[]).await;
    let settings = lab.operator.get_json("api/v1/settings").await.unwrap();
    assert_eq!(settings["applied"], true, "{settings}");
    assert_eq!(settings["changed"], json!([]));
    let history = lab
        .operator
        .get_json("api/v1/settings/history")
        .await
        .unwrap();
    assert_eq!(history["versions"].as_array().unwrap().len(), 7);
}
