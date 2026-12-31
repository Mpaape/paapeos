//! `paapeos pool` and `paapeos tasks` against a real paapeOS router with the
//! machine pool on. A machine joins with the token `paapeos pool enroll`
//! prints, through the client's own agent calls; the scheduler's pass runs
//! by hand.

use clap::Parser;
use paapeos_app::pool::Pool;
use paapeos_app::{Providers, Service};
use paapeos_cli::args::Cli;
use paapeos_cli::commands::execute;
use paapeos_cli::config::{Environment, Settings, UserConfig};
use paapeos_cli::CliError;
use paapeos_client::{Client, ClientConfig};
use paapeos_core::api::pool::{
    HeartbeatRequest, JoinRequest, LogPiece, LogsRequest, ReportRequest, SessionRequest,
    StartRequest, WorkRequest,
};
use paapeos_core::config::Config;
use paapeos_core::model::time::now_unix;
use paapeos_core::pool::{
    Arch, EnvVar, LogStream, Os, Outcome, PoolSettings, ProcessSpec, Profile, Registration,
    RunnerKind, Sample, TaskRequest, TaskSpec,
};
use paapeos_core::ports::ManualClock;
use paapeos_core::presentation::i18n::I18n;
use paapeos_store::{MemoryBundles, MemoryStore};
use paapeos_web::auth::{hash_token, Auth, AuthSettings};
use paapeos_web::{router, AppState, ServerSettings};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";
const SECRET: &str = "s3cr3t-value-of-the-cli-test";

/// Serves a lab; with `pool`, the machine pool is on and returned.
async fn serve(pool: bool) -> (String, Option<Arc<Pool>>) {
    let raw = format!(
        "mode = \"token\"\n\
         [[tokens]]\nname = \"laptop\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n",
        hash_token(OPERATOR),
        hash_token(VIEWER)
    );
    let auth: AuthSettings = toml::from_str(&raw).unwrap();
    let store = Arc::new(MemoryStore::default());
    let mut service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(500))
        .with_audit(store.clone());
    let mut handle = None;
    if pool {
        let mut settings = PoolSettings {
            enabled: true,
            ..PoolSettings::default()
        };
        settings.profiles.insert(
            "build".into(),
            Profile {
                commands: vec!["make".into()],
                ..Profile::default()
            },
        );
        let clock = Arc::new(ManualClock::new(now_unix()));
        let pool = Arc::new(
            Pool::new(store.clone(), store.clone(), clock, settings)
                .with_bundles(Arc::new(MemoryBundles::default())),
        );
        service = service.with_pool(pool.clone());
        handle = Some(pool);
    }
    let app = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&auth).unwrap(),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{address}"), handle)
}

fn scratch(files: &tempfile::TempDir, name: &str) -> PathBuf {
    let dir = files
        .path()
        .join(format!("paapeos-cli-pool-{}-{name}", std::process::id()));
    dir.join("config.toml")
}

/// Runs `paapeos --url <url> --token <token> <args>`, and returns what it
/// printed, or its error.
async fn run(url: &str, token: &str, args: &[&str], config: &Path) -> Result<String, CliError> {
    let line = ["paapeos", "--url", url, "--token", token]
        .into_iter()
        .chain(args.iter().copied());
    let cli = Cli::try_parse_from(line).expect("arguments parse");
    let file = UserConfig::load(config).unwrap();
    let settings = Settings::combine(
        &cli.global,
        file,
        config.to_path_buf(),
        &Environment::default(),
    );
    let mut out = Vec::new();
    execute(&cli, &settings, &mut out).await?;
    Ok(String::from_utf8(out).unwrap())
}

fn registration(name: &str) -> Registration {
    let mut registration = Registration::new(
        name,
        &format!("identity-of-{name}-000000"),
        Arch::Amd64,
        Os::Linux,
        4,
        8 << 30,
        vec![RunnerKind::Process],
    );
    registration.disk_bytes = 100 << 30;
    registration
}

/// A machine's agent, made of the client's agent calls.
struct Agent {
    client: Client,
    incarnation: u64,
    seq: u64,
}

