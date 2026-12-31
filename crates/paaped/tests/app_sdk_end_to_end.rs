//! The app SDK end to end (ADR 21): an app written outside this
//! workspace, depending on `paapeos-app-sdk` alone, is built from its own
//! Cargo workspace, run as its own process, checked with `paapeos app
//! validate` and `paapeos app check`, installed into the real `paaped`, and
//! used through it: its screen, a granted action, its search, the button of a
//! row, its form. `paapeos app new` writes a repository whose program passes
//! the checks its own workflow runs, and whose release and index take the app
//! from that directory to a server and to its next version, by the commands
//! of the guides (`support/app_repository.rs`, on Linux). And the example
//! tells one user something that nobody else reads (ADR 87).

#[path = "support/app_repository.rs"]
mod app_repository;
#[path = "support/example_app.rs"]
mod example_app;
mod support;

use clap::Parser;
use example_app::{build, cargo, root, run_bookmarks};
use paapeos_cli::app_dev::{self, Seen};
use paapeos_cli::args::Cli;
use paapeos_cli::commands::execute;
use paapeos_cli::config::{Environment, Settings, UserConfig};
use paapeos_cli::CliError;
use paapeos_core::api::apps::{ActionRequest, InstallRequest};
use paapeos_core::api::commands::CommandAnswer;
use paapeos_core::apps::{Grants, LocalId};
use paapeos_core::events::{EventKind, Topic};
use paapeos_core::model::{AuditOutcome, Role};
use paapeos_core::presentation::ui::{Block, Cell, ChartStyle, Command as Press, Screen, Target};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};
use support::port::Port;
use support::{eventually, Lab, LabOptions, TempDir};

/// The title of the screen's table and its buttons.
fn buttons_of(screen: &Screen) -> (&str, Vec<(String, Press)>) {
    let Block::Table { title, rows, .. } = &screen.blocks[0] else {
        panic!("a table: {screen:?}")
    };
    let buttons = rows
        .iter()
        .flatten()
        .filter_map(|cell| match cell {
            Cell::Command { label, command } => Some((label.clone(), command.clone())),
            _ => None,
        })
        .collect();
    (title, buttons)
}

/// Runs `paapeos ...` as an operator of `lab`.
async fn cli(lab: &Lab, home: &Path, args: &[&str]) -> Result<String, CliError> {
    cli_as(support::OPERATOR_TOKEN, lab, home, args).await
}

/// Runs `paapeos ...` with `token`.
async fn cli_as(token: &str, lab: &Lab, home: &Path, args: &[&str]) -> Result<String, CliError> {
    let url = lab.url();
    let own = ["paapeos", "--url", &url, "--token", token];
    let cli = Cli::try_parse_from(own.iter().chain(args)).expect("arguments parse");
    let config = home.join("cli.toml");
    let file = UserConfig::load(&config).unwrap();
    let settings = Settings::combine(&cli.global, file, config, &Environment::default());
    let mut out = Vec::new();
    execute(&cli, &settings, &mut out).await?;
    Ok(String::from_utf8(out).unwrap())
}

