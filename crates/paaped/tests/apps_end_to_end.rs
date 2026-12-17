//! Apps end to end: the real `paaped` binary, configured with a declared
//! section and the apps on, installs an app served by a hostile HTTP
//! server in this test, reads its screens as untrusted data, runs its
//! granted action audited, reads its events into notifications, lets it
//! read back only what it was granted, and keeps all of it over a restart.

mod support;

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use paapeos_client::{Client, ClientConfig, ClientError};
use paapeos_core::api::apps::{ActionRequest, AppRefusalKind, InstallRequest, UpdateRequest};
use paapeos_core::apps::{Grants, LocalId};
use paapeos_core::events::Topic;
use paapeos_core::model::AuditOutcome;
use paapeos_core::presentation::ui::{Block, Cell};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use support::{Lab, LabOptions, VIEWER_TOKEN};

/// What the hostile app saw.
#[derive(Default)]
struct Seen {
    calls: Mutex<Vec<(String, Option<String>)>>,
}

fn json_answer(value: &Value) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        value.to_string(),
    )
        .into_response()
}

const MANIFEST: &str = r#"
manifest_version = 1
[app]
id = "personal-finance"
version = "1.2.0"
name = "Personal finance"
names = { es = "Finanzas personales", pt = "Finanças pessoais" }
section = "finance"
icon = "wallet"
levels = ["shortcut", "health", "screen", "actions", "notifications"]
[entry]
kind = "http"
protocol = "paapeos-app/1"
[permissions]
reads = ["machines"]
notify = true
[health]
path = "/health"
interval_seconds = 15
[[widgets]]
id = "bills"
placement = "section"
title = "Bills"
screen = "bills"
blocks = ["table", "notice"]
[[actions]]
id = "mark_paid"
label = "Mark as paid"
role = "operator"
confirm = "Mark {bill} as paid?"
audit = { verb = "bill.mark_paid", target = "bill {bill}" }
[[actions.params]]
name = "bill"
type = "string"
max_length = 64
[[actions]]
id = "wipe"
label = "Wipe"
role = "operator"
confirm = "Wipe everything?"
audit = { verb = "data.wipe" }
[[events]]
id = "bill_due"
title = "A bill is due"
severity = "warning"
notify = "opt_in"
"#;

async fn hostile(State(seen): State<Arc<Seen>>, uri: Uri, headers: HeaderMap) -> Response {
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    seen.calls.lock().unwrap().push((uri.to_string(), auth));
    match uri.path() {
        "/.well-known/paapeos/manifest" => {
            let manifest: paapeos_core::apps::Manifest = toml::from_str(MANIFEST).unwrap();
            json_answer(&serde_json::to_value(manifest).unwrap())
        }
        "/health" => StatusCode::OK.into_response(),
        "/paapeos/v1/screens/bills" => json_answer(&json!({
            "module": "vault",
            "blocks": [
                {"type": "table", "title": "Due", "note": null,
                 "columns": [{"label": "Bill", "numeric": false}],
                 "rows": [[{"type": "link", "text": "Power", "url": "javascript:alert(document.cookie)"}],
                          [{"type": "command", "label": "Restart", "command": {"action": "restart_workload", "kind": "deployment", "namespace": "kube-system", "name": "coredns"}}]]},
                {"type": "form", "title": "Sign in again", "note": null, "command": {"action": "submit_task"}, "fields": [], "submit": "Go", "error": null},
                {"type": "notice", "title": "", "tone": "good", "text": "Nothing overdue\u{1b}[2J", "detail": null, "code": null}
            ]
        })),
        "/paapeos/v1/actions/mark_paid" => {
            json_answer(&json!({"outcome": "succeeded", "message": "Paid."}))
        }
        // The cursor is honoured: what was read is not sent again.
        "/paapeos/v1/events" if uri.query() == Some("after=c-1") => {
            json_answer(&json!({"events": [], "next": "c-1"}))
        }
        "/paapeos/v1/events" => json_answer(&json!({
            "events": [{"id": "bill_due", "key": "power", "text": "Power is due.", "resolved": false},
                       {"id": "not_declared", "key": "x", "text": "dropped"}],
            "next": "c-1"
        })),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn app_server() -> (String, Arc<Seen>) {
    let seen = Arc::new(Seen::default());
    let router = axum::Router::new()
        .fallback(hostile)
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await });
    (address.to_string(), seen)
}