impl Agent {
    /// Joins with the token in what `paapeos pool enroll` printed.
    async fn join(url: &str, printed: &str, name: &str) -> Agent {
        let token = printed
            .split_whitespace()
            .find_map(|word| word.strip_prefix("PAAPEOS_ENROLMENT_TOKEN="))
            .expect("the join command carries the token")
            .to_string();
        let anonymous = Client::new(ClientConfig::new(url).unwrap()).unwrap();
        let joined = anonymous
            .pool_join(&JoinRequest {
                token,
                registration: registration(name),
                credential: None,
            })
            .await
            .unwrap();
        let client = Client::new(
            ClientConfig::new(url)
                .unwrap()
                .with_token(joined.credential),
        )
        .unwrap();
        let session = client
            .pool_session(&SessionRequest {
                registration: registration(name),
            })
            .await
            .unwrap();
        let mut agent = Agent {
            client,
            incarnation: session.incarnation,
            seq: 0,
        };
        agent.beat().await;
        agent
    }

    async fn beat(&mut self) {
        self.seq += 1;
        let request = HeartbeatRequest {
            incarnation: self.incarnation,
            sample: Sample {
                seq: self.seq,
                received_unix: 0,
                cpu_free_millis: 3000,
                memory_free_bytes: 6 << 30,
                disk_free_bytes: 80 << 30,
                usage: Vec::new(),
                interfaces: Vec::new(),
                power: None,
            },
            held: Vec::new(),
            packages: None,
            maintenance: None,
            network: None,
        };
        self.client.pool_heartbeat(&request).await.unwrap();
    }

    /// Takes the next attempt, if the scheduler placed one here, runs it
    /// with `lines` of output, and reports `outcome`.
    async fn work(&self, lines: &[(LogStream, &str)], outcome: Outcome) -> bool {
        let request = WorkRequest {
            incarnation: self.incarnation,
            wait_seconds: 0,
        };
        let Some(dispatch) = self.client.pool_work(&request).await.unwrap().work else {
            return false;
        };
        let attempt = dispatch.attempt;
        let started = self
            .client
            .pool_start(&StartRequest { attempt })
            .await
            .unwrap();
        assert!(started.run);
        let pieces = lines
            .iter()
            .enumerate()
            .map(|(seq, (stream, text))| LogPiece {
                seq: seq as u64 + 1,
                stream: *stream,
                text: (*text).to_string(),
            })
            .collect();
        self.client
            .pool_logs(&LogsRequest { attempt, pieces })
            .await
            .unwrap();
        self.client
            .pool_report(&ReportRequest { attempt, outcome })
            .await
            .unwrap();
        true
    }
}

#[tokio::test]
async fn an_operator_adds_lists_and_removes_a_bundle() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-pool-").unwrap();
    let (url, _pool) = serve(true).await;
    let config = scratch(&files, "bundles");
    let dir = config.parent().unwrap();
    std::fs::create_dir_all(dir).unwrap();
    // Two pieces and a bit.
    let file = dir.join("sources.tar");
    std::fs::write(&file, vec![7u8; (2 << 20) + 5]).unwrap();
    let file = file.to_str().unwrap();

    let empty = run(&url, VIEWER, &["pool", "bundles"], &config)
        .await
        .unwrap();
    assert!(empty.contains("keeps no bundle"), "{empty}");
    let add = ["--json", "pool", "bundles", "add", file];
    let refused = run(&url, VIEWER, &add, &config).await;
    assert!(refused.is_err(), "{refused:?}");
    let printed = run(&url, OPERATOR, &add, &config).await.unwrap();
    let bundle: Value = serde_json::from_str(&printed).unwrap();
    assert_eq!(bundle["bytes"], (2 << 20) + 5, "{printed}");
    assert_eq!(bundle["complete"], true, "{printed}");
    // Sent again, it is already there.
    let again = run(&url, OPERATOR, &add, &config).await.unwrap();
    assert!(again.contains("\"complete\": true"), "{again}");
    let digest = bundle["digest"].as_str().unwrap().to_string();
    let list = run(&url, VIEWER, &["pool", "bundles"], &config)
        .await
        .unwrap();
    assert!(list.contains(&digest), "{list}");
    let remove = ["pool", "bundles", "rm", &digest, "--yes"];
    let removed = run(&url, OPERATOR, &remove, &config).await.unwrap();
    assert!(removed.contains("removed"), "{removed}");
    let list = run(&url, VIEWER, &["--json", "pool", "bundles"], &config)
        .await
        .unwrap();
    let list: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(list["bundles"], serde_json::json!([]));
}