/// The program `paapeos app new` wrote, `notes`, installed with everything
/// it asks for: nothing without a yes, and with it exactly what was shown.
/// Its button is the person's own, and gives way to the one that takes it
/// back.
async fn grant_all_asks_and_the_new_app_knows_who_asks(notes: &Path, work: &Path) {
    let port = Port::free();
    let authority = port.authority();
    let url = format!("http://{authority}");
    let secret_file = work.join("notes-secret");
    let _app = example_app::run(notes, &authority, &secret_file);
    let lab = Lab::start_with(
        "sdk-hello",
        LabOptions {
            extra: format!("[app_platform]\nenabled = true\nallowed_hosts = [\"{authority}\"]\n"),
            ..LabOptions::default()
        },
    )
    .await;
    eventually("the app answers", Duration::from_secs(20), || async {
        let checks = app_dev::check(&url, None, Duration::from_secs(2), &Seen::default()).await;
        (checks.first().and_then(|check| check.ok) == Some(true)).then_some(())
    })
    .await;

    // Nobody is there to answer: nothing is installed.
    let install = ["app", "install", "--endpoint", &url, "--grant-all"];
    let refused = cli(&lab, work, &install).await.unwrap_err();
    assert!(refused.to_string().contains("--yes"), "{refused}");
    // What does not fit an app over HTTP is refused, not left out.
    let native = [&install[..], &["--yes", "--service", "player"]].concat();
    let refused = cli(&lab, work, &native).await.unwrap_err();
    assert!(refused.to_string().contains("native app"), "{refused}");
    assert!(lab.operator.installed_apps().await.unwrap().apps.is_empty());

    let said = cli(&lab, work, &[&install[..], &["--yes"]].concat())
        .await
        .unwrap();
    for shown in ["wave · Wave", "unwave · Take it back", "for all users"] {
        assert!(said.contains(shown), "{shown}: {said}");
    }
    let secret = said.trim().rsplit(' ').next().unwrap();
    std::fs::write(&secret_file, secret).unwrap();
    let app = lab.operator.installed_app("notes").await.unwrap().app;
    assert!(app.enabled());
    assert_eq!(app.grants, Grants::all(&app.manifest));
    assert_eq!(app.grants.actions.len(), 2);

    // Checked as the workflow it was written with does.
    let person = Seen {
        person: Some("ci".into()),
        role: Some(Role::Member),
        expect_buttons: true,
    };
    let checks = app_dev::check(&url, Some(secret), Duration::from_secs(5), &person).await;
    assert!(checks.iter().all(|c| c.ok != Some(false)), "{checks:#?}");
    let undo = checks.iter().find(|c| c.name == "undo of wave").unwrap();
    assert!(
        undo.detail.starts_with("offered after a change"),
        "{undo:?}"
    );
    let nobody = Seen::default();
    let checks = app_dev::check(&url, Some(secret), Duration::from_secs(5), &nobody).await;
    assert!(checks.iter().all(|c| c.ok != Some(false)), "{checks:#?}");

    // Through paapeOS: one person waves, and another's screen is their own.
    let shown = async |client: &paapeos_client::Client| {
        let screen = client.app_screen("notes", "hello").await.unwrap();
        let Block::Notice { text, .. } = &screen.blocks[0] else {
            panic!("a notice: {screen:?}")
        };
        let Some(Block::Table { rows, .. }) = screen.blocks.get(1) else {
            panic!("a button: {screen:?}")
        };
        let Cell::Command { label, command } = &rows[0][0] else {
            panic!("a button: {screen:?}")
        };
        (text.clone(), label.clone(), command.clone())
    };
    let (text, label, wave) = shown(&lab.operator).await;
    assert!(text.starts_with("Hello from Notes, person "), "{text}");
    assert_eq!(label, "Wave");
    let none = std::collections::BTreeMap::new();
    let pressed = lab.operator.run_command(&wave, &none).await.unwrap();
    assert_eq!(pressed.status, 200, "{pressed:?}");
    let (text, label, _) = shown(&lab.operator).await;
    assert!(text.starts_with("You waved, person "), "{text}");
    assert_eq!(label, "Take it back");
    assert_eq!(shown(&lab.viewer).await.1, "Wave");
}

/// `GET` of a path of the server with `token`, whole.
async fn get(lab: &Lab, token: &str, path: &str) -> (u16, String, Vec<u8>) {
    let answer = reqwest::Client::new()
        .get(format!("{}{path}", lab.url()))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    let kind = answer.headers().get("content-type").cloned();
    let kind = kind.map_or(String::new(), |kind| kind.to_str().unwrap().to_string());
    let status = answer.status().as_u16();
    (status, kind, answer.bytes().await.unwrap().to_vec())
}

