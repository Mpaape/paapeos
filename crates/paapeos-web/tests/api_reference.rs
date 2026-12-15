//! `docs/reference/api.md` lists every route of the catalog, with its kind
//! and access rule, so the reference cannot fall behind the server.

use paapeos_web::routes::catalog;

const REFERENCE: &str = include_str!("../../../docs/reference/api.md");

/// The start of a route's row in the reference's route table.
fn row(method: &str, path: &str, kind: &str, access: &str) -> String {
    format!("| `{method}` | `{path}` | {kind} | {access} |")
}

#[test]
fn the_api_reference_lists_every_route_of_the_catalog() {
    let missing: Vec<String> = catalog()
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
        "docs/reference/api.md has no row starting with:\n{}",
        missing.join("\n")
    );
}

#[test]
fn the_api_reference_lists_no_route_the_server_does_not_have() {
    let routes = catalog();
    for line in REFERENCE.lines().filter(|line| line.starts_with("| `")) {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        let (Some(method), Some(path)) = (cells.get(1), cells.get(2)) else {
            continue;
        };
        let (method, path) = (method.trim_matches('`'), path.trim_matches('`'));
        if !["GET", "POST", "PUT", "PATCH", "DELETE"].contains(&method) {
            continue;
        }
        assert!(
            routes
                .iter()
                .any(|route| route.method == method && route.path == path),
            "docs/reference/api.md lists {method} {path}, which is not in the catalog"
        );
    }
}