#[tokio::test]
async fn a_pool_that_is_off_says_so_and_refuses_changes() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-pool-").unwrap();
    let (url, _) = serve(false).await;
    let config = scratch(&files, "off");
    for args in [&["pool"][..], &["pool", "machines"], &["tasks", "list"]] {
        let out = run(&url, VIEWER, args, &config).await.unwrap();
        assert!(out.contains("○ The machine pool is off"), "{args:?}: {out}");
        assert!(out.contains("enabled = true"), "{out}");
    }
    let json = run(&url, VIEWER, &["pool", "machines", "--json"], &config)
        .await
        .unwrap();
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["enabled"], false);
    let refused = run(&url, OPERATOR, &["pool", "enroll"], &config)
        .await
        .unwrap_err();
    assert_eq!(refused.exit_code(), 6, "{refused}");
    assert!(refused.to_string().contains("disabled"), "{refused}");
}

#[tokio::test]
async fn an_operator_enrolls_a_machine_and_a_task_runs_on_it() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-pool-").unwrap();
    let (url, pool) = serve(true).await;
    let pool = pool.unwrap();
    let config = scratch(&files, "flow");

    // Enrolling prints the one line to paste on the new machine.
    let printed = run(
        &url,
        OPERATOR,
        &["pool", "enroll", "--ttl", "30m", "--note", "attic"],
        &config,
    )
    .await
    .unwrap();
    assert!(
        printed.contains("PAAPEOS_ENROLMENT_TOKEN=paapeos_enrol_")
            && printed.contains(&format!("paapeos-agent join --url {url} &&")),
        "{printed}"
    );
    assert!(printed.contains("&& paapeos-agent run"), "{printed}");
    assert!(printed.contains("plain HTTP"), "{printed}");
    let mut agent = Agent::join(&url, &printed, "builder").await;
    let json = run(&url, OPERATOR, &["pool", "enroll", "--json"], &config)
        .await
        .unwrap();
    let json: Value = serde_json::from_str(&json).unwrap();
    assert!(json["join"]
        .as_str()
        .unwrap()
        .ends_with("&& paapeos-agent run"));
    assert!(json["token"].as_str().is_some() && json["expires_at"].as_str().is_some());
    let viewer = run(&url, VIEWER, &["pool", "enroll"], &config)
        .await
        .unwrap_err();
    assert_eq!(viewer.exit_code(), 3, "{viewer}");

    // Every reader sees it, its load and what is free.
    let machines = run(&url, VIEWER, &["pool", "machines"], &config)
        .await
        .unwrap();
    assert!(machines.contains("builder"), "{machines}");
    assert!(machines.contains("● Online"), "{machines}");
    assert!(
        machines.contains("25%"),
        "a quarter of the CPU in use: {machines}"
    );
    assert!(machines.contains("linux/amd64"), "{machines}");
    let json = run(&url, VIEWER, &["pool", "machines", "--json"], &config)
        .await
        .unwrap();
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["machines"][0]["name"], "builder");
    let id = json["machines"][0]["id"].as_u64().unwrap().to_string();

    // Labels: an operator's, merged with the ones it already has.
    let labelled = run(
        &url,
        OPERATOR,
        &["pool", "label", &id, "trust=builds", "zone=attic"],
        &config,
    )
    .await
    .unwrap();
    assert!(labelled.contains("trust=builds, zone=attic"), "{labelled}");
    let labelled = run(&url, OPERATOR, &["pool", "label", &id, "zone-"], &config)
        .await
        .unwrap();
    assert!(labelled.contains("labels: trust=builds"), "{labelled}");
    let shown = run(&url, VIEWER, &["pool", "show", &id], &config)
        .await
        .unwrap();
    assert!(shown.contains("Runners"), "{shown}");
    assert!(shown.contains("an operator"), "{shown}");
    assert!(shown.contains("Load sample #1"), "{shown}");

    // A task from the command line, and one with a sensitive value.
    let submitted = run(
        &url,
        OPERATOR,
        &[
            "tasks",
            "run",
            "--profile",
            "build",
            "--cpu",
            "1",
            "--memory",
            "1G",
            "--label",
            "trust=builds",
            "--",
            "make",
            "all",
        ],
        &config,
    )
    .await
    .unwrap();
    assert!(
        submitted.contains("Task 1 (make) submitted: Queued"),
        "{submitted}"
    );
    assert!(
        submitted.contains("paapeos tasks logs 1 --follow"),
        "{submitted}"
    );
    let mut spec = ProcessSpec::new("make");
    spec.args = vec!["release".into()];
    spec.env = vec![EnvVar::sensitive("API_TOKEN", SECRET)];
    let operator = Client::new(ClientConfig::new(&url).unwrap().with_token(OPERATOR)).unwrap();
    operator
        .submit_task(&TaskRequest::new(
            "release",
            "build",
            "build",
            TaskSpec::Process(spec),
        ))
        .await
        .unwrap();
    let viewer = run(
        &url,
        VIEWER,
        &["tasks", "run", "--profile", "build", "--", "make"],
        &config,
    )
    .await
    .unwrap_err();
    assert_eq!(viewer.exit_code(), 3, "{viewer}");
    let refused = run(
        &url,
        OPERATOR,
        &["tasks", "run", "--profile", "build", "--", "rm", "-rf", "/"],
        &config,
    )
    .await
    .unwrap_err();
    assert_eq!(
        refused.exit_code(),
        3,
        "the profile allows make only: {refused}"
    );

    // The scheduler places both on the only machine; it runs them.
    let secret_line = format!("using {SECRET}\n");
    let output = [
        (LogStream::Agent, "inputs checked\n"),
        (LogStream::Stdout, "building 1 of 2\n"),
        (LogStream::Stderr, secret_line.as_str()),
    ];
    for _ in 0..2 {
        pool.tick().await.unwrap();
        assert!(
            agent
                .work(&output, Outcome::Succeeded { exit_code: Some(0) })
                .await
        );
    }
    agent.beat().await;

    let list = run(&url, VIEWER, &["tasks", "list"], &config)
        .await
        .unwrap();
    assert!(list.contains("release"), "{list}");
    assert!(list.contains("● Succeeded"), "{list}");
    let active = run(&url, VIEWER, &["tasks", "list", "--active"], &config)
        .await
        .unwrap();
    assert!(active.contains("No task is running or waiting"), "{active}");
    let summary = run(&url, VIEWER, &["pool"], &config).await.unwrap();
    assert!(summary.contains("1 of 1 machines take work"), "{summary}");

    let shown = run(&url, VIEWER, &["tasks", "show", "2"], &config)
        .await
        .unwrap();
    assert!(shown.contains("Runs make release"), "{shown}");
    assert!(shown.contains("API_TOKEN=[redacted]"), "{shown}");
    assert!(shown.contains("Scheduler's evaluation"), "{shown}");
    assert!(
        shown.contains("builder"),
        "the attempt names its machine: {shown}"
    );
    assert!(shown.contains("fits"), "{shown}");
    assert!(shown.contains("paapeos tasks logs 2"), "{shown}");
    assert!(!shown.contains(SECRET), "{shown}");
    let logs = run(&url, VIEWER, &["tasks", "logs", "2"], &config)
        .await
        .unwrap();
    assert_eq!(
        logs.lines().take(3).collect::<Vec<_>>(),
        [
            "── attempt 1 ──",
            "[agent] inputs checked",
            "building 1 of 2"
        ],
        "{logs}"
    );
    assert!(!logs.contains(SECRET), "{logs}");
    let followed = run(&url, VIEWER, &["tasks", "logs", "2", "--follow"], &config)
        .await
        .unwrap();
    assert!(
        followed.contains("Task 2 (release): Succeeded"),
        "{followed}"
    );
    let json = run(&url, VIEWER, &["tasks", "logs", "2", "--json"], &config)
        .await
        .unwrap();
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["chunks"].as_array().unwrap().len(), 3);
    assert!(!json.to_string().contains(SECRET));

    // Draining, resuming, removing.
    let drained = run(&url, OPERATOR, &["pool", "drain", &id], &config)
        .await
        .unwrap();
    assert!(drained.contains("builder (#1) is draining"), "{drained}");
    let machines = run(&url, VIEWER, &["pool", "machines"], &config)
        .await
        .unwrap();
    assert!(machines.contains("draining"), "{machines}");
    let resumed = run(&url, OPERATOR, &["pool", "resume", &id], &config)
        .await
        .unwrap();
    assert!(resumed.contains("takes work again"), "{resumed}");
    let removed = run(&url, OPERATOR, &["pool", "remove", &id, "--yes"], &config)
        .await
        .unwrap();
    assert!(removed.contains("Machine #1 removed"), "{removed}");
    let missing = run(&url, VIEWER, &["pool", "show", &id], &config)
        .await
        .unwrap_err();
    assert_eq!(missing.exit_code(), 4, "{missing}");
    let missing = run(&url, VIEWER, &["tasks", "show", "99"], &config)
        .await
        .unwrap_err();
    assert_eq!(missing.exit_code(), 4, "{missing}");
}

