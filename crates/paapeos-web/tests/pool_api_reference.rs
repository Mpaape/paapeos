//! `docs/reference/pool-api.md` lists every route of the machine pool in
//! the catalog, with its kind and access rule, and every example body it
//! marks is a body of the type it names: the reference cannot fall behind
//! the server.

use paapeos_core::api::pool::{
    AgentTiming, BundleAnswer, BundleList, CreateEnrolment, DrainRequest, EnrolmentCreated,
    HeartbeatRequest, HeartbeatResponse, JoinRequest, JoinResponse, LabelsRequest, LogsRequest,
    LogsResponse, ReportRequest, ReportResponse, SessionRequest, SessionResponse, StartRequest,
    StartResponse, WorkRequest, WorkResponse,
};
use paapeos_core::pool::{AttemptRef, TaskRequest};
use paapeos_web::routes::catalog;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

const REFERENCE: &str = include_str!("../../../docs/reference/pool-api.md");

/// Whether a path is one of the pool's API routes.
fn is_pool_route(path: &str) -> bool {
    path.starts_with("/api/v1/pool/")
        || path == "/api/v1/tasks"
        || path.starts_with("/api/v1/tasks/")
}

/// The start of a route's row in the reference's route table.
fn row(method: &str, path: &str, kind: &str, access: &str) -> String {
    format!("| `{method}` | `{path}` | {kind} | {access} |")
}

#[test]
fn the_pool_reference_lists_every_pool_route_of_the_catalog() {
    let routes: Vec<_> = catalog()
        .into_iter()
        .filter(|route| is_pool_route(route.path))
        .collect();
    assert!(
        routes.len() >= 19,
        "the catalog has fewer pool routes than expected"
    );
    let missing: Vec<String> = routes
        .iter()
        .map(|route| {
            row(
                route.method,
                route.path,
                route.kind.slug(),
                route.access.slug(),
            )
        })
        .filter(|row| !REFERENCE.contains(row.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/reference/pool-api.md has no row starting with:\n{}",
        missing.join("\n")
    );
}

#[test]
fn the_pool_reference_lists_no_route_the_server_does_not_have() {
    let routes = catalog();
    let mut listed = 0;
    for line in REFERENCE.lines().filter(|line| line.starts_with("| `")) {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        let (Some(method), Some(path)) = (cells.get(1), cells.get(2)) else {
            continue;
        };
        let (method, path) = (method.trim_matches('`'), path.trim_matches('`'));
        if !["GET", "POST", "PUT", "PATCH", "DELETE"].contains(&method) {
            continue;
        }
        listed += 1;
        assert!(
            is_pool_route(path),
            "docs/reference/pool-api.md lists {method} {path}, which is not a pool route"
        );
        assert!(
            routes
                .iter()
                .any(|route| route.method == method && route.path == path),
            "docs/reference/pool-api.md lists {method} {path}, which is not in the catalog"
        );
    }
    assert!(listed > 0, "the reference's route table was not found");
}

/// Every JSON block of the reference that a `<!-- body: Type -->` line
/// marks, with the type's name.
fn marked_bodies() -> Vec<(String, String)> {
    let mut bodies = Vec::new();
    let mut lines = REFERENCE.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(name) = line
            .trim()
            .strip_prefix("<!-- body: ")
            .and_then(|rest| rest.strip_suffix(" -->"))
        else {
            continue;
        };
        let fence = lines.next().unwrap_or_default().trim();
        assert_eq!(
            fence, "```json",
            "the body marked {name} is not a JSON block"
        );
        let mut body = String::new();
        for line in lines.by_ref() {
            if line.trim() == "```" {
                break;
            }
            body.push_str(line);
            body.push('\n');
        }
        bodies.push((name.to_string(), body));
    }
    bodies
}

