//! Writing an app: `paapeos app new` starts its repository (ADR 67), `paapeos app validate`
//! checks its manifest without a server, and `paapeos app check` asks a
//! running app every route of the protocol and reads each answer as the
//! core would; `paapeos app index` writes the app's own index
//! ([`crate::app_index`]). None of them needs a paapeOS server.

use crate::args::AppCommand;
use crate::{app_index, CliError};
use paapeos_app_sdk::{
    paths, EventsAnswer, Manifest, ScreenAnswer, SearchAnswer, HEADER_ACTOR, HEADER_PERSON,
    HEADER_ROLE,
};
use paapeos_core::apps::{
    is_own_id, item, ActionDeclaration, BlockKind, Entry, Given, Level, Placement, BLOCKS_MAX,
    BUTTONS_MAX, COLUMNS_MAX, FORMS_MAX, ITEM_MAX, OPTION_MAX, PLACE_TITLE_MAX, ROWS_MAX,
};
use paapeos_core::files::sent_kind;
use paapeos_core::model::{Principal, Role};
use paapeos_core::presentation::chart::instants;
use paapeos_core::presentation::days::{is_day, most_days, DAY_SERIES_MAX};
use paapeos_core::presentation::icons::{ROW_ICONS, ROW_VALUE_MAX};
use paapeos_core::presentation::ui::{
    Block, Card, Cell, Command, Field, FieldKind, FileKind, Target,
};
use paapeos_core::updates::index::Index;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The manifest's file name in an app's directory.
pub const MANIFEST_FILE: &str = "paapeos-app.toml";

/// The most an answer may weigh, as the core reads it.
const ANSWER_MAX: usize = 256 * 1024;

/// Whether `command` is one of these, which need no server.
#[must_use]
pub fn is_offline(command: &AppCommand) -> bool {
    matches!(
        command,
        AppCommand::New { .. }
            | AppCommand::Validate { .. }
            | AppCommand::Check { .. }
            | AppCommand::Index { .. }
    )
}

/// Runs `paapeos app new`, `validate`, `check` or `index`.
///
/// # Errors
///
/// [`CliError::Usage`] for a directory that cannot be used, and
/// [`CliError::NotDone`] for a manifest that is not valid or a check that
/// failed.
pub async fn run(command: &AppCommand, json: bool, out: &mut dyn Write) -> Result<(), CliError> {
    match command {
        AppCommand::New {
            dir,
            id,
            sdk_path,
            bare,
            license,
        } => {
            let files = if *bare {
                Files::Program
            } else {
                Files::Repository {
                    license: !license.eq_ignore_ascii_case("none"),
                }
            };
            let made = new(dir, id.as_deref(), sdk_path.as_deref(), files)?;
            if json {
                writeln!(out, "{}", json!({ "id": made.0, "files": made.1 }))?;
            } else {
                writeln!(out, "Created the app {} in {}:", made.0, dir.display())?;
                for file in &made.1 {
                    writeln!(out, "  {file}")?;
                }
                writeln!(
                    out,
                    "Next: PAAPEOS_APP_SECRET=dev cargo run, then paapeos app check http://127.0.0.1:8080 with the same secret."
                )?;
            }
            Ok(())
        }
        AppCommand::Validate { path } => {
            let manifest = validate(path)?;
            if json {
                writeln!(
                    out,
                    "{}",
                    serde_json::to_string_pretty(&manifest).unwrap_or_default()
                )?;
            } else {
                writeln!(out, "✓ {}", summary(&manifest))?;
            }
            Ok(())
        }
        AppCommand::Check {
            url,
            secret_file,
            timeout,
            person,
            role,
            expect_buttons,
        } => {
            let secret = secret_for_check(secret_file.as_deref())?;
            let seen = Seen {
                role: role.or(person.as_ref().map(|_| Role::Member)),
                person: person.clone(),
                expect_buttons: *expect_buttons,
            };
            let timeout = Duration::from_secs(*timeout);
            let checks = check(url, secret.as_deref(), timeout, &seen).await;
            report(&checks, json, out)?;
            let failed = checks
                .iter()
                .filter(|check| check.ok == Some(false))
                .count();
            if failed == 0 {
                Ok(())
            } else {
                Err(CliError::NotDone(format!(
                    "{failed} of {} checks failed",
                    checks.len()
                )))
            }
        }
        AppCommand::Index {
            path,
            id,
            name,
            base,
            out: into,
            previous,
        } => {
            let (file, text) = read_manifest(path)?;
            let there = into.join("index.json");
            // Without it, every other app it lists would be lost in silence.
            if previous.is_none() && there.exists() {
                let there = there.display();
                return Err(CliError::Usage(format!(
                    "{there} is there already: give --previous {there} to keep the apps it lists, or remove it to begin a new index"
                )));
            }
            let previous = previous
                .as_deref()
                .map(|previous| {
                    Index::from_json(read(previous)?.as_bytes()).map_err(|error| {
                        CliError::NotDone(format!("{}: {error}", previous.display()))
                    })
                })
                .transpose()?;
            let written = app_index::write(&app_index::Inputs {
                manifest: &text,
                id,
                name,
                base,
                previous: previous.as_ref(),
            })
            .map_err(|refusal| CliError::NotDone(format!("{}: {refusal}", file.display())))?;
            std::fs::create_dir_all(into)?;
            // The manifest first: the index never lists a file that is not there.
            let files = [into.join(&written.file), there];
            std::fs::write(&files[0], &written.text)?;
            std::fs::write(&files[1], &written.json)?;
            let files = files.map(|file| file.display().to_string());
            if json {
                let answer = json!({
                    "app": written.app,
                    "version": written.version.to_string(),
                    "files": files,
                });
                writeln!(out, "{answer}")?;
            } else {
                writeln!(
                    out,
                    "Wrote the index {id} with {} {}:",
                    written.app, written.version
                )?;
                for file in &files {
                    writeln!(out, "  {file}")?;
                }
                writeln!(
                    out,
                    "Publish both at {base}, the manifest first. Next time give --previous with this index.json."
                )?;
            }
            Ok(())
        }
        _ => Err(CliError::Usage("this command needs a server".into())),
    }
}

fn secret_for_check(file: Option<&Path>) -> Result<Option<String>, CliError> {
    if let Some(file) = file {
        let text = std::fs::read_to_string(file)
            .map_err(|error| CliError::Usage(format!("cannot read {}: {error}", file.display())))?;
        return Ok(Some(text.trim().to_string()).filter(|secret| !secret.is_empty()));
    }
    Ok(std::env::var("PAAPEOS_APP_SECRET")
        .ok()
        .map(|secret| secret.trim().to_string())
        .filter(|secret| !secret.is_empty()))
}

/// Reads and validates the manifest at `path`: a manifest file, or a
/// directory that holds `paapeos-app.toml`. Every rule that does not depend
/// on an installation is checked; the section must still exist where the
/// app is installed.
///
/// # Errors
///
/// [`CliError::Usage`] when the file cannot be read, [`CliError::NotDone`]
/// with the field and the rule when the manifest breaks one.
pub fn validate(path: &Path) -> Result<Manifest, CliError> {
    let (file, text) = read_manifest(path)?;
    Manifest::from_toml(&text)
        .map_err(|error| CliError::NotDone(format!("{}: {error}", file.display())))
}

/// The manifest at `path` (a file, or a directory that holds one) and what
/// it holds.
fn read_manifest(path: &Path) -> Result<(PathBuf, String), CliError> {
    let file = if path.is_dir() {
        path.join(MANIFEST_FILE)
    } else {
        path.to_path_buf()
    };
    let text = read(&file)?;
    Ok((file, text))
}

fn read(file: &Path) -> Result<String, CliError> {
    std::fs::read_to_string(file)
        .map_err(|error| CliError::Usage(format!("cannot read {}: {error}", file.display())))
}

fn summary(manifest: &Manifest) -> String {
    let levels: Vec<&str> = manifest
        .app
        .levels
        .iter()
        .map(|level| level.slug())
        .collect();
    format!(
        "{} {} is a valid manifest ({} entry; levels: {}; {} widgets, {} actions, {} events). \
         Its section, {}, must exist where it is installed.",
        manifest.app.id.as_str(),
        manifest.app.version,
        manifest.entry.kind(),
        levels.join(", "),
        manifest.widgets.len(),
        manifest.actions.len(),
        manifest.events.len(),
        manifest.app.section.as_str(),
    )
}

/// What [`new`] writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Files {
    /// The program alone: `Cargo.toml`, the manifest, `src/main.rs` and
    /// `.gitignore`.
    Program,
    /// A whole repository, with its checks, its release and its container
    /// file (ADR 67).
    Repository {
        /// Whether it is under Apache-2.0; without it, no licence is said.
        license: bool,
    },
}