/// A person gives the app a day, a measure and an amount, a picture, which
/// comes back to them alone byte for byte, and a list of addresses. What the
/// operator reads of it afterwards has none of the bytes and no handle.
async fn bytes_go_in_and_come_back(lab: &Lab, work: &Path) {
    use paapeos_core::presentation::ui::{Card, FieldKind};
    let filing = async |client: &paapeos_client::Client| {
        client.app_screen("bookmarks", "filing").await.unwrap()
    };
    let cards_of = |screen: &Screen| -> Vec<Card> {
        match screen.blocks.first() {
            Some(Block::Cards { cards, .. }) => cards.clone(),
            _ => Vec::new(),
        }
    };
    let form_of = |screen: &Screen, action: &str| -> Press {
        let id = format!("app.bookmarks.{action}");
        let mut forms = screen.blocks.iter().filter_map(|block| match block {
            Block::Form { command, .. } => Some(command),
            _ => None,
        });
        let found = forms.find(|command| command.action_id() == Some(&id));
        found.expect("the form").clone()
    };
    let fields = |pairs: &[(&str, &str)]| -> std::collections::BTreeMap<String, String> {
        let own = |(name, value): &(&str, &str)| (format!("p.{name}"), value.to_string());
        pairs.iter().map(own).collect()
    };
    let screen = filing(&lab.viewer).await;
    let Block::Form { fields: asked, .. } = &screen.blocks[0] else {
        panic!("a form: {screen:?}")
    };
    assert!(
        matches!(&asked[0].kind, FieldKind::Choice { options } if options[1].value == "study"),
        "{asked:?}"
    );
    assert!(matches!(asked[2].kind, FieldKind::Decimal { .. }) && asked[2].value == "30");

    // Written as people write: a comma is the same as a dot.
    let plan = form_of(&screen, "plan");
    let mut written = fields(&[
        ("folder", "study"),
        ("read_by", "2027-02-30"),
        ("minutes", "45"),
        ("price", "12,50"),
    ]);
    let refused = lab.viewer.run_command(&plan, &written).await.unwrap();
    assert_eq!(refused.status, 422, "{refused:?}");
    written.insert("p.read_by".into(), "2027-01-31".into());
    let saved = lab.viewer.run_command(&plan, &written).await.unwrap();
    assert_eq!(saved.status, 200, "{saved:?}");
    let cards = cards_of(&filing(&lab.viewer).await);
    assert_eq!(cards[0].subtitle.as_deref(), Some("2027-01-31"));
    assert_eq!(cards[0].lines, ["45 min", "12.50 EUR"]);
    assert!(
        cards_of(&filing(&lab.operator).await).is_empty(),
        "their own"
    );

    let picture = std::fs::read(root().join("crates/paapeos-web/assets/icon-192.png")).unwrap();
    let cover = "app.bookmarks.cover";
    let handle = lab
        .viewer
        .send_file(cover, "picture", picture.clone())
        .await;
    let handle = handle.unwrap();
    let first = screen.blocks.iter().find_map(|block| match block {
        Block::Form { fields, .. } => match &fields.first()?.kind {
            FieldKind::Choice { options } if fields[0].name == "p.bookmark" => options.first(),
            _ => None,
        },
        _ => None,
    });
    let first = &first.expect("a bookmark to choose").value;
    let values = fields(&[
        ("bookmark", first),
        ("picture", &handle),
        ("private", "true"),
    ]);
    let cover = form_of(&screen, "cover");
    let saved = lab.viewer.run_command(&cover, &values).await.unwrap();
    assert_eq!(saved.status, 200, "{saved:?}");
    let cards = cards_of(&filing(&lab.viewer).await);
    let shown = cards[1].picture.as_ref().expect("a picture");
    assert!(shown.private && cards[1].image.is_none(), "{shown:?}");
    let path = shown.path.as_deref().unwrap();
    let (status, kind, bytes) = get(lab, support::VIEWER_TOKEN, path).await;
    assert_eq!((status, &*kind), (200, "image/png"));
    assert_eq!(bytes, picture, "byte for byte");
    assert_eq!(get(lab, support::OPERATOR_TOKEN, path).await.0, 404);

    // From the terminal, which sends the file and then runs the action.
    let list = work.join("addresses.txt");
    std::fs::write(&list, "https://one.example.org/\nnot one\n").unwrap();
    let file = format!("addresses={}", list.display());
    let id = "app.bookmarks.import";
    let run = ["actions", "run", id, "--yes", "--file", &file];
    let viewer = support::VIEWER_TOKEN;
    let said = cli_as(viewer, lab, work, &run).await.unwrap();
    assert!(said.contains("1 addresses were added."), "{said}");
    std::fs::write(&list, b"PK\x03\x04").unwrap();
    let refused = cli_as(viewer, lab, work, &run)
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("Accepted: text file."), "{refused}");

    let audit = lab.audit().await;
    let sent: Vec<_> = audit
        .iter()
        .filter(|event| event.action == "app.bookmarks.file")
        .filter(|event| event.outcome == AuditOutcome::Succeeded)
        .map(|event| event.target.as_str())
        .collect();
    let of_the_picture = format!("cover: image, {} bytes", picture.len());
    assert!(sent.contains(&&*of_the_picture), "{sent:?}");
    let all = serde_json::to_string(&audit).unwrap() + &lab.server_log();
    assert!(!all.contains(&handle), "the handle was kept");
    assert!(!all.contains("one.example.org"), "the file was kept");
}

