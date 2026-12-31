//! From an empty directory to an app installed from its own index (ADR 59,
//! ADR 67), by what an author is given: the repository `paapeos app new`
//! writes, the `run:` steps of its two workflows as its files have them, and
//! the commands of the guides. All of it in `bash`, as a Linux runner does,
//! with the real `paapeos` on the `PATH`.
//!
//! What a test cannot have is played here: GitHub's `gh` and its release
//! files by a script and a directory served from this computer, the two
//! programs cross compiled for a release by the one built here. The steps
//! that only download the toolchain or `paapeos` itself are left out, and
//! the container image is not built.

use crate::example_app::{self, root, Running};
use crate::support::port::Port;
use crate::support::{eventually, Lab, LabOptions, TempDir, OPERATOR_TOKEN};
use axum::extract::{Path as Segments, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::Router;
use paapeos_core::updates::run::RunState;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// The app of the guides.
pub const APP: &str = "notes";
/// Who owns its repository.
const OWNER: &str = "example-owner";
/// The guides the run is compared with.
const GUIDES: [&str; 2] = [
    "docs/how-to/write-an-app-from-zero.md",
    "docs/how-to/publish-an-app-from-your-own-repository.md",
];
/// The steps of the workflows that only download something.
const NEEDS_THE_NETWORK: [&str; 2] = [
    "Install the pinned toolchain",
    "The paapeos command, checked against its release's sums",
];

/// The workflows are written for a Linux runner. Elsewhere this is left out,
/// unless `PAAPEOS_TEST_WORKFLOWS` says that there is a `bash` with its tools.
pub fn can_run_workflows() -> bool {
    cfg!(target_os = "linux") || std::env::var_os("PAAPEOS_TEST_WORKFLOWS").is_some()
}

/// GitHub's command, as far as the release workflow asks it: the releases of
/// one repository, kept in `$PAAPEOS_TEST_SITE`. Anything else fails.
const GH: &str = r#"#!/usr/bin/env bash
set -eu
site=$PAAPEOS_TEST_SITE
case "$1 $2" in
  "release list")
    if [ -f "$site/latest" ]; then cat "$site/latest"; fi ;;
  "release view")
    if [ -f "$site/download/$3/index.json" ]; then echo index.json; fi ;;
  "release download")
    tag=$3; shift 3
    while [ $# -gt 0 ]; do
      case "$1" in
        --pattern) file=$2; shift 2 ;;
        --dir) dir=$2; shift 2 ;;
        *) shift ;;
      esac
    done
    cp "$site/download/$tag/$file" "$dir/" ;;
  "release create")
    tag=$3; shift 3
    mkdir -p "$site/download/$tag"
    while [ $# -gt 0 ] && [ "${1#--}" = "$1" ]; do
      cp "$1" "$site/download/$tag/"; shift
    done
    printf '%s\n' "$tag" > "$site/latest" ;;
  *) echo "gh $*: not played by this test" >&2; exit 1 ;;
esac
"#;

/// `paapeos`, which writes down how it was called and then is the command.
const PAAPEOS: &str = r#"#!/usr/bin/env bash
{ printf '%s\t' "$@"; printf '\n'; } >> "$PAAPEOS_TEST_RAN"
exec "$PAAPEOS_TEST_PROGRAM" "$@"
"#;

/// Before every script. The workflow runs the program it built from
/// `target/`; here builds are kept in one directory, so it is copied there.
const PREAMBLE: &str = r#"cargo() {
  command cargo "$@" || return
  if [ "$1" = build ]; then
    mkdir -p target/debug
    cp "$CARGO_TARGET_DIR/debug/notes" target/debug/
  fi
}
"#;

/// The computer of whoever writes the app, and the runner of its workflows.
pub struct Machine {
    work: PathBuf,
    env: BTreeMap<String, String>,
}

/// A path as `bash` reads it on any system.
fn slashed(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\")
        .unwrap_or(&text)
        .replace('\\', "/")
}