/// Writes a new app into `dir`, which must not exist or be empty, and
/// returns its id and the files written.
///
/// # Errors
///
/// [`CliError::Usage`] for a directory that is not empty, an id that is not
/// a slug, or a file that cannot be written.
pub fn new(
    dir: &Path,
    id: Option<&str>,
    sdk_path: Option<&Path>,
    files: Files,
) -> Result<(String, Vec<String>), CliError> {
    if dir.exists()
        && std::fs::read_dir(dir)
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(true)
    {
        return Err(CliError::Usage(format!(
            "{} is not empty; give a new directory",
            dir.display()
        )));
    }
    let id = match id {
        Some(id) => id.to_string(),
        None => slug_of(dir),
    };
    let name = title_of(&id);
    let license = files == Files::Repository { license: true };
    let sdk = match sdk_path {
        Some(path) => format!("{{ path = {:?} }}", path.display().to_string()),
        None => format!(
            "{{ git = \"{}\", tag = \"v{}\" }}",
            env!("CARGO_PKG_REPOSITORY"),
            env!("CARGO_PKG_VERSION")
        ),
    };
    let license_line = if license {
        "license = \"Apache-2.0\"\n"
    } else {
        ""
    };
    let license_section = if license {
        "\n## Licence\n\nApache-2.0: see [LICENSE](LICENSE).\n"
    } else {
        ""
    };
    // The SDK's last: a path is the only value that could hold a mark.
    let values = [
        ("@id@", id.as_str()),
        ("@name@", name.as_str()),
        ("@license@", license_line),
        ("@license-section@", license_section),
        ("@paapeos@", env!("CARGO_PKG_VERSION")),
        ("@repository@", env!("CARGO_PKG_REPOSITORY")),
        ("@rust@", env!("CARGO_PKG_RUST_VERSION")),
        ("@sdk@", sdk.as_str()),
    ];
    let fill = |template: &str| {
        // A checkout may have ended the templates' lines with `\r\n`.
        values
            .iter()
            .fold(template.replace("\r\n", "\n"), |text, (mark, value)| {
                text.replace(mark, value)
            })
    };

    let manifest = fill(template::MANIFEST);
    Manifest::from_toml(&manifest).map_err(|error| {
        CliError::Usage(format!(
            "{id:?} cannot be an app's id ({error}); give one with --id, such as my-app"
        ))
    })?;
    let mut written = vec![
        (
            "Cargo.toml",
            fill(match files {
                Files::Program => template::CARGO,
                Files::Repository { .. } => template::CARGO_REPOSITORY,
            }),
        ),
        (MANIFEST_FILE, manifest),
        ("src/main.rs", fill(template::MAIN)),
        (".gitignore", template::GITIGNORE.to_string()),
    ];
    if files != Files::Program {
        // The secret of `deploy/compose.yaml` is never committed.
        written[3].1.push_str("/deploy/secret\n");
        written.extend(template::REPOSITORY.map(|(name, text)| (name, fill(text))));
    }
    if license {
        written.push(("LICENSE", fill(template::LICENSE)));
    }
    for (name, text) in &written {
        let path: PathBuf = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, text)?;
    }
    Ok((
        id,
        written
            .iter()
            .map(|(name, _)| (*name).to_string())
            .collect(),
    ))
}

/// The directory's name as an app id: lower case, letters, digits and
/// dashes.
fn slug_of(dir: &Path) -> String {
    let name = dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("my-app")
        .to_lowercase();
    let slug: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    slug.trim_matches('-').to_string()
}

fn title_of(id: &str) -> String {
    let words: Vec<String> = id
        .split('-')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().collect::<String>() + chars.as_str()
            })
        })
        .collect();
    words.join(" ")
}

/// For whom `paapeos app check` reads an app's screens, and what it expects
/// there. By default, for nobody: a server open to anyone.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    /// The key of the person who asks, as the core sends it.
    pub person: Option<String>,
    /// Their role; `None` when nobody is signed in.
    pub role: Option<Role>,
    /// Whether a screen without any button is a failure.
    pub expect_buttons: bool,
}

/// The name an app is told for whoever the check asks as.
const ACTOR: &str = "paapeos-app-check";

impl Seen {
    /// Why the core would drop a button of `declared` for this reader, were
    /// the app granted it, with no rule of `[access]` for it.
    fn refused(&self, manifest: &Manifest, declared: &ActionDeclaration) -> Option<String> {
        let id = &declared.id;
        let Some(role) = self.role else {
            return Some("nobody is signed in: say who reads it with --person and --role".into());
        };
        if role.may_act() {
            return None;
        }
        if !declared.for_members() {
            return Some(format!("only an operator runs \"{id}\""));
        }
        let reader = Principal {
            name: ACTOR.into(),
            role,
        };
        let role = role.slug();
        if !manifest.app.audience.admits(Some(&reader)) {
            return Some(format!("the app's audience does not admit a {role}"));
        }
        if !declared.audience.admits(Some(&reader)) {
            return Some(format!("the audience of \"{id}\" does not admit a {role}"));
        }
        if self.person.is_none() {
            return Some(format!(
                "a program runs \"{id}\" only for a person who let it open their apps: give --person"
            ));
        }
        None
    }
}

/// One check of a running app: passed, failed, or neither (`None`): not run,
/// or something to know that is not a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// What was checked.
    pub name: String,
    /// Passed, failed, or neither.
    pub ok: Option<bool>,
    /// What was seen, what to know, or why it was not run.
    pub detail: String,
}

impl Check {
    fn pass(name: impl Into<String>, detail: impl Into<String>) -> Check {
        Check {
            name: name.into(),
            ok: Some(true),
            detail: detail.into(),
        }
    }

    fn fail(name: impl Into<String>, detail: impl Into<String>) -> Check {
        Check {
            name: name.into(),
            ok: Some(false),
            detail: detail.into(),
        }
    }

    fn note(name: impl Into<String>, detail: impl Into<String>) -> Check {
        Check {
            name: name.into(),
            ok: None,
            detail: detail.into(),
        }
    }
}

fn report(checks: &[Check], json: bool, out: &mut dyn Write) -> Result<(), CliError> {
    if json {
        let list: Vec<Value> = checks
            .iter()
            .map(|check| json!({ "name": check.name, "ok": check.ok, "detail": check.detail }))
            .collect();
        writeln!(out, "{}", json!({ "checks": list }))?;
        return Ok(());
    }
    for check in checks {
        let mark = match check.ok {
            Some(true) => "✓",
            Some(false) => "✗",
            None => "·",
        };
        writeln!(
            out,
            "{mark} {} — {}",
            crate::text::clean(&check.name),
            crate::text::clean(&check.detail)
        )?;
    }
    Ok(())
}

/// An answer: its status and at most [`ANSWER_MAX`] bytes of its body.
struct Answer {
    status: u16,
    json: bool,
    body: Vec<u8>,
}

async fn ask(
    http: &reqwest::Client,
    url: &str,
    secret: Option<&str>,
    method: reqwest::Method,
) -> Result<Answer, String> {
    ask_as(http, url, secret, method, &Seen::default()).await
}

/// As [`ask`], telling the app who asks as the core tells it.
async fn ask_as(
    http: &reqwest::Client,
    url: &str,
    secret: Option<&str>,
    method: reqwest::Method,
    seen: &Seen,
) -> Result<Answer, String> {
    ask_most(http, url, secret, method, seen, ANSWER_MAX).await
}

/// As [`ask_as`], for an answer of at most `most` bytes.
async fn ask_most(
    http: &reqwest::Client,
    url: &str,
    secret: Option<&str>,
    method: reqwest::Method,
    seen: &Seen,
    most: usize,
) -> Result<Answer, String> {
    let mut request = http
        .request(method, url)
        .header("accept-language", "en")
        .header("x-paapeos-version", env!("CARGO_PKG_VERSION"))
        .header("x-paapeos-request", "paapeos-app-check");
    if let Some(secret) = secret {
        request = request.bearer_auth(secret);
    }
    if let Some(role) = seen.role {
        request = request
            .header(HEADER_ACTOR, ACTOR)
            .header(HEADER_ROLE, role.slug());
    }
    if let Some(person) = &seen.person {
        request = request.header(HEADER_PERSON, person);
    }
    if url.contains("/actions/") {
        request = request.json(&json!({ "request_id": "paapeos-app-check", "params": {} }));
    }
    let mut response = request.send().await.map_err(|error| error.to_string())?;
    let status = response.status().as_u16();
    let json = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        body.extend_from_slice(&chunk);
        if body.len() > most {
            return Err(format!("the answer is larger than {} KiB", most / 1024));
        }
    }
    Ok(Answer { status, json, body })
}