/// The screens of the example's own (ADR 87): the first place, a row that
/// opens its detail, and the main button, which only an operator is shown.
async fn its_places_open_through_a_real_server(lab: &Lab) {
    let place = |screen: &str, item: Option<String>| Target::AppScreen {
        app: "bookmarks".into(),
        screen: screen.into(),
        item,
    };
    let read = async |client: &paapeos_client::Client, target: Target| {
        let opened = client.open(&target).await.unwrap();
        assert_eq!(opened.status, 200, "{opened:?}");
        opened.screen
    };
    let first = read(&lab.viewer, place("all", None)).await;
    let Block::Places { name, places, .. } = &first.blocks[0] else {
        panic!("whose screen it is: {first:?}")
    };
    assert_eq!(name, "Bookmarks");
    let bar: Vec<_> = places
        .iter()
        .map(|p| (p.title.as_str(), p.current))
        .collect();
    assert_eq!(bar, [("All", true), ("By site", false)]);
    assert!(
        !first.blocks.contains(&Block::Main),
        "a viewer adds nothing: {first:?}"
    );
    let rows = |screen: &Screen| -> Vec<(String, Option<Target>)> {
        let Block::Cards { cards, .. } = &screen.blocks[1] else {
            panic!("rows: {screen:?}")
        };
        cards
            .iter()
            .map(|card| (card.title.clone(), card.target.clone()))
            .collect()
    };
    let [(title, Some(detail))] = &rows(&first)[..] else {
        panic!("one row that opens: {first:?}")
    };
    assert_eq!(title, "Maps");
    let one = read(&lab.viewer, detail.clone()).await;
    assert!(
        matches!(&one.blocks[1], Block::Table { title, rows, .. }
            if title == "Maps" && rows[0][0] == Cell::link("https://maps.example.org/", Some("https://maps.example.org/"))),
        "{one:?}"
    );

    let shown = read(&lab.operator, place("all", None)).await;
    let at = shown.blocks.iter().position(|b| *b == Block::Main).unwrap();
    let Block::Form { command, title, .. } = &shown.blocks[at + 1] else {
        panic!("the main button: {shown:?}")
    };
    assert_eq!(title, "New bookmark", "the screen says whose it is");
    let fields = [("p.title", "Wiki"), ("p.url", "https://wiki.example.org/")]
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .into_iter()
        .collect();
    let sent = lab.operator.run_command(command, &fields).await.unwrap();
    assert_eq!(sent.status, 200, "{sent:?}");
    let shown = read(&lab.operator, place("all", None)).await;
    let titles: Vec<_> = rows(&shown).into_iter().map(|(title, _)| title).collect();
    assert_eq!(titles, ["Maps", "Wiki"]);
    // Whatever is no screen of the app's own is one that is not there.
    for (screen, app) in [("bookmarks", "bookmarks"), ("all", "wiki")] {
        let target = Target::AppScreen {
            app: app.into(),
            screen: screen.into(),
            item: None,
        };
        let missing = lab.viewer.open(&target).await.unwrap_err();
        assert!(
            matches!(missing, paapeos_client::ClientError::NotFound(_)),
            "{missing:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_on_the_sdk_alone_is_built_checked_installed_and_used() {
    let work = TempDir::new("sdk");

    // `paapeos app new` writes an app that validates, builds and passes the
    // checks of its own workflow.
    let mut author = None;
    if app_repository::can_run_workflows() {
        let repository = app_repository::from_an_empty_directory(work.path()).await;
        grant_all_asks_and_the_new_app_knows_who_asks(&repository.program, work.path()).await;
        author = Some(app_repository::released_installed_and_updated(repository).await);
    } else {
        // No runner's shell here: its checks are run one by one.
        let fresh = work.path().join("notes");
        let sdk = root()
            .join("crates/paapeos-app-sdk")
            .canonicalize()
            .unwrap();
        let repository = app_dev::Files::Repository { license: true };
        let (_, files) = app_dev::new(&fresh, None, Some(&sdk), repository).unwrap();
        for file in &files {
            assert!(fresh.join(file).is_file(), "{file}");
        }
        assert_eq!(app_dev::validate(&fresh).unwrap().app.id.as_str(), "notes");
        let built = work.path().join("notes-build");
        let notes = build(&fresh, &built, "notes");
        cargo(&built, &["fmt", "--all", "--", "--check"]);
        cargo(
            &built,
            &[
                "clippy",
                "--offline",
                "--quiet",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        );
        cargo(&built, &["test", "--offline", "--quiet"]);
        grant_all_asks_and_the_new_app_knows_who_asks(&notes, work.path()).await;
    }

    // The example, from its own workspace.
    let example = root().join("examples/apps/bookmarks");
    assert_eq!(
        app_dev::validate(&example).unwrap().app.id.as_str(),
        "bookmarks"
    );
    let binary = build(&example, &work.path().join("bookmarks"), "bookmarks");
    cargo(
        &work.path().join("bookmarks"),
        &["test", "--offline", "--quiet"],
    );

    let port = Port::free();
    let authority = port.authority();
    let url = format!("http://{authority}");
    let secret_file = work.path().join("secret");
    let _app = run_bookmarks(
        &binary,
        &authority,
        &secret_file,
        &work.path().join("bookmarks.json"),
    );
    eventually("the app answers", Duration::from_secs(20), || async {
        let checks = app_dev::check(&url, None, Duration::from_secs(2), &Seen::default()).await;
        (checks.first().and_then(|check| check.ok) == Some(true)).then_some(())
    })
    .await;

    // Without the secret, only what needs none is asked, and the app
    // refuses the rest: it has no secret yet, so it refuses everything.
    let checks = app_dev::check(&url, None, Duration::from_secs(5), &Seen::default()).await;
    assert!(
        checks.iter().all(|check| check.ok != Some(false)),
        "{checks:#?}"
    );
    assert!(checks
        .iter()
        .any(|check| check.name == "secret (no secret)" && check.ok == Some(true)));

    // Installed into the real server, which makes the secret.
    let mut lab = Lab::start_with(
        "sdk",
        LabOptions {
            extra: format!("[app_platform]\nenabled = true\nallowed_hosts = [\"{authority}\"]\n"),
            ..LabOptions::default()
        },
    )
    .await;
    let installed = lab
        .operator
        .install_app(&InstallRequest {
            endpoint: Some(url.clone()),
            grants: Grants {
                actions: ["add", "remove", "plan", "cover", "import"]
                    .map(|id| LocalId::new(id).unwrap())
                    .to_vec(),
                notify: true,
                ..Grants::default()
            },
            ..InstallRequest::default()
        })
        .await
        .unwrap();
    std::fs::write(&secret_file, &installed.secret).unwrap();

    // Every route passes the check with the secret.
    let checks = app_dev::check(
        &url,
        Some(&installed.secret),
        Duration::from_secs(5),
        &Seen::default(),
    )
    .await;
    assert!(
        checks.iter().all(|check| check.ok != Some(false)),
        "{checks:#?}"
    );
    assert!(checks
        .iter()
        .any(|check| check.name == "screen bookmarks" && check.ok == Some(true)));

    // Used through paapeOS: the granted action, then the screen and search.
    let today = || UNIX_EPOCH.elapsed().unwrap().as_secs() / 86_400;
    let before = today();
    let added = lab
        .operator
        .run_app_action(
            "bookmarks",
            "add",
            &ActionRequest {
                params: json!({ "title": "Docs", "url": "https://docs.example.org/" })
                    .as_object()
                    .unwrap()
                    .clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(added.event.outcome, AuditOutcome::Succeeded, "{added:?}");
    let after = today();
    let screen = lab
        .viewer
        .app_screen("bookmarks", "bookmarks")
        .await
        .unwrap();
    let Block::Table { rows, .. } = &screen.blocks[0] else {
        panic!("a table: {screen:?}")
    };
    assert_eq!(rows[0][0], Cell::text("Docs"));
    // Added per day: the app leaves the words to paapeOS.
    let Some(Block::Chart {
        style,
        start,
        step,
        series,
        summary,
        ..
    }) = screen.blocks.get(1)
    else {
        panic!("a chart: {screen:?}")
    };
    assert_eq!((*style, *step), (ChartStyle::Bars, 86_400));
    assert_eq!(series[0].points.len(), 30);
    // On the day it was added, which is the last one unless the day turned.
    let on: Vec<u64> = (0..)
        .zip(&series[0].points)
        .filter(|(_, point)| **point == Some(1.0))
        .map(|(at, _)| start / 86_400 + at)
        .collect();
    assert!(on == [before] || on == [after], "{on:?}: {screen:?}");
    let now = if start / 86_400 + 29 == on[0] { 1 } else { 0 };
    assert!(summary.starts_with(&format!("Now {now}, ")), "{summary}");
    let found = lab.viewer.search_apps("doc").await.unwrap();
    assert_eq!(found.hits.len(), 1, "{found:?}");
    assert_eq!(found.hits[0].title, "Docs");

    // The addition is an event, sent once after its cursor.
    let checks = app_dev::check(
        &url,
        Some(&installed.secret),
        Duration::from_secs(5),
        &Seen::default(),
    )
    .await;
    let events = checks.iter().find(|check| check.name == "events").unwrap();
    assert_eq!(events.ok, Some(true), "{events:?}");
    assert!(events.detail.starts_with("1 event"), "{events:?}");

    // The button of the row: read as an operator would, it is left.
    let operator = Seen {
        person: Some("0f".repeat(16)),
        role: Some(Role::Operator),
        expect_buttons: true,
    };
    let checks = app_dev::check(
        &url,
        Some(&installed.secret),
        Duration::from_secs(5),
        &operator,
    )
    .await;
    assert!(
        checks.iter().all(|check| check.ok != Some(false)),
        "{checks:#?}"
    );
    let member = Seen {
        role: Some(Role::Member),
        ..operator
    };
    let checks = app_dev::check(
        &url,
        Some(&installed.secret),
        Duration::from_secs(5),
        &member,
    )
    .await;
    let failed: Vec<_> = checks.iter().filter(|c| c.ok == Some(false)).collect();
    assert_eq!(failed.len(), 1, "{checks:#?}");
    assert_eq!(failed[0].name, "buttons");
    assert!(checks
        .iter()
        .any(|check| check.name == "button \"Remove\" of screen bookmarks"));
    // Which parameter a failure is about is seen only in an answer, and said
    // of the action that has a form.
    let noted: Vec<_> = checks
        .iter()
        .filter(|check| check.name.starts_with("action ") && check.detail.contains("\"param\""))
        .map(|check| (check.name.as_str(), check.ok))
        .collect();
    let with_a_form = ["add", "plan", "cover", "import"].map(|id| format!("action {id}"));
    assert_eq!(noted.len(), with_a_form.len(), "{noted:?}");
    assert!(noted
        .iter()
        .zip(&with_a_form)
        .all(|(at, id)| at.0 == id && at.1.is_none()));

    // Through paapeOS: its label, whose it is, and what is asked first are
    // the core's; a viewer reads the same rows without it.
    let screen = lab
        .operator
        .app_screen("bookmarks", "bookmarks")
        .await
        .unwrap();
    let (title, buttons) = buttons_of(&screen);
    assert_eq!(title, "Bookmarks: Addresses");
    let [(label, press)] = &buttons[..] else {
        panic!("one button: {screen:?}")
    };
    assert_eq!(label, "Remove");
    let Press::Call { confirm, .. } = press else {
        panic!("a call: {press:?}")
    };
    assert_eq!(confirm.as_deref(), Some("Bookmarks: Remove Docs?"));
    let read_only = lab
        .viewer
        .app_screen("bookmarks", "bookmarks")
        .await
        .unwrap();
    assert!(buttons_of(&read_only).1.is_empty(), "{read_only:?}");
    let no_fields = std::collections::BTreeMap::new();

    // Pressed by who was not shown it, it does nothing.
    let refused = lab.viewer.run_command(press, &no_fields).await.unwrap();
    assert_eq!(refused.status, 403, "{refused:?}");

    // Pressed, the app's sentence comes back and the row is gone.
    let pressed = lab.operator.run_command(press, &no_fields).await.unwrap();
    assert_eq!(pressed.status, 200, "{pressed:?}");
    let CommandAnswer::Screen { screen } = &pressed.answer else {
        panic!("what was said: {pressed:?}")
    };
    let Block::Notice { detail, .. } = &screen.blocks[0] else {
        panic!("a notice: {screen:?}")
    };
    let said = detail.as_deref().unwrap_or_default();
    assert!(said.ends_with(" · Docs was removed"), "{said}");
    let screen = lab
        .operator
        .app_screen("bookmarks", "bookmarks")
        .await
        .unwrap();
    assert!(
        matches!(&screen.blocks[0], Block::Notice { text, .. } if text == "No bookmarks yet."),
        "{screen:?}"
    );

    // The form, whose fields, words and question are the core's; a viewer is
    // shown none.
    let Block::Form {
        title,
        command: add,
        fields,
        submit,
        ..
    } = &screen.blocks[1]
    else {
        panic!("a form: {screen:?}")
    };
    assert_eq!(title, "Bookmarks: Add a bookmark");
    assert_eq!(submit, "Add a bookmark");
    let asked: Vec<_> = fields.iter().map(|f| (&*f.name, &*f.label)).collect();
    assert_eq!(asked, [("p.title", "Title"), ("p.url", "Address")]);
    let Press::Call { confirm, .. } = add else {
        panic!("a call: {add:?}")
    };
    assert_eq!(
        confirm.as_deref(),
        Some("Bookmarks: Run \"Add a bookmark\"?")
    );
    let read_only = lab
        .viewer
        .app_screen("bookmarks", "bookmarks")
        .await
        .unwrap();
    assert_eq!(read_only.blocks.len(), 1, "{read_only:?}");

    // A value that is too long comes back in its field; the rest stays.
    let filled = |title: &str| {
        [("p.title", title), ("p.url", "https://maps.example.org/")]
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let long = "x".repeat(121);
    let refused = lab.operator.run_command(add, &filled(&long)).await.unwrap();
    assert_eq!(refused.status, 422, "{refused:?}");
    let CommandAnswer::Screen { screen } = &refused.answer else {
        panic!("the form again: {refused:?}")
    };
    let Block::Form { fields, .. } = &screen.blocks[0] else {
        panic!("the form again: {screen:?}")
    };
    assert_eq!(fields[0].value, long);
    assert_eq!(
        fields[0].error.as_deref(),
        Some("At most 120 characters, on one line.")
    );
    assert_eq!(fields[1].error, None);
    assert_eq!(fields[1].value, "https://maps.example.org/");

    // One the app refuses comes back too, with its sentence where it says,
    // and the form's own title.
    let mut wrong = filled("Maps");
    wrong.insert("p.url".into(), "maps.example.org".into());
    let refused = lab.operator.run_command(add, &wrong).await.unwrap();
    assert_eq!(refused.status, 422, "{refused:?}");
    let CommandAnswer::Screen { screen } = &refused.answer else {
        panic!("the form again: {refused:?}")
    };
    let Block::Form {
        title,
        fields,
        error,
        ..
    } = &screen.blocks[0]
    else {
        panic!("the form again: {screen:?}")
    };
    assert_eq!(title, "Bookmarks: Add a bookmark");
    assert_eq!((error, &fields[0].error), (&None, &None));
    assert_eq!(fields[1].value, "maps.example.org");
    assert_eq!(
        fields[1].error.as_deref(),
        Some("The address must start with https:// or http://.")
    );

    // Filled in right, the row is there.
    let sent = lab
        .operator
        .run_command(add, &filled("Maps"))
        .await
        .unwrap();
    assert_eq!(sent.status, 200, "{sent:?}");
    let screen = lab
        .operator
        .app_screen("bookmarks", "bookmarks")
        .await
        .unwrap();
    let Block::Table { rows, .. } = &screen.blocks[0] else {
        panic!("a table: {screen:?}")
    };
    assert_eq!(rows[0][0], Cell::text("Maps"));

    its_places_open_through_a_real_server(&lab).await;

    bytes_go_in_and_come_back(&lab, work.path()).await;

    if let Some(author) = author {
        app_repository::follow_the_first_guide(author, &lab, &url, &secret_file).await;
    }
    lab.kill().await;
}

const ANA_TOKEN: &str = "pe_test_ana_0123456789abcdef0123456789abcdef";
const BO_TOKEN: &str = "pe_test_bo_0123456789abcdef0123456789abcdef";

/// Passes every call on to the app at `to`, as a server of 0.17.0. The kit
/// gives an event for one person to no older server, and this tree says it is
/// 0.16.0 until its next release: from then on this may go.
async fn as_the_next_release(to: String) -> String {
    let http = reqwest::Client::new();
    let pass = move |request: axum::extract::Request| {
        let (http, to) = (http.clone(), to.clone());
        async move {
            let (parts, body) = request.into_parts();
            let path = parts.uri.path_and_query().map_or("/", |path| path.as_str());
            let mut headers = parts.headers;
            headers.remove("host");
            headers.insert("x-paapeos-version", "0.17.0".parse().unwrap());
            let body = axum::body::to_bytes(body, 1 << 20).await.unwrap();
            let answer = http
                .request(parts.method, format!("http://{to}{path}"))
                .headers(headers)
                .body(body)
                .send()
                .await
                .unwrap();
            let kind = answer.headers()["content-type"].clone();
            let status = answer.status();
            (
                status,
                [("content-type", kind)],
                answer.bytes().await.unwrap(),
            )
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let router = axum::Router::new().fallback(pass);
    tokio::spawn(async move { axum::serve(listener, router).await });
    address
}

/// A member says yes to the notices of the app on their notifications screen,
/// asks the app to be reminded, and is; another member, who said yes too, is
/// not told, and no route of an operator holds a word of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_tells_one_member_what_nobody_else_can_read() {
    const TITLE: &str = "The lease of the blue flat";
    let work = TempDir::new("sdk-notice");
    let binary = build(
        &root().join("examples/apps/bookmarks"),
        &work.path().join("bookmarks"),
        "bookmarks",
    );
    let list = work.path().join("bookmarks.json");
    let kept = json!([{ "title": TITLE, "url": "https://example.org/lease" }]);
    std::fs::write(&list, kept.to_string()).unwrap();
    let port = Port::free();
    let app = port.authority();
    let secret_file = work.path().join("secret");
    let _app = run_bookmarks(&binary, &app, &secret_file, &list);
    let authority = as_the_next_release(app).await;
    let member = |name: &str, token: &str| {
        format!(
            "[[auth.tokens]]\nname = \"{name}\"\nrole = \"member\"\nsha256 = \"{}\"\n\n",
            paapeos_web::auth::hash_token(token)
        )
    };
    let mut lab = Lab::start_with(
        "sdk-notice",
        LabOptions {
            extra: format!(
                "[app_platform]\nenabled = true\nallowed_hosts = [\"{authority}\"]\n\n\
                 {}{}[access.apps.bookmarks.people]\noperator = \"operate\"\n\
                 ana = \"operate\"\nbo = \"operate\"\n",
                member("ana", ANA_TOKEN),
                member("bo", BO_TOKEN),
            ),
            ..LabOptions::default()
        },
    )
    .await;
    let url = format!("http://{authority}");
    eventually("the app answers", Duration::from_secs(20), || async {
        let checks = app_dev::check(&url, None, Duration::from_secs(2), &Seen::default()).await;
        (checks.first().and_then(|check| check.ok) == Some(true)).then_some(())
    })
    .await;
    let installed = lab
        .operator
        .install_app(&InstallRequest {
            endpoint: Some(url),
            grants: Grants {
                actions: vec![LocalId::new("remind").unwrap()],
                notify: true,
                ..Grants::default()
            },
            ..InstallRequest::default()
        })
        .await
        .unwrap();
    std::fs::write(&secret_file, &installed.secret).unwrap();

    let client = |token: &str| {
        paapeos_client::Client::new(
            paapeos_client::ClientConfig::new(&lab.url())
                .unwrap()
                .with_token(token)
                .with_timeout(Duration::from_secs(30)),
        )
        .unwrap()
    };
    let (ana, bo) = (client(ANA_TOKEN), client(BO_TOKEN));
    for person in [&ana, &bo] {
        // The form of the app on the screen, with both answers still "no".
        let screen = person.open(&Target::Notifications).await.unwrap().screen;
        let form = screen.blocks.iter().find_map(|block| match block {
            Block::Form {
                command, fields, ..
            } if fields.iter().any(|field| field.name == "mine:bookmarks") => {
                Some((command, fields))
            }
            _ => None,
        });
        let (command, fields) = form.unwrap_or_else(|| panic!("the app's choices: {screen:?}"));
        let said: Vec<_> = fields
            .iter()
            .map(|field| (field.name.as_str(), field.value.as_str()))
            .collect();
        assert_eq!(said, [("app:bookmarks", "no"), ("mine:bookmarks", "no")]);
        let answers = [("app:bookmarks", "no"), ("mine:bookmarks", "yes")]
            .map(|(name, answer)| (name.to_owned(), answer.to_owned()));
        let sent = person
            .run_command(command, &answers.into_iter().collect())
            .await
            .unwrap();
        assert_eq!(sent.status, 200, "{sent:?}");
        let mine = "mine:bookmarks".parse::<Topic>().unwrap();
        assert_eq!(person.subscriptions().await.unwrap().topics, [mine]);
    }
    let remind = Press::call("app.bookmarks.remind", json!({ "title": TITLE }));
    let asked = ana.run_command(&remind, &BTreeMap::new()).await.unwrap();
    assert_eq!(asked.status, 200, "{asked:?}");

    // The server reads the events of an app once a minute.
    let told = eventually("ana is told", Duration::from_secs(120), || async {
        let list = ana.notifications(false).await.unwrap().notifications;
        list.into_iter().next()
    })
    .await;
    let EventKind::Message {
        subject,
        text,
        place,
        ..
    } = &told.event.kind
    else {
        panic!("a private message: {told:?}")
    };
    assert_eq!(
        (subject.as_str(), text.as_str()),
        ("Bookmarks: A bookmark to read", TITLE)
    );
    let unread = Target::AppScreen {
        app: "bookmarks".into(),
        screen: "unread".into(),
        item: None,
    };
    assert_eq!(place.as_ref(), Some(&unread));
    let shown = ana.open(&Target::Notifications).await.unwrap().screen;
    assert!(format!("{shown:?}").contains(TITLE), "{shown:?}");

    for other in [&bo, &lab.operator] {
        let list = other.notifications(false).await.unwrap();
        assert!(list.notifications.is_empty(), "{list:?}");
    }
    for route in [
        "events",
        "audit",
        "apps/installed/bookmarks",
        "notifications",
    ] {
        let answer = lab.operator.get_json(&format!("api/v1/{route}")).await;
        let answer = answer.unwrap().to_string();
        assert!(!answer.contains("blue flat"), "{route}: {answer}");
    }
    let log = lab.server_log();
    assert!(!log.contains("blue flat"), "{log}");
    lab.kill().await;
}