fn script(at: &Path, text: &str) {
    std::fs::write(at, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

impl Machine {
    /// A computer that keeps what it needs under `work`.
    pub fn new(work: &Path) -> Machine {
        let server = PathBuf::from(env!("CARGO_BIN_EXE_paaped"));
        let program = server
            .parent()
            .unwrap()
            .join("examples")
            .join(format!("paapeos_command{}", std::env::consts::EXE_SUFFIX));
        assert!(
            program.is_file(),
            "{} is missing: build it with cargo build -p paaped --examples",
            program.display()
        );
        let bin = work.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        script(&bin.join("paapeos"), PAAPEOS);
        script(&bin.join("gh"), GH);
        let path = std::env::var_os("PATH").unwrap_or_default();
        let path =
            std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&path))).unwrap();
        let env = [
            ("PATH", path.into_string().unwrap()),
            (
                "CARGO_TARGET_DIR",
                slashed(&root().join("target/example-apps")),
            ),
            // Built with the versions this repository has, like the examples.
            ("CARGO_NET_OFFLINE", "true".to_string()),
            ("PAAPEOS_TEST_PROGRAM", slashed(&program)),
            ("PAAPEOS_TEST_RAN", slashed(&work.join("ran"))),
            ("PAAPEOS_CONFIG", slashed(&work.join("cli.toml"))),
            ("PAAPEOS_LANG", "en".to_string()),
            // As long as the harness's own clients wait: this computer may
            // be building while the server is asked.
            ("PAAPEOS_TIMEOUT", "30".to_string()),
        ]
        .map(|(name, value)| (name.to_string(), value))
        .into();
        Machine {
            work: work.to_path_buf(),
            env,
        }
    }

    /// Sets a variable for every script from now on.
    pub fn set(&mut self, name: &str, value: &str) {
        self.env.insert(name.to_string(), value.to_string());
    }

    /// Runs `text` in `dir` as a runner runs a step, and returns what it
    /// printed. It must succeed.
    pub async fn run(&self, dir: &Path, text: &str) -> String {
        let log = self.work.join("step.log");
        let out = std::fs::File::create(&log).unwrap();
        let mut bash = Command::new("bash");
        // Whatever the developer has for their own server stays out.
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("PAAPEOS_") {
                bash.env_remove(name);
            }
        }
        bash.args(["-e", "-c", &format!("{PREAMBLE}{text}")])
            .current_dir(dir)
            .envs(&self.env)
            .stdin(std::process::Stdio::null())
            // A file, not a pipe: a program a step leaves behind holds no one.
            .stdout(out.try_clone().unwrap())
            .stderr(out);
        let status = tokio::task::spawn_blocking(move || bash.status())
            .await
            .unwrap()
            .expect("bash runs");
        let said = std::fs::read_to_string(&log).unwrap_or_default();
        assert!(
            status.success(),
            "{status} in {}:\n{text}\n{said}",
            dir.display()
        );
        said
    }

    /// Runs the `run:` steps of job `job` of the workflow `file` of `repo`,
    /// with `127.0.0.1:8080` as `address`, and returns what they printed.
    async fn workflow(&self, repo: &Path, file: &str, job: &str, address: &str) -> String {
        let text = std::fs::read_to_string(repo.join(".github/workflows").join(file)).unwrap();
        let steps = steps(&text, job);
        assert!(!steps.is_empty(), "no steps in {file}");
        let mut said = String::new();
        for (name, step) in steps {
            if NEEDS_THE_NETWORK.contains(&name.as_str()) {
                continue;
            }
            said.push_str(
                &self
                    .run(repo, &step.replace("127.0.0.1:8080", address))
                    .await,
            );
        }
        said
    }

    /// Every `paapeos` command run so far, its arguments each.
    fn ran(&self) -> Vec<Vec<String>> {
        std::fs::read_to_string(self.work.join("ran"))
            .unwrap()
            .lines()
            .map(|line| {
                line.split_terminator('\t')
                    .map(ToString::to_string)
                    .collect()
            })
            .collect()
    }
}