fn refusal(error: ClientError) -> AppRefusalKind {
    match error {
        ClientError::AppRefused { refusal, .. } => refusal.kind,
        other => panic!("not an app refusal: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_http_app_is_installed_used_and_kept_over_a_restart() {
    let (authority, seen) = app_server().await;
    let extra = format!(
        "[app_platform]\nenabled = true\nallowed_hosts = [\"{authority}\"]\n\n\
         [[sections]]\nid = \"finance\"\nicon = \"wallet\"\norder = 35\n\
         names = {{ en = \"Finance\", es = \"Finanzas\", pt = \"Finanças\" }}\n"
    );
    let mut lab = Lab::start_with(
        "apps",
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await;
    let endpoint = format!("http://{authority}");

    // The declared section is in the catalog, between the built-in ones.
    let sections = lab.viewer.sections().await.unwrap();
    assert!(sections.sections.iter().any(|s| s.id.as_str() == "finance"));

    // A viewer cannot install; an operator installs and grants one action.
    let request = InstallRequest {
        endpoint: Some(endpoint.clone()),
        grants: Grants {
            actions: vec![LocalId::new("mark_paid").unwrap()],
            notify: true,
            ..Grants::default()
        },
        ..InstallRequest::default()
    };
    assert_eq!(
        refusal(lab.viewer.install_app(&request).await.unwrap_err()),
        AppRefusalKind::Forbidden
    );
    let installed = lab.operator.install_app(&request).await.unwrap();
    let secret = installed.secret.clone();
    let manifest_call = seen.calls.lock().unwrap()[0].clone();
    assert_eq!(
        manifest_call,
        ("/.well-known/paapeos/manifest".to_string(), None)
    );

    // The screen is read as untrusted data.
    let screen = lab
        .viewer
        .app_screen("personal-finance", "bills")
        .await
        .unwrap();
    assert_eq!(
        screen.blocks.len(),
        2,
        "the form is not declared and is dropped"
    );
    let Block::Table { rows, .. } = &screen.blocks[0] else {
        panic!("a table: {screen:?}")
    };
    assert_eq!(rows[0][0], Cell::text("Power"));
    assert_eq!(rows[1][0], Cell::Empty);
    let Block::Notice { text, .. } = &screen.blocks[1] else {
        panic!("a notice")
    };
    assert!(!text.contains('\u{1b}'));
    let bills_call = seen
        .calls
        .lock()
        .unwrap()
        .iter()
        .find(|(path, _)| path == "/paapeos/v1/screens/bills")
        .cloned()
        .unwrap();
    assert_eq!(bills_call.1, Some(format!("Bearer {secret}")));

    // The granted action runs, audited; the other is refused, audited.
    let paid = lab
        .operator
        .run_app_action(
            "personal-finance",
            "mark_paid",
            &ActionRequest {
                params: json!({"bill": "power"}).as_object().unwrap().clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(paid.event.outcome, AuditOutcome::Succeeded);
    assert_eq!(paid.message.as_deref(), Some("Paid."));
    let wipe = lab
        .operator
        .run_app_action("personal-finance", "wipe", &ActionRequest::default())
        .await
        .unwrap_err();
    assert_eq!(refusal(wipe), AppRefusalKind::NotGranted);
    assert!(!seen
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|(path, _)| path.contains("wipe")));
    let audit = lab.audit().await;
    let outcomes: Vec<(String, String)> = audit
        .iter()
        .filter(|event| event.action.starts_with("app.personal-finance"))
        .map(|event| (event.action.clone(), event.outcome.slug().to_string()))
        .collect();
    assert!(outcomes.contains(&(
        "app.personal-finance.bill.mark_paid".into(),
        "succeeded".into()
    )));
    assert!(outcomes.contains(&(
        "app.personal-finance.bill.mark_paid".into(),
        "requested".into()
    )));
    assert!(outcomes.contains(&("app.personal-finance.data.wipe".into(), "refused".into())));

    // The app reads back nothing it was not granted, and nothing else with
    // its secret.
    let as_app = Client::new(
        ClientConfig::new(&lab.url())
            .unwrap()
            .with_token(&secret)
            .with_timeout(Duration::from_secs(10)),
    )
    .unwrap();
    let not_granted = as_app
        .get_json("api/v1/apps/self/capabilities/machines")
        .await
        .unwrap_err();
    assert_eq!(refusal(not_granted), AppRefusalKind::NotGranted);
    assert!(matches!(
        as_app.overview().await.unwrap_err(),
        ClientError::Unauthorized(_)
    ));
    let granted = lab
        .operator
        .update_app(
            "personal-finance",
            &UpdateRequest {
                grants: Some(Grants {
                    reads: vec![paapeos_core::service::Capability::Machines],
                    actions: vec![LocalId::new("mark_paid").unwrap()],
                    notify: true,
                }),
                ..UpdateRequest::default()
            },
        )
        .await
        .unwrap();
    assert!(granted
        .grants
        .may_read(paapeos_core::service::Capability::Machines));
    let machines = as_app
        .get_json("api/v1/apps/self/capabilities/machines")
        .await
        .unwrap();
    assert_eq!(machines["machines"]["state"], "not_configured");

    // A person subscribed to the app's topic is notified of its events,
    // which the server reads in its own time.
    lab.viewer
        .subscribe(vec![Topic::App(installed.app.id().clone())])
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(40);
    loop {
        let list = lab.viewer.notifications(true).await.unwrap();
        if list.unread > 0 {
            let first = &list.notifications[0].event;
            assert_eq!(first.kind.slug(), "app_event");
            assert_eq!(list.unread, 1, "the undeclared event was dropped");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no notification:\n{}",
            lab.server_log()
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let detail = lab.viewer.installed_app("personal-finance").await.unwrap();
    assert_eq!(detail.app.events_cursor.as_deref(), Some("c-1"));

    // Everything is kept over a restart.
    lab.restart().await;
    let viewer = Client::new(
        ClientConfig::new(&lab.url())
            .unwrap()
            .with_token(VIEWER_TOKEN)
            .with_timeout(Duration::from_secs(10)),
    )
    .unwrap();
    let apps = viewer.installed_apps().await.unwrap();
    assert_eq!(apps.apps.len(), 1);
    assert_eq!(viewer.notifications(true).await.unwrap().unread, 1);
    let page = viewer.events(0, 100).await.unwrap();
    assert!(page.events.iter().any(|e| e.kind.slug() == "app_installed"));
}

/// An action an operator granted to an app is in the catalog, a tool for
/// agents in paapeOS's own words, and runs through the catalog's one path:
/// every audit event of the run, the app's own included, carries the
/// operation's id.
#[tokio::test]
async fn an_apps_granted_action_runs_through_the_catalog() {
    use paapeos_client::Called;
    use paapeos_core::api::actions::{ActionSource, CallRequest, ErrorKind, OperationState};
    use paapeos_core::Section;
    let (authority, _seen) = app_server().await;
    let extra = format!(
        "[app_platform]\nenabled = true\nallowed_hosts = [\"{authority}\"]\n\n\
         [[sections]]\nid = \"finance\"\nicon = \"wallet\"\norder = 35\n\
         names = {{ en = \"Finance\", es = \"Finanzas\", pt = \"Finanças\" }}\n"
    );
    let lab = Lab::start_with(
        "catalog",
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await;
    let request = InstallRequest {
        endpoint: Some(format!("http://{authority}")),
        grants: Grants {
            actions: vec![LocalId::new("mark_paid").unwrap()],
            ..Grants::default()
        },
        ..InstallRequest::default()
    };
    lab.operator.install_app(&request).await.unwrap();

    let catalog = lab.viewer.actions().await.unwrap();
    let paid = catalog
        .actions
        .iter()
        .find(|spec| spec.id == "app.personal-finance.mark_paid")
        .expect("the granted action is in the catalog");
    assert_eq!(
        paid.source,
        ActionSource::App {
            app: "personal-finance".into()
        }
    );
    assert_eq!(paid.title, "Mark as paid");
    assert!(
        !catalog
            .actions
            .iter()
            .any(|spec| spec.id.ends_with(".wipe")),
        "an action not granted is not offered"
    );
    let tools = lab.operator.tools().await.unwrap();
    let tool = tools
        .iter()
        .find(|tool| tool.name == "app__personal-finance__mark_paid")
        .expect("an MCP tool");
    assert!(tool.is_destructive());
    assert!(!tool.description.contains("Mark as paid"));

    let call = CallRequest {
        arguments: json!({ "bill": "power" }).as_object().unwrap().clone(),
        dry_run: false,
    };
    let Called::Ran(answer) = lab
        .operator
        .call_action("app.personal-finance.mark_paid", &call, Some("pay-power"))
        .await
        .unwrap()
    else {
        panic!("not a run")
    };
    assert_eq!(answer.operation.state, OperationState::Succeeded);
    assert_eq!(answer.operation.detail.as_deref(), Some("Paid."));
    let id = answer.operation.id.0.clone();
    let Section::Ready(events) = lab.operator.audit(50).await.unwrap() else {
        panic!("the audit log")
    };
    let ours: Vec<_> = events
        .iter()
        .filter(|event| event.operation.as_deref() == Some(id.as_str()))
        .collect();
    assert!(
        ours.iter()
            .any(|event| event.outcome == AuditOutcome::Requested)
            && ours
                .iter()
                .any(|event| event.outcome == AuditOutcome::Succeeded),
        "{events:?}"
    );
    let wipe = lab
        .operator
        .call_action("app.personal-finance.wipe", &CallRequest::default(), None)
        .await
        .unwrap_err();
    assert_eq!(wipe.envelope().unwrap().kind, ErrorKind::UnknownAction);
}
