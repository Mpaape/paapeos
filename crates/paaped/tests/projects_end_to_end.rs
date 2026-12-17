//! Projects end to end (ADR 37): the real `paaped` binary reads a GitHub
//! and a Forgejo served by this test, through the real adapters, from the
//! same answers the adapters' own tests use, and shows them on the first
//! screen, in the declared section `projects` and in one project's place.

mod support;

use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use paapeos_core::presentation::ui::{Block, Cell, Screen, Target};
use paapeos_core::projects::{Checks, Stage};
use paapeos_core::Section;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use support::{toml_string, Lab, LabOptions, TempDir};

const FORGEJO_TOKEN: &str = "0123456789abcdef0123456789abcdef01234567";

macro_rules! fixture {
    ($host:literal, $name:literal) => {
        include_str!(concat!(
            "../../paapeos-providers/tests/fixtures/",
            $host,
            "/",
            $name,
            ".json"
        ))
    };
}

fn json(body: &'static str) -> Response {
    ([("content-type", "application/json")], body).into_response()
}

/// GitHub's answers for the public repository `example/site`. A request
/// with a credential is refused: none is configured, so none may be sent.
async fn github(uri: Uri, headers: HeaderMap) -> Response {
    if headers.contains_key("authorization") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match uri.path().strip_prefix("/repos/example/site") {
        Some("") => json(fixture!("github", "repository")),
        Some("/milestones") => json(fixture!("github", "milestones")),
        Some("/issues") if uri.query().is_some_and(|q| q.contains("state=closed")) => {
            json(fixture!("github", "issues-closed"))
        }
        Some("/issues") => json(fixture!("github", "issues")),
        Some("/pulls") => json(fixture!("github", "pulls")),
        Some("/branches") => json(fixture!("github", "branches")),
        Some("/releases") => json(fixture!("github", "releases")),
        Some(rest) if rest.ends_with("/check-runs") && rest.contains("6dcb09b5") => {
            json(fixture!("github", "check-runs-passed"))
        }
        Some(rest) if rest.ends_with("/check-runs") => {
            json(fixture!("github", "check-runs-failed"))
        }
        Some(rest) if rest.ends_with("/status") => json(fixture!("github", "status-none")),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Forgejo's answers for the private repository `ana/site`.
async fn forgejo(uri: Uri, headers: HeaderMap) -> Response {
    let authorized = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        == Some(&format!("token {FORGEJO_TOKEN}"));
    if !authorized {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match uri.path().strip_prefix("/api/v1/repos/ana/site") {
        Some("") => json(fixture!("forgejo-projects", "repository")),
        Some("/milestones") => json(fixture!("forgejo-projects", "milestones")),
        Some("/issues") if uri.query().is_some_and(|q| q.contains("state=closed")) => (
            [("x-total-count", "1"), ("content-type", "application/json")],
            "[]",
        )
            .into_response(),
        Some("/issues") => json(fixture!("forgejo-projects", "issues")),
        Some("/pulls") => json(fixture!("forgejo-projects", "pulls")),
        Some("/branches") => json(fixture!("forgejo-projects", "branches")),
        Some("/releases") => json(fixture!("forgejo-projects", "releases")),
        Some(rest) if rest.ends_with("/status") => json(fixture!("forgejo-projects", "status")),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn serve(app: Router) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    port
}

fn table<'a>(screen: &'a Screen, title: &str) -> &'a Vec<Vec<Cell>> {
    screen
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Table {
                title: own, rows, ..
            } if own == title => Some(rows),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no table {title}: {screen:?}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn projects_show_what_waits_then_a_line_each_then_one_in_detail() {
    let secrets = TempDir::new("projects-secrets");
    let token = secrets.path().join("forgejo-token");
    std::fs::write(&token, format!("{FORGEJO_TOKEN}\n")).unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let github_port = serve(Router::new().fallback(move |uri: Uri, headers: HeaderMap| {
        count.fetch_add(1, Ordering::SeqCst);
        github(uri, headers)
    }))
    .await;
    let forgejo_port = serve(Router::new().fallback(forgejo)).await;
    let extra = format!(
        r#"
[[services]]
id = "hub"
adapter = "github"
url = "http://127.0.0.1:{github_port}"
[services.options]
repositories = ["example/site"]

[[services]]
id = "git"
adapter = "forgejo"
name = "Git"
url = "http://127.0.0.1:{forgejo_port}"
token_file = {token}
[services.options]
repositories = ["ana/site"]

[[sections]]
id = "projects"
icon = "code"
order = 18
names = {{ en = "Projects", es = "Proyectos", pt = "Projetos" }}
"#,
        token = toml_string(&token.display().to_string()),
    );
    let lab = Lab::start_with(
        "projects",
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await;

    // The typed view: both hosts, judged by the same rules.
    let view = lab.viewer.projects().await.unwrap();
    assert_eq!(view.projects.len(), 2, "{view:?}");
    let Section::Ready(site) = &view.projects[0].project else {
        panic!("github reads: {view:?}\n{}", lab.server_log());
    };
    assert_eq!(view.projects[0].id, "hub/example/site");
    let summary = site.summary();
    assert_eq!(summary.milestone.as_deref(), Some("0.12"));
    assert_eq!(
        (summary.waiting, summary.in_progress, summary.failing),
        (1, 2, 1)
    );
    let Section::Ready(own) = &view.projects[1].project else {
        panic!("forgejo reads: {view:?}\n{}", lab.server_log());
    };
    assert_eq!(view.projects[1].host, "Git");
    assert_eq!(own.pulls[0].checks, Checks::Running);
    assert_eq!(own.at(Stage::InProgress).count(), 1);
    assert_eq!(view.waiting(), 2);

    // The first screen, as the declared section leads with it: a sentence,
    // what waits, one line per project.
    let screen: Screen = lab
        .viewer
        .get("api/v1/sections/projects/apps")
        .await
        .unwrap();
    assert!(
        matches!(&screen.blocks[0], Block::Hero { headline, .. }
            if headline == "2 things are waiting for you"),
        "{screen:?}"
    );
    assert_eq!(table(&screen, "Waiting for you").len(), 2);
    let lines = table(&screen, "Projects");
    assert_eq!(
        lines[0][1],
        Cell::text("0.12: 3 of 6 done, 1 waiting for you, 1 pull request failing its checks")
    );
    assert_eq!(
        lines[1][1],
        Cell::text("Spring: 1 of 3 done, 1 waiting for you")
    );
    let Cell::Open { target, .. } = &lines[1][0] else {
        panic!("a project's line opens it: {:?}", lines[1][0]);
    };
    assert_eq!(
        *target,
        Target::Project {
            project: "git/ana/site".into()
        }
    );
    let same: Screen = lab.viewer.projects_screen().await.unwrap();
    assert_eq!(same.blocks, screen.blocks[..same.blocks.len()]);

    // One project's place: the rest, only here.
    let opened = lab.viewer.open(target).await.unwrap();
    let detail = &opened.screen;
    assert_eq!(detail.title, "ana/site");
    assert_eq!(table(detail, "Roadmap").len(), 1);
    let progress = table(detail, "In progress");
    assert!(
        matches!(&progress[0][2], Cell::Status { label, .. } if label == "running"),
        "{progress:?}"
    );
    assert_eq!(table(detail, "Releases").len(), 1);

    // One project read alone, and one that is not there.
    let entry = lab.viewer.project("hub/example/site").await.unwrap();
    assert!(entry.project.ready().is_some());
    assert!(lab.viewer.project("hub/example/other").await.is_err());
    // A place that is not there answers 404 with a screen that says so.
    let missing = lab
        .viewer
        .open(&Target::Project {
            project: "hub/example/other".into(),
        })
        .await
        .unwrap();
    assert_eq!(missing.status, 404);
    assert!(
        matches!(&missing.screen.blocks[0], Block::Notice { code: Some(code), .. }
            if code == "hub/example/other"),
        "{:?}",
        missing.screen
    );

    // Everything above was one reading of the public host: eleven
    // requests, none of them repeated for the later screens.
    assert_eq!(asked.load(Ordering::SeqCst), 11);
}
