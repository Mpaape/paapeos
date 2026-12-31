//! The routes of the reports of failures (ADR 60).

use crate::shell_tests::{call, shell_lab_on, Answer};
use axum::http::StatusCode;
use axum::Router;
use paapeos_app::Service;
use paapeos_core::sections::SectionCatalog;
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::sync::Arc;

const OPERATOR: &str = "Bearer paapeos_operator-token-0123456789abcdef";
const VIEWER: &str = "Bearer paapeos_viewer-token-0123456789abcdef";
const MEMBER: &str = "Bearer paapeos_member-token-0123456789abcdef";

fn lab() -> Router {
    let store = Arc::new(MemoryStore::default());
    shell_lab_on(
        true,
        false,
        SectionCatalog::default(),
        Vec::new(),
        store.clone(),
        |service: Service| service.with_state(store),
    )
}

async fn ask(lab: &Router, method: &str, path: &str, who: &str, body: &str) -> Answer {
    let mut headers = vec![("content-type", "application/json")];
    if !who.is_empty() {
        headers.push(("authorization", who));
    }
    call(lab, method, path, &headers, body).await
}

fn report(place: &str) -> String {
    json!({
        "client": "web",
        "version": "0.14.0",
        "system": "Chrome 131, Linux",
        "place": place,
        "code": "W-SVC-502",
        "at": "2027-01-15T08:00:00.000Z",
        "steps": ["overview", place],
    })
    .to_string()
}

#[tokio::test]
async fn whoever_signed_in_reports_and_only_an_operator_reads_and_solves() {
    let lab = lab();
    for who in [OPERATOR, VIEWER, MEMBER] {
        let answer = ask(&lab, "POST", "/api/v1/reports", who, &report("media")).await;
        assert_eq!(answer.status, StatusCode::CREATED, "{}", answer.body);
        assert_eq!(answer.json()["key"], "W-SVC-502@media");
    }
    let nobody = ask(&lab, "POST", "/api/v1/reports", "", &report("media")).await;
    assert_eq!(nobody.status, StatusCode::UNAUTHORIZED);
    let wrong = ask(&lab, "POST", "/api/v1/reports", MEMBER, &report("A Film")).await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);

    let solve = "/api/v1/reports/W-SVC-502@media/solved";
    for who in [VIEWER, MEMBER, ""] {
        for (method, path) in [("GET", "/api/v1/reports"), ("POST", solve)] {
            let answer = ask(&lab, method, path, who, "").await;
            assert!(
                matches!(
                    answer.status,
                    StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
                ),
                "{method} {path}: {}",
                answer.status
            );
        }
    }
    let listed = ask(&lab, "GET", "/api/v1/reports", OPERATOR, "").await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    let group = &listed.json()["groups"][0];
    assert_eq!(group["count"], 3);
    assert_eq!(group["client"], "web");
    assert_eq!(group["solved"], false);

    let none = "/api/v1/reports/W-SVC-502@games/solved";
    let answer = ask(&lab, "POST", none, OPERATOR, "").await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
    let answer = ask(&lab, "POST", solve, OPERATOR, "").await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let listed = ask(&lab, "GET", "/api/v1/reports", OPERATOR, "").await;
    assert_eq!(listed.json()["groups"][0]["solved"], true);
}

#[tokio::test]
async fn the_settings_screen_lists_them_and_its_button_solves_one() {
    let lab = lab();
    let sent = ask(&lab, "POST", "/api/v1/reports", MEMBER, &report("media")).await;
    assert_eq!(sent.status, StatusCode::CREATED);

    let target = json!({ "kind": "settings", "part": "reports" }).to_string();
    let open = ask(&lab, "POST", "/api/v1/ui/open", OPERATOR, &target).await;
    assert_eq!(open.status, StatusCode::OK, "{}", open.body);
    let screen = open.json();
    let blocks: &Vec<Value> = screen["blocks"].as_array().unwrap();
    let rows: Vec<&Value> = blocks.iter().filter(|one| one["type"] == "cards").collect();
    assert_eq!(rows.len(), 1, "{screen}");
    assert_eq!(rows[0]["style"], "row", "{screen}");
    assert_eq!(rows[0]["cards"].as_array().unwrap().len(), 1, "{screen}");
    // The code, where it happened, how many and when last.
    let row = &rows[0]["cards"][0];
    assert_eq!(row["title"], "W-SVC-502");
    assert_eq!(row["subtitle"], "media \u{b7} Web");
    assert_eq!(row["value"], "1 report");
    assert!(row["since"]["at"].is_string(), "{row}");
    let link = row["action"]["url"].as_str().unwrap();
    assert!(link.contains("/issues/new?title="), "{link}");
    let button = &row["command"];
    assert_eq!(button["command"]["id"], "reports_solve");

    let command = json!({ "command": button["command"] }).to_string();
    let ran = ask(&lab, "POST", "/api/v1/commands", OPERATOR, &command).await;
    assert_eq!(ran.status, StatusCode::OK, "{}", ran.body);
    assert_eq!(ran.json()["outcome"], "done", "{}", ran.body);
    let listed = ask(&lab, "GET", "/api/v1/reports", OPERATOR, "").await;
    assert_eq!(listed.json()["groups"][0]["solved"], true);

    let refused = ask(&lab, "POST", "/api/v1/ui/open", VIEWER, &target).await;
    assert!(!refused.body.contains("W-SVC-502"), "{}", refused.body);
}
