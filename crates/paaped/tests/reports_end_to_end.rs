//! Reports of failures end to end (ADR 60): the real `paaped` binary. A
//! member sends one, the operator is told, reads it grouped, sees it in
//! Settings with the address of an issue, and marks it solved; it is kept
//! without what could identify anybody, and survives a restart.

mod support;

use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use support::{Lab, LabOptions, OPERATOR_TOKEN, VIEWER_TOKEN};

const KID_TOKEN: &str = "pe_test_member_kid_0123456789abcdef0123456789abcdef";

async fn call(
    lab: &Lab,
    method: Method,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, String) {
    let mut request = reqwest::Client::new()
        .request(method, format!("{}{path}", lab.url()))
        .bearer_auth(token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let answer = request.send().await.unwrap();
    (answer.status(), answer.text().await.unwrap())
}

async fn read(lab: &Lab, path: &str, token: &str) -> Value {
    let (status, body) = call(lab, Method::GET, path, token, None).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    serde_json::from_str(&body).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_members_report_is_read_and_solved_by_the_operator() {
    let kid = paapeos_web::auth::hash_token(KID_TOKEN);
    let mut lab = Lab::start_with(
        "reports",
        LabOptions {
            extra: format!(
                "[[auth.tokens]]\nname = \"kid\"\nrole = \"member\"\nsha256 = \"{kid}\"\n"
            ),
            ..LabOptions::default()
        },
    )
    .await;

    let table = read(&lab, "/api/v1/failures", OPERATOR_TOKEN).await;
    assert_eq!(table["reports"], true);

    let report = json!({
        "client": "phone",
        "version": table["version"],
        "system": "Android 14",
        "place": "media",
        "code": "P-SVC-502",
        "at": "2027-01-15T08:00:00Z",
        "steps": ["home", "media"],
        "note": "it stopped in \"A Great Film\", token=swordfish on 192.0.2.7",
    });
    let (status, body) = call(
        &lab,
        Method::POST,
        "/api/v1/reports",
        KID_TOKEN,
        Some(report),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let received: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(received["key"], "P-SVC-502@media");

    // Only an operator reads them.
    for token in [KID_TOKEN, VIEWER_TOKEN] {
        let (status, body) = call(&lab, Method::GET, "/api/v1/reports", token, None).await;
        assert!(
            status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN,
            "{status}: {body}"
        );
    }
    let notices = read(&lab, "/api/v1/notifications", OPERATOR_TOKEN).await;
    let notices = notices["notifications"].as_array().unwrap();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].to_string().contains("P-SVC-502"));

    lab.restart().await;
    let listed = read(&lab, "/api/v1/reports", OPERATOR_TOKEN).await;
    let group = &listed["groups"][0];
    assert_eq!(group["key"], "P-SVC-502@media");
    assert_eq!(group["count"], 1);
    assert_eq!(group["solved"], false);
    assert!(group["issue"]
        .as_str()
        .unwrap()
        .contains("/issues/new?title="));
    let kept = listed.to_string();
    for trace in ["Great", "Film", "swordfish", "192.0.2.7"] {
        assert!(!kept.contains(trace), "{trace}: {kept}");
    }

    let (status, page) = call(&lab, Method::GET, "/settings/reports", OPERATOR_TOKEN, None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(page.contains("P-SVC-502") && page.contains("Open an issue"));
    assert!(page.contains("until you press Submit there"), "{page}");

    let solve = "/api/v1/reports/P-SVC-502@media/solved";
    let (status, _) = call(&lab, Method::POST, solve, VIEWER_TOKEN, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = call(&lab, Method::POST, solve, OPERATOR_TOKEN, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed = read(&lab, "/api/v1/reports", OPERATOR_TOKEN).await;
    assert_eq!(listed["groups"][0]["solved"], true);
    let audited: Vec<String> = lab
        .audit()
        .await
        .into_iter()
        .filter(|event| event.action == "reports.solve")
        .map(|event| format!("{} {}", event.actor, event.outcome.slug()))
        .collect();
    assert_eq!(
        audited,
        ["operator succeeded", "operator requested", "viewer refused"]
    );
}