/// The `run:` steps of job `job`, each with its name: what the runner gives
/// to its shell.
fn steps(workflow: &str, job: &str) -> Vec<(String, String)> {
    let head = format!("  {job}:");
    let lines = workflow
        .lines()
        .skip_while(|line| *line != head)
        .skip(1)
        // Until the next job.
        .take_while(|line| line.is_empty() || line.starts_with("    "));
    let mut steps: Vec<(String, String)> = Vec::new();
    let mut name = String::new();
    let mut block = false;
    for line in lines {
        if block {
            if let Some(more) = line.strip_prefix("          ") {
                let script = &mut steps.last_mut().unwrap().1;
                script.push_str(more);
                script.push('\n');
                continue;
            }
            block = line.is_empty();
            if block {
                continue;
            }
        }
        let key = match line.strip_prefix("      - ") {
            Some(first) => {
                name.clear();
                first
            }
            None => line.strip_prefix("        ").unwrap_or_default(),
        };
        if let Some(said) = key.strip_prefix("name: ") {
            name = said.to_string();
        } else if let Some(run) = key.strip_prefix("run: ") {
            block = run == "|";
            let inline = if block { "" } else { run };
            steps.push((name.clone(), inline.to_string()));
        }
    }
    steps
}

/// The `paapeos` commands of the shell blocks of a guide.
fn commands_of(guide: &str) -> Vec<String> {
    let text = std::fs::read_to_string(root().join(guide))
        .unwrap()
        .replace("\r\n", "\n")
        .replace("\\\n", " ");
    let mut inside = false;
    let mut commands = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("```") {
            inside = line == "```sh";
        } else if inside {
            // What comes before it sets variables; after `#`, a comment.
            let line = line.split(" #").next().unwrap().trim();
            let words: Vec<&str> = line.split_whitespace().collect();
            if let Some(at) = words.iter().position(|word| *word == "paapeos") {
                commands.push(words[at..].join(" "));
            }
        }
    }
    commands
}

/// A command without what differs between a guide's example and this run:
/// the addresses, the path of the SDK and the yes nobody is there to type.
fn shape<'a>(args: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut words = args.into_iter();
    let mut shape = Vec::new();
    while let Some(word) = words.next() {
        match word {
            "--yes" | "-y" => {}
            "--sdk-path" => {
                words.next();
            }
            _ if word.starts_with("http://") || word.starts_with("https://") => {
                shape.push("URL".to_string());
            }
            _ => shape.push(word.to_string()),
        }
    }
    shape
}

/// Every command of the guides was run, options included.
fn the_guides_name_only_what_was_run(ran: &[Vec<String>]) {
    let ran: Vec<Vec<String>> = ran
        .iter()
        .map(|args| shape(args.iter().map(String::as_str)))
        .collect();
    let mut unknown = Vec::new();
    for guide in GUIDES {
        let commands = commands_of(guide);
        assert!(!commands.is_empty(), "no command read from {guide}");
        for command in commands {
            if !ran.contains(&shape(command.split_whitespace().skip(1))) {
                unknown.push(format!("{guide}: {command}"));
            }
        }
    }
    assert!(
        unknown.is_empty(),
        "commands of the guides that this test did not run:\n{}",
        unknown.join("\n")
    );
}

/// The repository of the app, and the computer it was written on.
pub struct Repository {
    pub machine: Machine,
    pub dir: PathBuf,
    /// The program, as the last build left it.
    pub program: PathBuf,
}