/// Asks the app at `url` every route its manifest declares, without
/// carrying out any action, and reads each answer as the core would for
/// whom `seen` says.
pub async fn check(url: &str, secret: Option<&str>, timeout: Duration, seen: &Seen) -> Vec<Check> {
    let base = url.trim_end_matches('/');
    let mut checks = Vec::new();
    let http = match reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(http) => http,
        Err(error) => return vec![Check::fail("client", error.to_string())],
    };

    let manifest = match ask(
        &http,
        &format!("{base}{}", paths::MANIFEST),
        None,
        reqwest::Method::GET,
    )
    .await
    {
        Err(error) => {
            checks.push(Check::fail(
                "manifest",
                format!("{}: {error}", paths::MANIFEST),
            ));
            return checks;
        }
        Ok(answer) if answer.status != 200 || !answer.json => {
            checks.push(Check::fail(
                "manifest",
                format!(
                    "{} answered HTTP {} ({}); it must answer 200 with JSON, without a secret",
                    paths::MANIFEST,
                    answer.status,
                    if answer.json { "JSON" } else { "not JSON" }
                ),
            ));
            return checks;
        }
        Ok(answer) => match Manifest::from_json(&answer.body) {
            Ok(manifest) => {
                checks.push(Check::pass("manifest", summary(&manifest)));
                manifest
            }
            Err(error) => {
                checks.push(Check::fail("manifest", error.to_string()));
                return checks;
            }
        },
    };
    match &manifest.entry {
        Entry::Http { .. } => checks.push(Check::pass("entry", "served over HTTP (paapeos-app/1)")),
        other => {
            checks.push(Check::fail(
                "entry",
                format!(
                    "the entry is {}, not http: nothing else to ask",
                    other.kind()
                ),
            ));
            return checks;
        }
    }

    if let Some(health) = &manifest.health {
        let path = health.path.clone().unwrap_or_else(|| "/".to_string());
        checks.push(
            match ask(&http, &format!("{base}{path}"), None, reqwest::Method::GET).await {
                Ok(answer) => {
                    let up = if health.expect_status.is_empty() {
                        (200..300).contains(&answer.status)
                    } else {
                        health.expect_status.contains(&answer.status)
                    };
                    if up {
                        Check::pass("health", format!("{path} answered HTTP {}", answer.status))
                    } else {
                        Check::fail(
                            "health",
                            format!(
                                "{path} answered HTTP {}, which does not mean up",
                                answer.status
                            ),
                        )
                    }
                }
                Err(error) => Check::fail("health", format!("{path}: {error}")),
            },
        );
    }

    // Every route but the manifest and health refuses a call without the
    // secret, or with a wrong one.
    let guarded = manifest.widgets.first().map_or_else(
        || format!("{base}{}?after=", paths::EVENTS),
        |widget| format!("{base}/paapeos/v1/screens/{}", widget.screen.as_str()),
    );
    for (what, given) in [
        ("no secret", None),
        ("a wrong secret", Some("paapeos-app-check-wrong-secret")),
    ] {
        checks.push(
            match ask(&http, &guarded, given, reqwest::Method::GET).await {
                Ok(answer) if answer.status == 401 => {
                    Check::pass(format!("secret ({what})"), "refused with HTTP 401")
                }
                Ok(answer) => Check::fail(
                    format!("secret ({what})"),
                    format!(
                        "answered HTTP {} with {what}; it must refuse with 401",
                        answer.status
                    ),
                ),
                Err(error) => Check::fail(format!("secret ({what})"), error),
            },
        );
    }

    let Some(secret) = secret else {
        checks.push(Check::note(
            "routes",
            "not asked: give the secret with --secret-file or PAAPEOS_APP_SECRET",
        ));
        if seen.expect_buttons {
            checks.push(Check::fail("buttons", "no screen was asked for"));
        }
        return checks;
    };

    checks.extend(long_names(&manifest));
    let mut buttons = Buttons::default();
    for widget in &manifest.widgets {
        let name = format!("screen {}", widget.screen.as_str());
        let url = format!("{base}/paapeos/v1/screens/{}", widget.screen.as_str());
        match ask_as(&http, &url, Some(secret), reqwest::Method::GET, seen).await {
            Ok(answer) if answer.status == 200 => {
                checks.extend(screen_check(
                    &name,
                    &manifest,
                    widget,
                    &answer.body,
                    seen,
                    &mut buttons,
                ));
                checks.extend(pictures_check(&http, base, secret, &name, &answer.body, seen).await);
            }
            Ok(answer) => checks.push(Check::fail(
                name,
                format!("answered HTTP {}", answer.status),
            )),
            Err(error) => checks.push(Check::fail(name, error)),
        }
    }
    checks.extend(buttons.checks(&manifest, seen));

    if manifest.offers(Level::Notifications) || !manifest.events.is_empty() {
        checks.push(events_check(&http, base, secret, &manifest).await);
    }

    if let Some(search) = &manifest.search {
        let query = "a".repeat(search.min_query().max(1) as usize);
        let url = format!("{base}{}?q={query}&limit=1", paths::SEARCH);
        checks.push(
            match ask_as(&http, &url, Some(secret), reqwest::Method::GET, seen).await {
                Ok(answer) if answer.status == 200 => {
                    match serde_json::from_slice::<SearchAnswer>(&answer.body) {
                        Ok(found) if found.results.len() > 1 => Check::fail(
                            "search",
                            format!("asked for 1 result, got {}", found.results.len()),
                        ),
                        Ok(found) => match found
                            .results
                            .iter()
                            .find(|hit| !search.kinds.iter().any(|kind| kind.as_str() == hit.kind))
                        {
                            Some(hit) => Check::fail(
                                "search",
                                format!("kind {:?} is not declared in [search] kinds", hit.kind),
                            ),
                            None => Check::pass(
                                "search",
                                format!("{} result(s) for {query:?}", found.results.len()),
                            ),
                        },
                        Err(error) => {
                            Check::fail("search", format!("not {{\"results\": [...]}}: {error}"))
                        }
                    }
                }
                Ok(answer) => Check::fail("search", format!("answered HTTP {}", answer.status)),
                Err(error) => Check::fail("search", error),
            },
        );
    }

    for action in &manifest.actions {
        let mut detail =
            "not called: an action changes something; run it from paapeOS once installed"
                .to_string();
        if buttons.forms.contains(action.id.as_str()) {
            detail.push_str(
                ". A failure may name a \"param\" of its form: that is seen only in an answer",
            );
        }
        checks.push(Check::note(
            format!("action {}", action.id.as_str()),
            detail,
        ));
    }
    checks
}

/// The most bytes of a picture an app shows.
const PICTURE_MAX: usize = 2 * 1024 * 1024;
/// The most pictures a screen keeps.
const PICTURES_MAX: usize = 12;

/// Asks for each picture the cards of a screen name, as the core does when
/// somebody looks.
async fn pictures_check(
    http: &reqwest::Client,
    base: &str,
    secret: &str,
    screen: &str,
    body: &[u8],
    seen: &Seen,
) -> Vec<Check> {
    let blocks = serde_json::from_slice::<ScreenAnswer>(body).map_or(Vec::new(), |s| s.blocks);
    let cards = blocks.iter().filter_map(|block| match block {
        Block::Cards { cards, .. } => Some(cards),
        _ => None,
    });
    let mut checks = Vec::new();
    let pictures = cards
        .flatten()
        .filter_map(|card: &Card| card.picture.as_ref());
    for (nth, picture) in pictures.enumerate() {
        let id = picture.id.as_deref().unwrap_or_default();
        let name = format!("picture \"{id}\" of {screen}");
        if nth >= PICTURES_MAX {
            checks.push(Check::note(
                name,
                format!("dropped: a screen keeps {PICTURES_MAX} pictures"),
            ));
            continue;
        }
        if !is_own_id(id, OPTION_MAX) {
            let form = format!("its id has 1 to {OPTION_MAX} letters, digits, _, . and -");
            checks.push(Check::fail(name, format!("dropped: {form}")));
            continue;
        }
        if picture.alt.trim().is_empty() {
            checks.push(Check::fail(
                name.clone(),
                "has no alt: say what it shows, for whoever does not see it",
            ));
        }
        let url = format!("{base}/paapeos/v1/pictures/{id}");
        let method = reqwest::Method::GET;
        let answer = ask_most(http, &url, Some(secret), method, seen, PICTURE_MAX).await;
        checks.push(match answer {
            Ok(answer) if answer.status != 200 => {
                Check::fail(name, format!("answered HTTP {}", answer.status))
            }
            Ok(answer) => match sent_kind(&answer.body) {
                Some((FileKind::Image, kind)) => {
                    Check::pass(name, format!("{kind}, {} bytes", answer.body.len()))
                }
                _ => Check::fail(name, "not a JPEG, PNG or WebP picture by its bytes"),
            },
            Err(error) => Check::fail(name, error),
        });
    }
    checks
}

/// The buttons of the app's screens.
#[derive(Default)]
struct Buttons {
    /// How many the reader would be shown.
    kept: usize,
    /// The actions some screen offers, whoever may press them.
    offered: BTreeSet<String>,
    /// The actions some screen has a form for.
    forms: BTreeSet<String>,
}