#[tokio::test]
async fn following_a_task_prints_its_output_and_exits_with_its_outcome() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-pool-").unwrap();
    let (url, pool) = serve(true).await;
    let pool = pool.unwrap();
    let config = scratch(&files, "follow");
    let printed = run(&url, OPERATOR, &["pool", "enroll"], &config)
        .await
        .unwrap();
    let agent = Agent::join(&url, &printed, "builder").await;
    let machine = tokio::spawn(async move {
        for _ in 0..200 {
            pool.tick().await.unwrap();
            let ran = agent
                .work(
                    &[
                        (LogStream::Stdout, "compiling\n"),
                        (LogStream::Stderr, "error: no rule\n"),
                    ],
                    Outcome::Failed {
                        exit_code: Some(2),
                        reason: "exited with 2".into(),
                    },
                )
                .await;
            if ran {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the task never came");
    });
    let failed = {
        let line = [
            "paapeos",
            "--url",
            &url,
            "--token",
            OPERATOR,
            "tasks",
            "run",
            "--profile",
            "build",
            "-f",
            "--",
            "make",
            "broken",
        ];
        let cli = Cli::try_parse_from(line).unwrap();
        let settings = Settings::combine(
            &cli.global,
            UserConfig::load(&config).unwrap(),
            config.clone(),
            &Environment::default(),
        );
        let mut out = Vec::new();
        let result = execute(&cli, &settings, &mut out).await;
        (result, String::from_utf8(out).unwrap())
    };
    machine.await.unwrap();
    let (result, out) = failed;
    assert_eq!(result.unwrap_err().exit_code(), 6, "{out}");
    assert!(out.contains("Task 1 (make) submitted"), "{out}");
    assert!(
        out.contains("── attempt 1 ──\ncompiling\nerror: no rule\n"),
        "{out}"
    );
    assert!(out.contains("✖ Task 1 (make): Failed"), "{out}");
    assert!(out.contains("exited with 2"), "{out}");

    // A task waiting for an operator: cancel it, and retry is refused.
    run(
        &url,
        OPERATOR,
        &[
            "tasks",
            "run",
            "--profile",
            "build",
            "--os",
            "windows",
            "--",
            "make",
        ],
        &config,
    )
    .await
    .unwrap();
    let cancelled = run(&url, OPERATOR, &["tasks", "cancel", "2", "--yes"], &config)
        .await
        .unwrap();
    assert!(
        cancelled.contains("Task 2 (make): Cancelled"),
        "{cancelled}"
    );
    let retried = run(&url, OPERATOR, &["tasks", "retry", "2", "--yes"], &config)
        .await
        .unwrap_err();
    assert_eq!(retried.exit_code(), 6, "{retried}");
    let json = run(&url, VIEWER, &["tasks", "show", "2", "--json"], &config)
        .await
        .unwrap();
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["task"]["state"], "cancelled");
}