/// `paapeos app new` in an empty directory, and every check its own
/// `ci.yml` runs.
pub async fn from_an_empty_directory(work: &Path) -> Repository {
    let machine = Machine::new(work);
    let sdk = slashed(
        &root()
            .join("crates/paapeos-app-sdk")
            .canonicalize()
            .unwrap(),
    );
    machine
        .run(work, &format!("paapeos app new {APP} --sdk-path '{sdk}'"))
        .await;
    let dir = work.join(APP);
    // In place of the registry: nothing is fetched.
    std::fs::copy(root().join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    let port = Port::free();
    let address = port.authority();
    machine.workflow(&dir, "ci.yml", "checks", &address).await;
    let program = root()
        .join("target/example-apps/debug")
        .join(format!("{APP}{}", std::env::consts::EXE_SUFFIX));
    Repository {
        machine,
        dir,
        program,
    }
}

/// The releases of the repository, served from this computer at the
/// addresses GitHub serves them at, the latest one's by a redirect.
async fn releases(site: PathBuf) -> String {
    async fn file(
        State(site): State<PathBuf>,
        Segments((_, _, tag, file)): Segments<(String, String, String, String)>,
    ) -> Response {
        match std::fs::read(site.join("download").join(tag).join(file)) {
            Ok(bytes) => bytes.into_response(),
            Err(_) => StatusCode::NOT_FOUND.into_response(),
        }
    }
    async fn latest(
        State(site): State<PathBuf>,
        Segments((owner, repository, file)): Segments<(String, String, String)>,
    ) -> Response {
        match std::fs::read_to_string(site.join("latest")) {
            Ok(tag) => Redirect::temporary(&format!(
                "/{owner}/{repository}/releases/download/{}/{file}",
                tag.trim()
            ))
            .into_response(),
            Err(_) => StatusCode::NOT_FOUND.into_response(),
        }
    }
    let router = Router::new()
        .route("/{owner}/{repo}/releases/download/{tag}/{file}", get(file))
        .route(
            "/{owner}/{repo}/releases/latest/download/{file}",
            get(latest),
        )
        .with_state(site);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    url
}

/// Replaces `from` with `to` in a file of the repository, which must have it.
fn edit(file: &Path, from: &str, to: &str) {
    let text = std::fs::read_to_string(file).unwrap();
    assert!(text.contains(from), "{from:?} in {}", file.display());
    std::fs::write(file, text.replacen(from, to, 1)).unwrap();
}

/// Step 2 of the publishing guide: the version, what `[Unreleased]` says
/// moved under it, and the tests, which write `Cargo.lock`.
async fn prepare(repository: &Repository, version: &str) {
    let dir = &repository.dir;
    edit(
        &dir.join("CHANGELOG.md"),
        "## [Unreleased]\n",
        &format!("## [Unreleased]\n\n## [{version}] - 2026-01-01\n"),
    );
    repository.machine.run(dir, "cargo test").await;
}

/// The tag `v<version>` pushed: the steps of `release.yml`, which publish.
/// Returns what they printed and the names of the files of the release.
async fn release(repository: &Repository, site: &Path, version: &str) -> (String, Vec<String>) {
    let dir = &repository.dir;
    // A fresh checkout, with the programs the build job would have left.
    let dist = dir.join("dist");
    let _ = std::fs::remove_dir_all(&dist);
    std::fs::create_dir_all(&dist).unwrap();
    for arch in ["amd64", "arm64"] {
        std::fs::copy(&repository.program, dist.join(format!("{APP}-{arch}"))).unwrap();
    }
    let runner = TempDir::new("runner");
    let tag = format!("v{version}");
    let exports = format!(
        "export GITHUB_REF_NAME={tag} RUNNER_TEMP='{}' GITHUB_ENV='{}'\n",
        slashed(runner.path()),
        slashed(&runner.path().join("env")),
    );
    let workflow = std::fs::read_to_string(dir.join(".github/workflows/release.yml")).unwrap();
    let mut said = String::new();
    for (name, step) in steps(&workflow, "release") {
        if !NEEDS_THE_NETWORK.contains(&name.as_str()) {
            said.push_str(
                &repository
                    .machine
                    .run(dir, &format!("{exports}{step}"))
                    .await,
            );
        }
    }
    let published = site.join("download").join(&tag);
    let mut files: Vec<String> = std::fs::read_dir(&published)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    // Every file but the sums themselves is in them, and matches.
    let sums = repository
        .machine
        .run(&published, "sha256sum -c SHA256SUMS")
        .await;
    assert_eq!(sums.matches(": OK").count(), files.len() - 1, "{sums}");
    (said, files)
}

/// The secret an installation printed, written where the app reads it.
fn give_the_secret(said: &str, file: &Path) {
    let secret = said.trim().rsplit(' ').next().unwrap();
    std::fs::write(file, secret).unwrap();
}

/// The app's program, started as the guides start it and waited for.
async fn start(program: &Path, address: &str, secret: &Path) -> Running {
    let app = example_app::run(program, address, secret);
    eventually("the app answers", Duration::from_secs(20), || async {
        tokio::net::TcpStream::connect(address).await.ok()
    })
    .await;
    app
}

/// The publishing guide, followed to the end on a real server: the app installed by
/// its address; released, offered by its own index, installed from it and
/// used; released again, offered as an update and taken.
pub async fn released_installed_and_updated(mut repository: Repository) -> Machine {
    let work = repository.machine.work.clone();
    let dir = repository.dir.clone();
    let port = Port::free();
    let authority = port.authority();
    let endpoint = format!("http://{authority}");
    let secret = work.join("secret");

    // Run and checked, as the first guide does.
    std::fs::write(&secret, "dev").unwrap();
    let app = start(&repository.program, &authority, &secret).await;
    let machine = &repository.machine;
    machine.run(&dir, "paapeos app validate .").await;
    let checked = machine
        .run(
            &dir,
            &format!("PAAPEOS_APP_SECRET=dev paapeos app check {endpoint}"),
        )
        .await;
    assert!(checked.contains("screen hello"), "{checked}");

    let lab = Lab::start_with(
        "sdk-release",
        LabOptions {
            extra: format!(
                "[app_platform]\nenabled = true\nallowed_hosts = [\"{authority}\"]\n\n[updates]\nenabled = true\napply = true\nhealth_minutes = 1\n"
            ),
            ..LabOptions::default()
        },
    )
    .await;
    repository.machine.set("PAAPEOS_URL", &lab.url());
    repository.machine.set("PAAPEOS_TOKEN", OPERATOR_TOKEN);
    let site = work.join("releases");
    std::fs::create_dir_all(&site).unwrap();
    repository.machine.set("PAAPEOS_TEST_SITE", &slashed(&site));
    let host = releases(site.clone()).await;
    for (name, value) in [
        ("GITHUB_SERVER_URL", host.as_str()),
        ("GITHUB_REPOSITORY", &format!("{OWNER}/{APP}")),
        ("GITHUB_REPOSITORY_OWNER", OWNER),
        ("GH_TOKEN", "none"),
    ] {
        repository.machine.set(name, value);
    }
    let machine = &repository.machine;
    let paapeos = |text: String| {
        let dir = &dir;
        async move { machine.run(dir, &text).await }
    };

    // Installed by its address, used, and taken out again.
    let installed = paapeos(format!(
        "paapeos app install --endpoint {endpoint} --grant-all --yes"
    ))
    .await;
    give_the_secret(&installed, &secret);
    let screen = paapeos(format!("paapeos app screen {APP} hello")).await;
    assert!(screen.contains("Hello from Notes"), "{screen}");
    paapeos(format!("paapeos app run {APP} wave --yes")).await;
    let screen = paapeos(format!("paapeos app screen {APP} hello")).await;
    assert!(screen.contains("You waved"), "{screen}");
    paapeos(format!("paapeos app remove {APP} --yes")).await;

    // Released for the first time. The program is stopped while it is built.
    drop(app);
    prepare(&repository, "0.1.0").await;
    let (said, files) = release(&repository, &site, "0.1.0").await;
    assert!(said.contains("this is the first one"), "{said}");
    let expected = |version: &str| {
        [
            "SHA256SUMS".to_string(),
            format!("app-{APP}-{version}.toml"),
            "index.json".to_string(),
            format!("{APP}-amd64"),
            format!("{APP}-arm64"),
        ]
    };
    assert_eq!(files, expected("0.1.0"));

    // Its index on the server, and the released program installed from it.
    std::fs::write(&secret, "").unwrap();
    let app = start(&repository.program, &authority, &secret).await;
    let address = format!("{host}/{OWNER}/{APP}/releases/latest/download/index.json");
    let added = paapeos(format!("paapeos updates index add {address}")).await;
    assert!(added.contains("Notes (notes): 1"), "{added}");
    let offered = paapeos("paapeos updates".to_string()).await;
    assert!(offered.contains("0.1.0"), "{offered}");
    let installed = paapeos(format!(
        "paapeos updates install {APP} {APP} --endpoint {endpoint} --yes"
    ))
    .await;
    give_the_secret(&installed, &secret);
    // What it asks for is read before it is granted.
    let shown = paapeos(format!("paapeos app show {APP}")).await;
    for asked in ["wave · Wave", "unwave · Take it back"] {
        assert!(shown.contains(asked), "{asked}: {shown}");
    }
    paapeos(format!(
        "paapeos app update {APP} --grant-action wave --grant-action unwave"
    ))
    .await;
    let screen = paapeos(format!("paapeos app screen {APP} hello")).await;
    assert!(
        screen.contains("Hello from Notes") && screen.contains("Wave"),
        "{screen}"
    );
    paapeos(format!("paapeos app run {APP} wave --yes")).await;
    let screen = paapeos(format!("paapeos app screen {APP} hello")).await;
    assert!(screen.contains("You waved"), "{screen}");

    // A second version, released the same way, which keeps the first index.
    drop(app);
    for file in ["paapeos-app.toml", "Cargo.toml"] {
        edit(
            &dir.join(file),
            "\nversion = \"0.1.0\"",
            "\nversion = \"0.2.0\"",
        );
    }
    edit(
        &dir.join("CHANGELOG.md"),
        "## [Unreleased]\n",
        "## [Unreleased]\n\n- A second version.\n",
    );
    prepare(&repository, "0.2.0").await;
    let (said, files) = release(&repository, &site, "0.2.0").await;
    assert!(!said.contains("this is the first one"), "{said}");
    assert_eq!(files, expected("0.2.0"));
    let _app = start(&repository.program, &authority, &secret).await;

    // Offered, and taken.
    let item = format!("app:apps/{APP}/{APP}");
    let machine = &repository.machine;
    machine.run(&dir, "paapeos updates scan").await;
    let overview = lab.viewer.updates().await.unwrap();
    let items = overview.scan.iter().flat_map(|scan| &scan.items);
    let found = items
        .into_iter()
        .find(|one| one.installed.item.to_string() == item);
    let candidate = found.and_then(|one| one.candidate.as_ref());
    assert_eq!(
        candidate.map(|candidate| candidate.version.as_str()),
        Some("0.2.0"),
        "{overview:?}"
    );
    let told = machine
        .run(&dir, &format!("paapeos updates show {item}"))
        .await;
    assert!(told.contains("0.2.0"), "{told}");
    machine
        .run(&dir, &format!("paapeos updates apply {item} --yes"))
        .await;
    eventually("the update", Duration::from_secs(60), || async {
        let runs = lab.viewer.updates_runs(Some(&item), 1).await.ok()?;
        runs.into_iter()
            .next()
            .filter(|run| run.state == RunState::Succeeded)
    })
    .await;
    let after = lab.operator.installed_app(APP).await.unwrap().app;
    assert_eq!(after.manifest.app.version.to_string(), "0.2.0");
    assert_eq!(after.grants.actions.len(), 2, "{:?}", after.grants);
    let screen = machine
        .run(&dir, &format!("paapeos app screen {APP} hello"))
        .await;
    assert!(screen.contains("Wave"), "{screen}");

    repository.machine
}

/// The commands of the guide that writes an app from zero, on the example it
/// is about, which runs at `endpoint` and reads its secret from `secret`;
/// installed again into `lab` as the guide installs it. Then every command of
/// both guides must be among those that were run.
pub async fn follow_the_first_guide(
    mut machine: Machine,
    lab: &Lab,
    endpoint: &str,
    secret: &Path,
) {
    machine.set("PAAPEOS_URL", &lab.url());
    machine.set("PAAPEOS_TOKEN", OPERATOR_TOKEN);
    let empty = machine.work.join("first-guide");
    std::fs::create_dir_all(&empty).unwrap();
    machine.run(&empty, "paapeos app new bookmarks").await;
    let example = root().join("examples/apps/bookmarks");
    machine.run(&example, "paapeos app validate .").await;

    machine
        .run(&example, "paapeos app remove bookmarks --yes")
        .await;
    let installed = machine
        .run(
            &example,
            &format!("paapeos app install --endpoint {endpoint} --grant-action add --grant-notify"),
        )
        .await;
    give_the_secret(&installed, secret);
    let secret = std::fs::read_to_string(secret).unwrap();
    let checked = machine
        .run(
            &example,
            &format!("PAAPEOS_APP_SECRET={secret} paapeos app check {endpoint}"),
        )
        .await;
    assert!(checked.contains("screen bookmarks"), "{checked}");
    let screen = machine
        .run(&example, "paapeos app screen bookmarks bookmarks")
        .await;
    assert!(screen.contains("Bookmarks"), "{screen}");
    machine
        .run(
            &example,
            "paapeos app run bookmarks add --param title=Docs \
             --param url=https://docs.example.org/ --yes",
        )
        .await;
    let found = machine.run(&example, "paapeos app search doc").await;
    assert!(found.contains("Docs"), "{found}");

    the_guides_name_only_what_was_run(&machine.ran());
}