impl Buttons {
    /// What is said of them once every screen was read.
    fn checks(&self, manifest: &Manifest, seen: &Seen) -> Vec<Check> {
        let mut checks: Vec<Check> = manifest
            .actions
            .iter()
            .filter(|action| action.at_one_tap(|_| true))
            .filter_map(|action| Some((&action.id, action.undo.as_ref()?)))
            .filter(|(_, undo)| !self.offered.contains(undo.as_str()))
            .map(|(id, undo)| {
                Check::note(
                    format!("undo of {id}"),
                    // A valid manifest declares it, so its button may come
                    // once there is something to take back.
                    format!(
                        "offered after a change: \"{undo}\" takes \"{id}\" back, which runs without a question, and no screen read now has a button for it"
                    ),
                )
            })
            .collect();
        if seen.expect_buttons {
            checks.push(if self.kept == 0 {
                Check::fail("buttons", "no button is left on any screen")
            } else {
                Check::pass("buttons", format!("{} button(s)", self.kept))
            });
        }
        checks
    }
}

/// Buttons, or forms, of one screen the core would drop for one reason.
struct Dropped {
    label: String,
    why: String,
    /// Whether it is dropped for everybody: a mistake of the app.
    mistake: bool,
    times: usize,
}

/// Reads the buttons of `blocks` as the core would for `seen`: counts the
/// ones kept, and says why each other one is dropped.
fn read_buttons(
    manifest: &Manifest,
    blocks: &[Block],
    seen: &Seen,
    buttons: &mut Buttons,
) -> (usize, Vec<Dropped>) {
    let mut kept = 0;
    let mut dropped: Vec<Dropped> = Vec::new();
    for (nth, block) in blocks.iter().enumerate() {
        let Block::Table { columns, rows, .. } = block else {
            continue;
        };
        for (at, row) in rows.iter().enumerate() {
            for (column, cell) in row.iter().enumerate() {
                let Cell::Command { label, command } = cell else {
                    continue;
                };
                let answer = if nth >= BLOCKS_MAX {
                    Err((format!("a screen keeps {BLOCKS_MAX} blocks"), false))
                } else if at >= ROWS_MAX {
                    Err((format!("a table keeps {ROWS_MAX} rows"), false))
                } else if column >= columns.len().min(COLUMNS_MAX) {
                    Err(("it is outside the table's columns".into(), true))
                } else {
                    button(manifest, command, seen, buttons)
                };
                match answer {
                    Ok(()) if kept < BUTTONS_MAX => kept += 1,
                    Ok(()) => drop_button(
                        &mut dropped,
                        label,
                        format!("a screen keeps {BUTTONS_MAX} buttons"),
                        false,
                    ),
                    Err((why, mistake)) => drop_button(&mut dropped, label, why, mistake),
                }
            }
        }
    }
    buttons.kept += kept;
    (kept, dropped)
}

/// Whether the core keeps a button of `command`, or why not and whether that
/// is a mistake of the app.
fn button(
    manifest: &Manifest,
    command: &Command,
    seen: &Seen,
    buttons: &mut Buttons,
) -> Result<(), (String, bool)> {
    let (declared, _) = manifest
        .own_call(command, Given::All)
        .map_err(|problem| (problem.to_string(), true))?;
    buttons.offered.insert(declared.id.to_string());
    match seen.refused(manifest, declared) {
        Some(why) => Err((why, false)),
        None => Ok(()),
    }
}

/// The places whose name the bar of the app cuts, in any language.
fn long_names(manifest: &Manifest) -> Vec<Check> {
    let mut notes = Vec::new();
    for id in &manifest.app.places {
        let Some(widget) = manifest.place(id.as_str()) else {
            continue;
        };
        for lang in ["en", "es", "pt"] {
            let title = widget.titles.pick(&widget.title, lang);
            let short = widget.short_title(lang);
            let translated = lang == "en" || title != widget.title;
            if translated && short != title {
                notes.push(Check::note(
                    format!("place {id}"),
                    format!(
                        "its title {title:?} is longer than {PLACE_TITLE_MAX} characters: the bar says {short:?}"
                    ),
                ));
            }
        }
    }
    notes
}

/// Why the core would drop where `target` leads, or the thing it names there.
fn place(manifest: &Manifest, target: &Target) -> Result<(), String> {
    manifest
        .own_place(target)
        .map_err(|problem| problem.to_string())?;
    match target {
        Target::AppScreen {
            item: Some(about), ..
        } if item(about).is_none() => Err(format!(
            "its item {about:?} is not from 1 to {ITEM_MAX} letters, digits, \"_\", \".\" and \"-\": the screen opens without it"
        )),
        _ => Ok(()),
    }
}