/// Whether every field `documented` shows is in `actual`, with the same
/// value: a field the type does not have, or misspelt, is caught, while
/// the defaults the type fills in may be left out of the example.
fn shows_only_real_fields(documented: &Value, actual: &Value, at: &str) -> Result<(), String> {
    match (documented, actual) {
        (Value::Object(documented), Value::Object(actual)) => {
            for (key, value) in documented {
                let Some(other) = actual.get(key) else {
                    return Err(format!("{at}.{key} is not a field of the type"));
                };
                shows_only_real_fields(value, other, &format!("{at}.{key}"))?;
            }
            Ok(())
        }
        (Value::Array(documented), Value::Array(actual)) => {
            if documented.len() != actual.len() {
                return Err(format!("{at} changed length"));
            }
            for (index, (value, other)) in documented.iter().zip(actual).enumerate() {
                shows_only_real_fields(value, other, &format!("{at}[{index}]"))?;
            }
            Ok(())
        }
        // A field the example sets to null that the type leaves out.
        (Value::Null, _) => Ok(()),
        (documented, actual) if documented == actual => Ok(()),
        (documented, actual) => Err(format!("{at} reads {documented} but means {actual}")),
    }
}

fn check<T: DeserializeOwned + Serialize>(name: &str, body: &str) {
    let documented: Value = serde_json::from_str(body)
        .unwrap_or_else(|error| panic!("the {name} example is not JSON: {error}"));
    let typed: T = serde_json::from_value(documented.clone())
        .unwrap_or_else(|error| panic!("the {name} example is not a {name}: {error}"));
    let actual = serde_json::to_value(&typed).expect("serialize");
    if let Err(error) = shows_only_real_fields(&documented, &actual, name) {
        panic!("the {name} example: {error}");
    }
}

#[test]
fn every_marked_example_body_is_of_its_type() {
    let bodies = marked_bodies();
    assert!(
        bodies.len() >= 15,
        "only {} marked bodies found",
        bodies.len()
    );
    for (name, body) in &bodies {
        match name.as_str() {
            "AttemptRef" => check::<AttemptRef>(name, body),
            "AgentTiming" => check::<AgentTiming>(name, body),
            "CreateEnrolment" => check::<CreateEnrolment>(name, body),
            "EnrolmentCreated" => check::<EnrolmentCreated>(name, body),
            "DrainRequest" => check::<DrainRequest>(name, body),
            "LabelsRequest" => check::<LabelsRequest>(name, body),
            "TaskRequest" => check::<TaskRequest>(name, body),
            "JoinRequest" => check::<JoinRequest>(name, body),
            "JoinResponse" => check::<JoinResponse>(name, body),
            "SessionRequest" => check::<SessionRequest>(name, body),
            "SessionResponse" => check::<SessionResponse>(name, body),
            "HeartbeatRequest" => check::<HeartbeatRequest>(name, body),
            "HeartbeatResponse" => check::<HeartbeatResponse>(name, body),
            "WorkRequest" => check::<WorkRequest>(name, body),
            "WorkResponse" => check::<WorkResponse>(name, body),
            "StartRequest" => check::<StartRequest>(name, body),
            "StartResponse" => check::<StartResponse>(name, body),
            "LogsRequest" => check::<LogsRequest>(name, body),
            "LogsResponse" => check::<LogsResponse>(name, body),
            "ReportRequest" => check::<ReportRequest>(name, body),
            "ReportResponse" => check::<ReportResponse>(name, body),
            "BundleAnswer" => check::<BundleAnswer>(name, body),
            "BundleList" => check::<BundleList>(name, body),
            other => panic!("docs/reference/pool-api.md marks a body of an unknown type {other}"),
        }
    }
}

#[test]
fn a_misspelt_or_wrong_field_is_caught() {
    let actual = serde_json::json!({"drain": true, "note": null});
    let misspelt = serde_json::json!({"drain": true, "drian": false});
    assert!(shows_only_real_fields(&misspelt, &actual, "body").is_err());
    let wrong = serde_json::json!({"drain": false});
    assert!(shows_only_real_fields(&wrong, &actual, "body").is_err());
    let partial = serde_json::json!({"drain": true});
    assert!(shows_only_real_fields(&partial, &actual, "body").is_ok());
}