/// Reads where the rows, the cells, the buttons and the forms of `blocks`
/// lead as the core would, and says why each one dropped is.
fn read_places(manifest: &Manifest, blocks: &[Block]) -> Vec<Dropped> {
    let mut dropped = Vec::new();
    let mut read = |label: &str, target: &Target| {
        if let Err(why) = place(manifest, target) {
            drop_button(&mut dropped, label, why, true);
        }
    };
    let then = |command: &Command| match command {
        Command::Call { then, .. } => then.as_deref().cloned(),
        _ => None,
    };
    for block in blocks {
        match block {
            Block::Cards { cards, .. } => {
                for card in cards {
                    if let Some(target) = &card.target {
                        read(&card.title, target);
                    }
                }
            }
            Block::Table { rows, .. } => {
                for cell in rows.iter().flatten() {
                    match cell {
                        Cell::Open { text, target } => read(text, target),
                        Cell::Command { label, command } => {
                            if let Some(target) = then(command) {
                                read(label, &target);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Block::Form { title, command, .. } => {
                if let Some(target) = then(command) {
                    read(title, &target);
                }
            }
            Block::Countdown {
                action: Some(action),
                ..
            } => {
                if let Some(target) = &action.target {
                    read(&action.label, target);
                }
            }
            Block::Reading { sentences, .. } => {
                for sentence in sentences {
                    for piece in &sentence.pieces {
                        if let Some(target) = &piece.target {
                            read(&piece.text, target);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    dropped
}

/// Why the core would drop each mark of the main button of `blocks` but the
/// first it keeps: `kept` says which blocks are forms it keeps.
fn read_marks(blocks: &[Block], kept: &BTreeSet<usize>) -> Vec<Dropped> {
    let mut dropped = Vec::new();
    let mut main = false;
    for (nth, block) in blocks.iter().enumerate() {
        if !matches!(block, Block::Main) {
            continue;
        }
        let (why, mistake) = if main {
            (
                "a screen has one main button: the form after this mark stands in place",
                true,
            )
        } else if !matches!(blocks.get(nth + 1), Some(Block::Form { .. })) {
            ("no form stands directly after it", true)
        } else if !kept.contains(&(nth + 1)) {
            // Which is said of the form.
            ("the form after it is dropped", false)
        } else {
            main = true;
            continue;
        };
        drop_button(&mut dropped, "", why.into(), mistake);
    }
    dropped
}

/// Reads the forms of `blocks` as the core would for `seen`: says which ones
/// are kept, and why each other one is dropped.
fn read_forms(
    manifest: &Manifest,
    widget: &paapeos_core::apps::Widget,
    blocks: &[Block],
    seen: &Seen,
    buttons: &mut Buttons,
) -> (BTreeSet<usize>, Vec<Dropped>) {
    let mut kept = BTreeSet::new();
    let mut dropped = Vec::new();
    let mut main = false;
    for (nth, block) in blocks.iter().enumerate() {
        let Block::Form {
            title,
            command,
            fields,
            ..
        } = block
        else {
            continue;
        };
        let marked = !main && nth > 0 && matches!(blocks[nth - 1], Block::Main);
        let answer = if nth >= BLOCKS_MAX {
            Err((format!("a screen keeps {BLOCKS_MAX} blocks"), false))
        } else if widget.blocks.contains(&BlockKind::Form) {
            match command {
                // The main button may also lead to a screen of the app.
                Command::Open { target } if marked => {
                    place(manifest, target).map_err(|why| (why, true))
                }
                _ => form(manifest, command, fields, seen, buttons),
            }
        } else {
            Err(("\"form\" is not among the widget's blocks".into(), true))
        };
        match answer {
            Ok(()) if kept.len() < FORMS_MAX => {
                main |= marked;
                kept.insert(nth);
            }
            Ok(()) => drop_button(
                &mut dropped,
                title,
                format!("a screen keeps {FORMS_MAX} forms"),
                false,
            ),
            Err((why, mistake)) => drop_button(&mut dropped, title, why, mistake),
        }
    }
    (kept, dropped)
}

/// Whether the core keeps a form of `command`, or why not and whether that is
/// a mistake of the app.
fn form(
    manifest: &Manifest,
    command: &Command,
    fields: &[Field],
    seen: &Seen,
    buttons: &mut Buttons,
) -> Result<(), (String, bool)> {
    let (declared, fixed) = manifest
        .own_call(command, Given::Fixed)
        .map_err(|problem| (problem.to_string(), true))?;
    if declared.danger {
        let why = format!(
            "\"{}\" is a dangerous action: give it a button",
            declared.id
        );
        return Err((why, true));
    }
    let unasked = declared.params.iter().find(|param| {
        param.required
            && !fixed.contains_key(param.name.as_str())
            && param.field("en", ["", ""]).is_none()
    });
    if let Some(param) = unasked {
        let why = format!("no field asks for \"{}\", which is an object", param.name);
        return Err((why, true));
    }
    // The core does not know what these may be: the form says it.
    let unoffered = declared.params.iter().find(|param| {
        param.required
            && param.offers_options()
            && !fixed.contains_key(param.name.as_str())
            && !fields.iter().any(|field| {
                matches!(&field.kind, FieldKind::Choice { options }
                    if field.name == param.name.as_str()
                        && options.iter().any(|option| is_own_id(&option.value, OPTION_MAX)))
            })
    });
    if let Some(param) = unoffered {
        let why = format!(
            "\"{}\" has options = \"app\" and the form offers none of the right form",
            param.name
        );
        return Err((why, true));
    }
    buttons.offered.insert(declared.id.to_string());
    buttons.forms.insert(declared.id.to_string());
    match seen.refused(manifest, declared) {
        Some(why) => Err((why, false)),
        None => Ok(()),
    }
}

/// What the core does not take of the fields of the forms it keeps: it writes
/// each from its declaration, and reads the app's value, hint and options.
fn fields_check(name: &str, manifest: &Manifest, blocks: &[Block]) -> Vec<Check> {
    let mut checks = Vec::new();
    for block in blocks {
        let Block::Form {
            command, fields, ..
        } = block
        else {
            continue;
        };
        let Ok((declared, _)) = manifest.own_call(command, Given::Fixed) else {
            continue;
        };
        for field in fields {
            let of = format!("field \"{}\" of {name}", field.name);
            let mut params = declared.params.iter();
            let Some(param) = params.find(|param| param.name.as_str() == field.name) else {
                let why = format!("ignored: \"{}\" declares no such parameter", declared.id);
                checks.push(Check::fail(of, why));
                continue;
            };
            // What a person may still have to choose starts empty.
            let exact = param.exact_problem(&field.value).is_some();
            if !field.value.is_empty() && (exact || param.kind.is_file()) {
                let why = format!("drawn empty: {:?} is not a value it takes", field.value);
                checks.push(Check::fail(of, why));
            }
        }
    }
    checks
}

fn drop_button(dropped: &mut Vec<Dropped>, label: &str, why: String, mistake: bool) {
    match dropped
        .iter_mut()
        .find(|known| known.label == label && known.why == why)
    {
        Some(known) => known.times += 1,
        None => dropped.push(Dropped {
            label: label.to_string(),
            why,
            mistake,
            times: 1,
        }),
    }
}

fn screen_check(
    name: &str,
    manifest: &Manifest,
    widget: &paapeos_core::apps::Widget,
    body: &[u8],
    seen: &Seen,
    buttons: &mut Buttons,
) -> Vec<Check> {
    let screen = match read_screen(name, widget, body) {
        Ok(screen) => screen,
        Err(failed) => return vec![failed],
    };
    let (kept, dropped) = read_buttons(manifest, &screen.blocks, seen, buttons);
    let mut detail = format!("{} block(s)", screen.blocks.len());
    if kept > 0 {
        detail.push_str(&format!(", {kept} button(s)"));
    }
    let (forms, dropped_forms) = read_forms(manifest, widget, &screen.blocks, seen, buttons);
    if !forms.is_empty() {
        detail.push_str(&format!(", {} form(s)", forms.len()));
    }
    let mut checks = vec![Check::pass(name, detail)];
    checks.extend(fields_check(name, manifest, &screen.blocks));
    checks.extend(marks_checks(name, &screen.blocks));
    for (what, dropped) in [
        ("button", dropped),
        ("form", dropped_forms),
        ("place", read_places(manifest, &screen.blocks)),
        ("main button", read_marks(&screen.blocks, &forms)),
    ] {
        checks.extend(dropped.into_iter().map(|one| {
            let times = if one.times > 1 {
                format!(" ({} times)", one.times)
            } else {
                String::new()
            };
            Check {
                name: format!("{what} \"{}\" of {name}", one.label),
                ok: one.mistake.then_some(false),
                detail: format!("dropped{times}: {}", one.why),
            }
        }));
    }
    checks
}

/// What the core would change of the marks, the boards of days and the
/// charts of a screen (ADR 87): each is said once, and none is a failure.
fn marks_checks(name: &str, blocks: &[Block]) -> Vec<Check> {
    let mut said = std::collections::BTreeSet::new();
    for block in blocks.iter().take(BLOCKS_MAX) {
        match block {
            Block::Cards { cards, .. } => {
                for card in cards {
                    if let Some(icon) = card.icon.as_deref() {
                        if !ROW_ICONS.contains(&icon) {
                            said.insert(format!(
                                "icon {icon:?} is not one paapeOS draws: a neutral shape stands in its place"
                            ));
                        }
                    }
                    if card
                        .value
                        .as_ref()
                        .is_some_and(|value| value.len() > ROW_VALUE_MAX)
                    {
                        said.insert(format!(
                            "the value of {:?} is cut: a row keeps {ROW_VALUE_MAX} bytes",
                            card.title
                        ));
                    }
                }
            }
            Block::Days {
                title,
                first,
                series,
                ..
            } => {
                if !is_day(first) {
                    said.insert(format!(
                        "the board {title:?} is not shown: {first:?} is no day, such as 2027-01-31"
                    ));
                }
                if series.len() > DAY_SERIES_MAX {
                    said.insert(format!(
                        "the board {title:?} is cut: it keeps {DAY_SERIES_MAX} series"
                    ));
                }
                let kept = most_days(series.len());
                if series.iter().any(|one| one.days.len() > kept) {
                    said.insert(format!(
                        "the board {title:?} is cut: with {} series it keeps the newest {kept} days",
                        series.len()
                    ));
                }
            }
            Block::Chart {
                title,
                axis: Some(axis),
                ..
            } if instants(axis).is_none() => {
                said.insert(format!(
                    "the axis of {title:?} is dropped: it needs \"every\" as day, week or month, and \"first\" as a day that exists"
                ));
            }
            _ => {}
        }
    }
    let name = format!("marks of {name}");
    said.into_iter()
        .map(|why| Check::note(name.clone(), why))
        .collect()
}

fn read_screen(
    name: &str,
    widget: &paapeos_core::apps::Widget,
    body: &[u8],
) -> Result<ScreenAnswer, Check> {
    let screen: ScreenAnswer = match serde_json::from_slice(body) {
        Ok(screen) => screen,
        Err(error) => {
            return Err(Check::fail(
                name,
                format!("not {{\"blocks\": [...]}} of known blocks: {error}"),
            ))
        }
    };
    let declared: Vec<String> = widget
        .blocks
        .iter()
        .filter_map(|kind| serde_json::to_value(kind).ok())
        .filter_map(|value| value.as_str().map(ToString::to_string))
        .collect();
    // A form that is not declared is named with the ones the core drops, and
    // so is the mark of the main button, which needs no line there.
    let others = |block: &&Block| !matches!(block, Block::Form { .. } | Block::Main);
    for block in screen.blocks.iter().filter(others) {
        let kind = serde_json::to_value(block)
            .ok()
            .and_then(|value| {
                value
                    .get("type")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
            })
            .unwrap_or_default();
        if !declared.contains(&kind) {
            return Err(Check::fail(
                name,
                format!(
                    "a {kind} block is not declared in the widget's blocks ({}): the core drops it",
                    declared.join(", ")
                ),
            ));
        }
    }
    if widget.placement == Placement::Overview && screen.blocks.len() > 1 {
        return Err(Check::fail(
            name,
            format!(
                "an overview widget shows one block, and this one sends {}",
                screen.blocks.len()
            ),
        ));
    }
    Ok(screen)
}

async fn events_check(
    http: &reqwest::Client,
    base: &str,
    secret: &str,
    manifest: &Manifest,
) -> Check {
    let first_url = format!("{base}{}?after=", paths::EVENTS);
    let first = match ask(http, &first_url, Some(secret), reqwest::Method::GET).await {
        Ok(answer) if answer.status == 200 => answer,
        Ok(answer) => return Check::fail("events", format!("answered HTTP {}", answer.status)),
        Err(error) => return Check::fail("events", error),
    };
    let page: EventsAnswer = match serde_json::from_slice(&first.body) {
        Ok(page) => page,
        Err(error) => {
            return Check::fail(
                "events",
                format!("not {{\"events\": [...], \"next\"}}: {error}"),
            )
        }
    };
    if page.events.len() > 100 {
        return Check::fail(
            "events",
            format!(
                "{} events in one page; the core reads 100",
                page.events.len()
            ),
        );
    }
    if let Some(event) = page
        .events
        .iter()
        .find(|event| manifest.event(&event.id).is_none())
    {
        return Check::fail(
            "events",
            format!("event id {:?} is not declared in [[events]]", event.id),
        );
    }
    let no_place = |screen: &str| {
        manifest
            .widget(screen)
            .is_none_or(|widget| widget.placement != Placement::Screen)
    };
    if let Some(screen) = page
        .events
        .iter()
        .find_map(|event| event.screen.as_deref().filter(|screen| no_place(screen)))
    {
        return Check::fail(
            "events",
            format!("screen {screen:?} of an event is not a widget with placement = \"screen\""),
        );
    }
    if page.next.len() > 512 || page.next.chars().any(char::is_control) {
        return Check::fail("events", "next must be printable text of at most 512 bytes");
    }
    if page.events.is_empty() {
        return Check::pass("events", "no events yet");
    }
    if page.next.is_empty() {
        return Check::fail(
            "events",
            "a page with events needs a next cursor that differs from after",
        );
    }
    let again_url = format!("{base}{}?after={}", paths::EVENTS, encode(&page.next));
    match ask(http, &again_url, Some(secret), reqwest::Method::GET).await {
        Ok(answer) if answer.status == 200 => {
            match serde_json::from_slice::<EventsAnswer>(&answer.body) {
                Ok(again) if again.events.iter().any(|event| page.events.contains(event)) => {
                    Check::fail(
                        "events",
                        "asked again after the cursor, the same events came back: honour after",
                    )
                }
                Ok(_) => Check::pass(
                    "events",
                    format!(
                        "{} event(s), and nothing sent twice after the cursor",
                        page.events.len()
                    ),
                ),
                Err(error) => Check::fail("events", format!("the second page: {error}")),
            }
        }
        Ok(answer) => Check::fail(
            "events",
            format!("the second page answered HTTP {}", answer.status),
        ),
        Err(error) => Check::fail("events", error),
    }
}

/// Percent-encodes a query value.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// What `paapeos app new` writes. `@id@` and its like are filled in: a mark
/// that no TOML, shell, YAML or workflow expression writes by itself.
mod template {
    pub(super) const CARGO: &str = include_str!("app_template/Cargo.toml.in");
    pub(super) const CARGO_REPOSITORY: &str = include_str!("app_template/Cargo.repository.toml.in");
    pub(super) const MANIFEST: &str = include_str!("app_template/paapeos-app.toml.in");
    pub(super) const MAIN: &str = include_str!("app_template/main.rs.in");
    pub(super) const GITIGNORE: &str = "/target\n";
    /// This repository's own licence, Apache-2.0.
    pub(super) const LICENSE: &str = include_str!("../../../LICENSE");

    /// What a repository has beside the program.
    pub(super) const REPOSITORY: [(&str, &str); 10] = [
        ("README.md", include_str!("app_template/README.md.in")),
        ("AGENTS.md", include_str!("app_template/AGENTS.md.in")),
        ("CHANGELOG.md", include_str!("app_template/CHANGELOG.md.in")),
        (
            "rust-toolchain.toml",
            include_str!("app_template/rust-toolchain.toml.in"),
        ),
        (
            ".gitattributes",
            include_str!("app_template/gitattributes.in"),
        ),
        (
            "tests/manifest.rs",
            include_str!("app_template/manifest_test.rs.in"),
        ),
        (
            ".github/workflows/ci.yml",
            include_str!("app_template/ci.yml"),
        ),
        (
            ".github/workflows/release.yml",
            include_str!("app_template/release.yml"),
        ),
        ("Dockerfile", include_str!("app_template/Dockerfile.in")),
        (
            "deploy/compose.yaml",
            include_str!("app_template/compose.yaml.in"),
        ),
    ];
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPOSITORY: Files = Files::Repository { license: true };

    /// A new app written with `files`: its names and their texts.
    fn written(tag: &str, files: Files) -> Vec<(String, String)> {
        let dir = tempfile::TempDir::with_prefix(format!("paapeos-app-{tag}-")).unwrap();
        let dir = dir.path().join("d");
        let (_, names) = new(&dir, Some("my-notes"), None, files).unwrap();
        let written = names
            .into_iter()
            .map(|name| {
                let text = std::fs::read_to_string(dir.join(&name)).unwrap();
                (name, text)
            })
            .collect();
        validate(&dir).unwrap();
        written
    }

    fn text<'a>(written: &'a [(String, String)], name: &str) -> &'a str {
        let found = written.iter().find(|(file, _)| file == name);
        &found.unwrap_or_else(|| panic!("no {name}")).1
    }

    /// The first `@mark@` left in `text`.
    fn mark(text: &str) -> Option<&str> {
        let parts: Vec<&str> = text.split('@').collect();
        parts.windows(3).map(|three| three[1]).find(|word| {
            !word.is_empty() && word.chars().all(|c| c.is_ascii_lowercase() || c == '-')
        })
    }

    #[test]
    fn a_new_app_is_a_repository_with_every_mark_filled_in() {
        let written = written("repository", REPOSITORY);
        let mut names: Vec<&str> = written.iter().map(|(name, _)| name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                ".gitattributes",
                ".github/workflows/ci.yml",
                ".github/workflows/release.yml",
                ".gitignore",
                "AGENTS.md",
                "CHANGELOG.md",
                "Cargo.toml",
                "Dockerfile",
                "LICENSE",
                "README.md",
                "deploy/compose.yaml",
                "paapeos-app.toml",
                "rust-toolchain.toml",
                "src/main.rs",
                "tests/manifest.rs",
            ]
        );
        assert_eq!(mark("a @id@ b"), Some("id"));
        for (name, text) in &written {
            assert_eq!(mark(text), None, "{name}");
            assert!(!text.contains('\r'), "{name}");
        }

        let rust = env!("CARGO_PKG_RUST_VERSION");
        let cargo = text(&written, "Cargo.toml");
        for line in [
            format!("rust-version = \"{rust}\""),
            "license = \"Apache-2.0\"".to_string(),
            "unsafe_code = \"forbid\"".to_string(),
        ] {
            assert!(cargo.contains(&line), "{cargo}");
        }
        assert!(text(&written, "rust-toolchain.toml").contains(&format!("\"{rust}\"")));
        assert!(text(&written, MANIFEST_FILE).contains("license = \"Apache-2.0\""));
        assert!(text(&written, "LICENSE").contains("Version 2.0, January 2004"));
        assert!(text(&written, "README.md").contains("## Open programs looked at"));

        // GitHub's and the shell's own braces are left as they are.
        let release = text(&written, ".github/workflows/release.yml");
        // The image that is run is the one that is pushed.
        let image = |file: &str, before: &str| {
            let (_, rest) = file.split_once(before).unwrap();
            let (owner, name) = rest.split_once('/').unwrap();
            let name = name.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'));
            (owner.to_string(), name.map(String::from).next().unwrap())
        };
        assert_eq!(
            image(release, "IMAGE=ghcr.io/"),
            ("${GITHUB_REPOSITORY_OWNER,,}".into(), "my-notes".into())
        );
        assert_eq!(
            image(text(&written, "deploy/compose.yaml"), "image: ghcr.io/"),
            ("example-owner".into(), "my-notes".into())
        );
        // The index before this one is read with the job's token: without
        // it a private repository says there is none.
        let (_, step) = release.split_once("- name: The app's index").unwrap();
        let (step, _) = step.split_once("- uses:").unwrap();
        assert!(step.contains("GH_TOKEN: ${{ github.token }}"), "{step}");
        assert!(step.contains("gh release download \"$latest\""), "{step}");
        assert!(!step.contains("curl"), "{step}");
        assert!(release.contains("${{ matrix.arch }}") && release.contains("\"${previous[@]}\""));
        assert!(release.contains("--id my-notes --name \"My Notes\""));
        let version = format!("PAAPEOS_VERSION: \"{}\"", env!("CARGO_PKG_VERSION"));
        for workflow in [text(&written, ".github/workflows/ci.yml"), release] {
            assert!(workflow.contains(&version), "{workflow}");
            for uses in workflow.lines().filter(|line| line.contains("uses:")) {
                let pin = uses.split_once('@').map(|(_, pin)| pin);
                let (sha, comment) = pin.and_then(|pin| pin.split_once(" # ")).unwrap();
                assert!(
                    sha.len() == 40 && sha.chars().all(|c| c.is_ascii_hexdigit()),
                    "{uses}"
                );
                assert!(comment.starts_with('v'), "{uses}");
            }
        }
    }

    #[test]
    fn bare_writes_the_program_alone_and_none_says_no_licence() {
        let bare = written("bare", Files::Program);
        let names: Vec<&str> = bare.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            names,
            ["Cargo.toml", MANIFEST_FILE, "src/main.rs", ".gitignore"]
        );
        for (name, text) in &bare {
            assert_eq!(mark(text), None, "{name}");
            assert!(!text.contains("license"), "{name}: {text}");
        }
        assert!(!text(&bare, "Cargo.toml").contains("rust-version"));
        assert_eq!(text(&bare, ".gitignore"), "/target\n");

        let free = written("unlicensed", Files::Repository { license: false });
        assert!(free.iter().all(|(name, _)| name != "LICENSE"));
        for name in ["Cargo.toml", MANIFEST_FILE, "README.md"] {
            assert!(!text(&free, name).contains("Apache"), "{name}");
            assert_eq!(mark(text(&free, name)), None, "{name}");
        }
    }

    #[tokio::test]
    async fn an_index_is_not_written_over_one_that_was_not_read() {
        let dir = tempfile::TempDir::with_prefix("paapeos-app-index-").unwrap();
        let dir = dir.path().join("d");
        let out = dir.join("out");
        for app in ["one", "two"] {
            new(&dir.join(app), None, None, Files::Program).unwrap();
        }
        let index = async |app: &str, previous: Option<PathBuf>| {
            let command = AppCommand::Index {
                path: dir.join(app),
                id: "home".into(),
                name: "Home".into(),
                base: "https://apps.example.org/files".into(),
                out: out.clone(),
                previous,
            };
            run(&command, false, &mut Vec::new()).await
        };
        let file = out.join("index.json");
        index("one", None).await.unwrap();
        let before = std::fs::read(&file).unwrap();
        let refused = index("two", None).await.unwrap_err();
        assert!(matches!(refused, CliError::Usage(_)), "{refused}");
        assert!(refused.to_string().contains("--previous"), "{refused}");
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2, "nothing more");
        index("two", Some(file.clone())).await.unwrap();
        let both = std::fs::read_to_string(&file).unwrap();
        assert!(
            both.contains("\"one\"") && both.contains("\"two\""),
            "{both}"
        );
    }

    #[test]
    fn a_directory_name_becomes_an_id_and_a_name() {
        assert_eq!(slug_of(Path::new("/tmp/My Notes")), "my-notes");
        assert_eq!(title_of("my-notes"), "My Notes");
    }

    #[test]
    fn a_new_app_has_a_valid_manifest_and_refuses_a_used_directory() {
        let dir = tempfile::TempDir::with_prefix("paapeos-app-new-").unwrap();
        let dir = dir.path().join("d");
        let (id, files) = new(
            &dir,
            Some("hello-world"),
            Some(Path::new("/sdk")),
            REPOSITORY,
        )
        .unwrap();
        assert_eq!(id, "hello-world");
        assert!(files.contains(&"src/main.rs".to_string()));
        let manifest = validate(&dir).unwrap();
        assert_eq!(manifest.app.name, "Hello World");
        let cargo = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        assert!(
            cargo.contains("paapeos-app-sdk = { path = \"/sdk\" }"),
            "{cargo}"
        );
        assert!(matches!(
            new(&dir, None, None, REPOSITORY),
            Err(CliError::Usage(_))
        ));
    }

    #[test]
    fn an_invalid_id_is_refused_before_anything_is_written() {
        let dir = tempfile::TempDir::with_prefix("paapeos-app-bad-").unwrap();
        let dir = dir.path().join("d");
        assert!(matches!(
            new(&dir, Some("Not An Id!"), None, REPOSITORY),
            Err(CliError::Usage(_))
        ));
        assert!(!dir.exists());
    }

    #[test]
    fn the_default_sdk_is_the_release_of_this_command() {
        let dir = tempfile::TempDir::with_prefix("paapeos-app-git-").unwrap();
        let dir = dir.path().join("d");
        new(&dir, Some("git-sdk"), None, REPOSITORY).unwrap();
        let cargo = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        assert!(
            cargo.contains(&format!("tag = \"v{}\"", env!("CARGO_PKG_VERSION"))),
            "{cargo}"
        );
    }

    const HOUSE: &str = r#"
manifest_version = 1

[app]
id = "house"
version = "1.0.0"
name = "House"
section = "home"
icon = "home"
audience = "member"
levels = ["screen", "actions"]

[entry]
kind = "http"
protocol = "paapeos-app/1"

[[widgets]]
id = "today"
placement = "screen"
title = "Today"
screen = "today"
blocks = ["table"]

[[widgets]]
id = "ask"
placement = "screen"
title = "Ask"
screen = "ask"
blocks = ["form"]

[[actions]]
id = "burn"
label = "Burn it"
role = "member"
danger = true
confirm = "Burn it?"
audit = { verb = "house.burn" }

[[actions]]
id = "tick"
label = "Done"
role = "member"
personal = true
undo = "untick"
audit = { verb = "quest.tick" }

[[actions.params]]
name = "quest"
type = "integer"
minimum = 1
maximum = 9

[[actions]]
id = "untick"
label = "Undo"
role = "member"
personal = true
undo = "tick"
audit = { verb = "quest.untick" }

[[actions]]
id = "reset"
label = "Start again"
role = "operator"
confirm = "Start again?"
audit = { verb = "quest.reset" }
"#;

    /// An app whose screen holds these cells, for one person as a member, and
    /// whose other screen holds these forms.
    struct House(Manifest, Vec<Cell>, Vec<Block>);

    impl paapeos_app_sdk::App for House {
        fn manifest(&self) -> &Manifest {
            &self.0
        }

        async fn screen(
            &self,
            caller: &paapeos_app_sdk::Caller,
            screen: &str,
        ) -> Result<ScreenAnswer, paapeos_app_sdk::AppError> {
            if screen == "ask" {
                return Ok(ScreenAnswer::new(self.2.clone()));
            }
            let told = (caller.person.as_deref(), caller.role.as_deref());
            let known = told == (Some("K"), Some("member"));
            let cells = if known { &self.1[..] } else { &[] };
            Ok(ScreenAnswer::new(vec![Block::Table {
                title: "Today".into(),
                note: None,
                columns: vec![paapeos_core::presentation::ui::Column::text("")],
                rows: cells.iter().map(|cell| vec![cell.clone()]).collect(),
            }]))
        }
    }

    /// Runs `paapeos app check` as a member with the key `K` on an app that
    /// shows `cells`: whether it passed, and what it printed.
    async fn checked(cells: impl FnOnce(&Manifest) -> Vec<Cell>) -> (bool, String) {
        let manifest = Manifest::from_toml(HOUSE).unwrap();
        let cells = cells(&manifest);
        checked_app(House(manifest, cells, Vec::new())).await
    }

    async fn checked_app(house: House) -> (bool, String) {
        let dir = tempfile::TempDir::with_prefix("paapeos-app-check-").unwrap();
        let dir = dir.path().join("d");
        std::fs::write(&dir, "s3cret").unwrap();
        let app = paapeos_app_sdk::router(
            std::sync::Arc::new(house),
            paapeos_app_sdk::Secret::File(dir.clone()),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let mut out = Vec::new();
        let command = AppCommand::Check {
            url,
            secret_file: Some(dir.clone()),
            timeout: 5,
            person: Some("K".into()),
            role: None,
            expect_buttons: true,
        };
        let ran = run(&command, false, &mut out).await;
        server.abort();
        (ran.is_ok(), String::from_utf8(out).unwrap())
    }

    #[test]
    fn check_says_what_the_core_changes_of_marks_boards_and_axes() {
        use paapeos_app_sdk::ui::{CardStyle, ChartStyle, DayState, Every};
        use paapeos_app_sdk::{chart_by, days, row, RowExt};
        let rows = |cards| Block::Cards {
            title: "Today".into(),
            style: CardStyle::Row,
            cards,
        };
        let by = |first: &str| {
            let points = [("", vec![Some(1.0)])];
            chart_by(
                Every::Month,
                first,
                "Weight",
                "kg",
                ChartStyle::Line,
                points,
            )
        };
        let sound = [
            rows(vec![row("Walk").icon("training").value("x".repeat(48))]),
            days("Walks", "2027-01-31", [("", vec![DayState::Done; 92])]),
            by("2027-01-31"),
        ];
        assert_eq!(marks_checks("screen today", &sound), []);
        let two = || vec![DayState::Done; 8];
        let changed = [
            rows(vec![
                row("Walk").icon("shoe"),
                row("Run").icon("shoe").value("x".repeat(49)),
            ]),
            days("Walks", "2027-02-30", [("", vec![DayState::Done; 93])]),
            days("Both", "2027-01-31", [("a", two()), ("b", two())]),
            by("January"),
        ];
        let checks = marks_checks("screen today", &changed);
        assert!(checks.iter().all(|check| check.ok.is_none()));
        let said: Vec<&str> = checks.iter().map(|check| check.detail.as_str()).collect();
        assert_eq!(said.len(), 6, "{said:#?}");
        for part in [
            "icon \"shoe\"",
            "the value of \"Run\"",
            "\"2027-02-30\" is no day",
            "newest 92 days",
            "newest 7 days",
            "the axis of \"Weight\"",
        ] {
            assert!(
                said.iter().any(|one| one.contains(part)),
                "{part}: {said:#?}"
            );
        }
    }

    #[tokio::test]
    async fn check_names_each_form_the_core_drops_and_why() {
        use paapeos_app_sdk::{button, form};
        let none = [("", ""); 0];
        let manifest = Manifest::from_toml(HOUSE).unwrap();
        let ask = |action: &str, title: &str| form(&manifest, action, title, none).unwrap();
        let left = vec![button(&manifest, "tick", [("quest", 3)]).unwrap()];

        // Sound, for a member; past the fourth is not a mistake.
        let forms = (0..5).map(|_| ask("tick", "Tick")).collect();
        let (passed, said) = checked_app(House(manifest.clone(), left.clone(), forms)).await;
        assert!(passed, "{said}");
        for line in [
            "✓ screen ask — 5 block(s), 4 form(s)",
            "· form \"Tick\" of screen ask — dropped: a screen keeps 4 forms",
        ] {
            assert!(said.contains(line), "{line}\n{said}");
        }

        let forms = vec![ask("burn", "Fire"), ask("reset", "Again")];
        let (passed, said) = checked_app(House(manifest.clone(), left.clone(), forms)).await;
        assert!(!passed, "{said}");
        for line in [
            "✗ form \"Fire\" of screen ask — dropped: \"burn\" is a dangerous action",
            "· form \"Again\" of screen ask — dropped: only an operator runs \"reset\"",
        ] {
            assert!(said.contains(line), "{line}\n{said}");
        }

        // A form its widget does not list, and one of an object, which only
        // a manifest nobody can install declares.
        let mut other = manifest.clone();
        other.widgets[1].blocks = vec![BlockKind::Notice];
        let mut structured = manifest.clone();
        structured.actions[1].params[0].kind = paapeos_core::apps::ParamKind::Object;
        for (manifest, why) in [
            (&other, "\"form\" is not among the widget's blocks"),
            (
                &structured,
                "no field asks for \"quest\", which is an object",
            ),
        ] {
            let (_, dropped) = read_forms(
                manifest,
                &manifest.widgets[1],
                &[ask("tick", "Tick")],
                &Seen::default(),
                &mut Buttons::default(),
            );
            assert_eq!(dropped.len(), 1);
            assert!(dropped[0].mistake);
            assert_eq!(
                (dropped[0].label.as_str(), dropped[0].why.as_str()),
                ("Tick", why)
            );
        }
    }

    #[tokio::test]
    async fn check_says_which_buttons_a_person_is_left_with() {
        use paapeos_app_sdk::button;
        use paapeos_app_sdk::serde_json::Map;

        // Sound, for a member; and the operator's own is not a mistake.
        let (passed, said) = checked(|m| {
            vec![
                button(m, "tick", [("quest", 3)]).unwrap(),
                button(m, "untick", Map::new()).unwrap(),
                button(m, "reset", Map::new()).unwrap(),
            ]
        })
        .await;
        assert!(passed, "{said}");
        assert!(
            said.contains("✓ screen today — 1 block(s), 2 button(s)"),
            "{said}"
        );
        assert!(
            said.contains(
                "· button \"Start again\" of screen today — dropped: only an operator runs \"reset\""
            ),
            "{said}"
        );
        assert!(!said.contains("undo of"), "{said}");

        // None is left: each says why, and nothing takes a tick back.
        let (passed, said) = checked(|m| {
            let mut stranger = button(m, "tick", [("quest", 3)]).unwrap();
            if let Cell::Command {
                command: Command::Call { action, .. },
                ..
            } = &mut stranger
            {
                *action = "app.other.tick".into();
            }
            vec![
                button(m, "tick", [("quest", 30)]).unwrap(),
                button(m, "tick", [("quest", 3), ("force", 1)]).unwrap(),
                stranger.clone(),
                stranger,
            ]
        })
        .await;
        assert!(!passed, "{said}");
        for line in [
            "✗ button \"Done\" of screen today — dropped: quest is not a valid value for its type",
            "✗ button \"Done\" of screen today — dropped: the action has no parameter \"force\"",
            "dropped (2 times): \"app.other.tick\" is not an action this manifest declares",
            "✗ buttons — no button is left on any screen",
            "· undo of tick — offered after a change: \"untick\" takes \"tick\" back",
        ] {
            assert!(said.contains(line), "{line}\n{said}");
        }
    }

    /// What is past a limit of the core is not counted as shown.
    #[test]
    fn buttons_past_what_a_screen_keeps_are_not_counted() {
        let manifest = Manifest::from_toml(HOUSE).unwrap();
        let tick = paapeos_app_sdk::button(&manifest, "tick", [("quest", 3)]).unwrap();
        let table = |rows: usize| Block::Table {
            title: "Today".into(),
            note: None,
            columns: vec![paapeos_core::presentation::ui::Column::text("")],
            rows: vec![vec![tick.clone()]; rows],
        };
        let seen = Seen {
            person: Some("K".into()),
            role: Some(Role::Member),
            expect_buttons: false,
        };
        for (blocks, kept, why) in [
            (vec![table(1); 33], 32, "a screen keeps 32 blocks"),
            (vec![table(65)], 64, "a screen keeps 64 buttons"),
        ] {
            let mut buttons = Buttons::default();
            let (left, dropped) = read_buttons(&manifest, &blocks, &seen, &mut buttons);
            assert_eq!((left, buttons.kept), (kept, kept), "{why}");
            assert_eq!(dropped.len(), 1, "{why}");
            assert_eq!((dropped[0].why.as_str(), dropped[0].times), (why, 1));
            assert!(!dropped[0].mistake, "{why}");
        }

        let tick = paapeos_app_sdk::form(&manifest, "tick", "Tick", [("", ""); 0]).unwrap();
        let mut blocks = vec![table(0); 31];
        blocks.extend([tick.clone(), tick]);
        let mut buttons = Buttons::default();
        let widget = &manifest.widgets[1];
        let (left, dropped) = read_forms(&manifest, widget, &blocks, &seen, &mut buttons);
        assert_eq!((left.len(), dropped.len()), (1, 1));
        assert_eq!(dropped[0].why, "a screen keeps 32 blocks");
        assert!(!dropped[0].mistake);
    }

    #[test]
    fn what_the_core_would_drop_of_places_is_said_with_why() {
        let manifest = Manifest::from_toml(
            r#"
manifest_version = 1
[app]
id = "plants"
version = "1.0.0"
name = "Plants"
section = "home"
icon = "home"
levels = ["screen", "actions"]
places = ["all"]
[entry]
kind = "http"
protocol = "paapeos-app/1"
[[widgets]]
id = "all"
placement = "screen"
title = "All of the plants"
titles = { es = "Todas" }
screen = "all"
blocks = ["cards", "form"]
[[actions]]
id = "water"
label = "Water"
role = "operator"
confirm = "Water?"
audit = { verb = "plant.water" }
"#,
        )
        .unwrap();
        let notes = long_names(&manifest);
        assert_eq!(notes.len(), 1, "the Spanish one fits");
        assert!(notes[0].detail.contains("All of the plan…"));

        let to = |app: &str, item: Option<&str>| Target::AppScreen {
            app: app.into(),
            screen: "all".into(),
            item: item.map(str::to_string),
        };
        let card = |title: &str, target: Target| paapeos_core::presentation::ui::Card {
            title: title.into(),
            target: Some(target),
            ..Default::default()
        };
        let form = |command: Command| Block::Form {
            title: "Now".into(),
            note: None,
            command,
            fields: Vec::new(),
            submit: String::new(),
            error: None,
        };
        let water = || Command::call("app.plants.water", json!({}));
        let blocks = vec![
            Block::Cards {
                title: String::new(),
                style: paapeos_core::presentation::ui::CardStyle::Row,
                cards: vec![
                    card("mine", to("plants", Some("fern"))),
                    card("theirs", to("garden", None)),
                    card("the core's", Target::TaskForm),
                    card("odd", to("plants", Some("a/b"))),
                ],
            },
            Block::Main,
            form(Command::Open {
                target: Box::new(to("plants", None)),
            }),
            Block::Main,
            form(water()),
            form(Command::Open {
                target: Box::new(to("plants", None)),
            }),
        ];
        let body = serde_json::to_vec(&json!({ "blocks": blocks })).unwrap();
        let seen = Seen {
            role: Some(Role::Operator),
            ..Seen::default()
        };
        let widget = manifest.widget("all").unwrap();
        let checks = screen_check(
            "screen all",
            &manifest,
            widget,
            &body,
            &seen,
            &mut Buttons::default(),
        );
        let said: Vec<(&str, Option<bool>)> = checks
            .iter()
            .map(|check| (check.name.as_str(), check.ok))
            .collect();
        assert_eq!(
            said,
            [
                ("screen all", Some(true)),
                ("form \"Now\" of screen all", Some(false)),
                ("place \"theirs\" of screen all", Some(false)),
                ("place \"the core's\" of screen all", Some(false)),
                ("place \"odd\" of screen all", Some(false)),
                ("main button \"\" of screen all", Some(false)),
            ],
            "{:?}",
            checks.iter().map(|c| &c.detail).collect::<Vec<_>>()
        );
        assert!(checks[0].detail.contains("2 form(s)"));
    }
}
