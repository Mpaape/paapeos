//! Every command against a real paapeOS router with fake providers.

use clap::Parser;
use paapeos_app::{Providers, Service};
use paapeos_cli::args::Cli;
use paapeos_cli::commands::execute;
use paapeos_cli::config::{Environment, Settings, UserConfig};
use paapeos_cli::CliError;
use paapeos_core::async_trait;
use paapeos_core::config::{Actions, Config};
use paapeos_core::model::{App, ClusterNode, Workload, WorkloadKind, WorkloadRef, WorkloadVerb};
use paapeos_core::ports::{ClusterProvider, ProviderResult, Sourced, WorkloadControl};
use paapeos_core::presentation::i18n::I18n;
use paapeos_store::MemoryStore;
use paapeos_web::auth::{hash_token, Auth, AuthSettings};
use paapeos_web::{router, AppState, ServerSettings};
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";

struct Cluster;

#[async_trait]
impl ClusterProvider for Cluster {
    async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>> {
        Ok(Vec::new())
    }
    async fn workloads(&self) -> ProviderResult<Vec<Workload>> {
        Ok(vec![Workload {
            source: "cluster".to_string(),
            scope: "web".into(),
            name: "site".into(),
            kind: WorkloadKind::Service,
            ready: 1,
            desired: 1,
            verbs: vec![
                WorkloadVerb::Restart,
                WorkloadVerb::Diagnose,
                WorkloadVerb::Logs,
            ],
            rollout: None,
        }])
    }
    async fn exposed_apps(&self) -> ProviderResult<Vec<App>> {
        Ok(Vec::new())
    }
}

struct Control;

#[async_trait]
impl WorkloadControl for Control {
    async fn restart(&self, _: WorkloadKind, _: &WorkloadRef) -> ProviderResult<()> {
        Ok(())
    }
}

/// Diagnoses with words that try to drive the terminal.
struct Doctor;

#[async_trait]
impl paapeos_core::ports::WorkloadDiagnostics for Doctor {
    async fn diagnose(
        &self,
        workload: &WorkloadRef,
    ) -> ProviderResult<paapeos_core::workload::Diagnosis> {
        use paapeos_core::workload::{Diagnosis, Instance, Phase, Reason};
        Ok(Diagnosis {
            workload: workload.clone(),
            kind: WorkloadKind::Service,
            instances: vec![Instance {
                name: "site-1".into(),
                machine: Some("node-1".into()),
                phase: Phase::Running,
                ready: false,
                reason: Some(Reason::Image),
                detail: Some("pull failed \u{1b}[2J\u{1b}]0;owned\u{7}".into()),
                restarts: 0,
                last_termination: None,
                started_at: None,
            }],
            events: Vec::new(),
            verbs: vec![WorkloadVerb::Diagnose, WorkloadVerb::Logs],
        })
    }
    async fn logs(
        &self,
        _: &WorkloadRef,
        _: paapeos_core::workload::LogLimits,
    ) -> ProviderResult<Vec<paapeos_core::workload::InstanceLogs>> {
        Ok(vec![paapeos_core::workload::InstanceLogs {
            instance: "site-1".into(),
            lines: vec!["password=hunter2".into()],
            truncated: false,
        }])
    }
}

struct Ready;

#[async_trait]
impl paapeos_app::settings::Prepared for Ready {
    fn notes(&self) -> Vec<String> {
        Vec::new()
    }

    async fn swap(self: Box<Self>) {}
}

struct ApplySettings;

#[async_trait]
impl paapeos_app::settings::Apply for ApplySettings {
    async fn prepare(
        &self,
        _merged: &toml::Table,
    ) -> Result<Box<dyn paapeos_app::settings::Prepared>, String> {
        Ok(Box::new(Ready))
    }

    async fn probe(
        &self,
        _merged: &toml::Table,
        _id: &str,
    ) -> Result<paapeos_app::settings::Probe, String> {
        Err("not configured".into())
    }
}

async fn serve() -> String {
    serve_with_sessions(false).await
}

async fn serve_with_sessions(persistent: bool) -> String {
    let raw = format!(
        "mode = \"token\"\n\
         [[tokens]]\nname = \"laptop\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n",
        hash_token(OPERATOR),
        hash_token(VIEWER)
    );
    let settings: AuthSettings = toml::from_str(&raw).unwrap();
    let providers = Providers {
        cluster: vec![Sourced::new("cluster", Arc::new(Cluster))],
        control: vec![Sourced::new("cluster", Arc::new(Control))],
        diagnostics: vec![Sourced::new("cluster", Arc::new(Doctor))],
        ..Providers::default()
    };
    // A memory store with the requested session policy and
    // the audit log stamped as the server stamps it.
    let store = Arc::new(MemoryStore::default());
    let audit = paapeos_app::audit::stamped(store.clone());
    let service = Service::new(providers, Vec::new(), Duration::from_millis(500))
        .with_actions(Actions {
            restart_namespaces: vec!["web".into()],
            ..Actions::default()
        })
        .with_audit(audit.clone())
        .with_state(store.clone());
    let app = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&settings)
            .unwrap()
            .with_sessions(store.clone(), audit.clone(), persistent)
            .with_credentials(store, audit),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}")
}

async fn serve_settings() -> String {
    let raw = format!(
        "mode = \"token\"\n\
         [[tokens]]\nname = \"laptop\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n",
        hash_token(OPERATOR),
        hash_token(VIEWER)
    );
    let file: toml::Table = toml::from_str(&format!(
        "[comms]\nenabled = true\n[[comms.routes]]\nchannels = [\"mail\"]\n[auth]\n{}",
        raw.replace("[[tokens]]", "[[auth.tokens]]")
    ))
    .unwrap();
    let auth_settings: AuthSettings = toml::from_str(&raw).unwrap();
    let store = Arc::new(MemoryStore::default());
    let audit = paapeos_app::audit::stamped(store.clone());
    let settings = paapeos_app::settings::Settings::new(
        store.clone(),
        audit.clone(),
        file,
        paapeos_core::settings::Policy::default(),
        Arc::new(ApplySettings),
        paapeos_core::settings::Version::empty(),
        None,
    );
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(500))
        .with_audit(audit.clone())
        .with_settings(Arc::new(settings));
    let app = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&auth_settings)
            .unwrap()
            .with_sessions(store.clone(), audit.clone(), false)
            .with_credentials(store, audit),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}")
}

#[tokio::test]
async fn device_invite_and_approval_reach_the_server_from_the_terminal() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    use paapeos_client::{Client, ClientConfig};
    let url = serve_with_sessions(true).await;
    let config = scratch(&files, "enrolment").join("config.toml");
    let client = Client::new(ClientConfig::new(&url).unwrap()).unwrap();
    let code = client.device_code("Terminal").await.unwrap();
    let approve = |yes: bool| {
        let mut args = vec![
            "--url",
            url.as_str(),
            "--token",
            OPERATOR,
            "devices",
            "approve",
            code.user_code.as_str(),
            "--json",
        ];
        if yes {
            args.push("--yes");
        }
        args
    };
    // Off a terminal, nothing is approved blind: it must be asked for.
    // (On a terminal the command would ask, so the check needs none.)
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        let blind = run(&approve(false), &config).await;
        assert!(matches!(blind, Err(CliError::Usage(_))), "{blind:?}");
    }
    let reply = run(&approve(true), &config).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&reply).unwrap()["approved"],
        true
    );

    let mut args = vec![
        "--url",
        url.as_str(),
        "--token",
        OPERATOR,
        "devices",
        "invite",
        "--name",
        "Pocket",
        "--role",
        "viewer",
    ];
    let shown = run(&args, &config).await.unwrap();
    assert!(shown.contains('█') && shown.contains("/device/enrol#"));
    assert!(!shown.contains("?ticket="));
    args.push("--json");
    let raw = run(&args, &config).await.unwrap();
    let link: paapeos_core::session::DeviceInvitation = serde_json::from_str(&raw).unwrap();
    assert!(link.url.starts_with(&url));
    let ticket = link.url.split_once("/device/enrol#").unwrap().1;
    assert_eq!(ticket.len(), 64);
    assert_eq!(link.id.len(), 8);
    assert!(shown.contains("Invitation "));
    assert!(!format!("{link:?}").contains(ticket));
    let credential = client.enrol_device(ticket).await.unwrap();
    assert_eq!(credential.role, paapeos_core::model::Role::Viewer);
    assert!(client.enrol_device(ticket).await.is_err());
    // For a person, without the code their device would show.
    let shown = run(
        &[
            "--url", &url, "--token", OPERATOR, "people", "invite", "laptop",
        ],
        &config,
    )
    .await
    .unwrap();
    assert!(
        shown.contains('█') && shown.contains("/device/enrol#"),
        "{shown}"
    );
    assert!(shown.contains("laptop"), "{shown}");
    let listing = run(
        &["--url", &url, "--token", OPERATOR, "devices", "--json"],
        &config,
    )
    .await
    .unwrap();
    assert!(listing.contains(&credential.session));
    assert!(!listing.contains(ticket));
    run(
        &[
            "--url",
            &url,
            "--token",
            OPERATOR,
            "sessions",
            "revoke",
            &credential.session,
        ],
        &config,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn adding_a_service_never_sends_the_operators_credential_to_it() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve_settings().await;
    // The server is in the configuration, as after `paapeos login`.
    let config = scratch(&files, "service-url").join("config.toml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, format!("url = \"{url}\"\n")).unwrap();
    let service = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", service.local_addr().unwrap());
    let command = async {
        run(
            &[
                "--token",
                OPERATOR,
                "settings",
                "service",
                "wiki",
                "--adapter",
                "web",
                "--url",
                &address,
                "--json",
            ],
            &config,
        )
        .await
        .unwrap_or_else(|error| error.to_string())
    };
    let answer = tokio::select! {
        answer = command => answer,
        _ = service.accept() => panic!("the command called the service with the operator's credential"),
    };
    // The server answered, whatever it made of the service.
    assert!(answer.contains("wiki"), "{answer}");
}

#[tokio::test]
async fn comms_routes_are_changed_from_the_terminal() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve_settings().await;
    let config = scratch(&files, "comms-routes").join("config.toml");
    let ask = |rest: &[&str]| {
        let mut args = vec!["--url", url.as_str(), "--token", OPERATOR];
        args.extend_from_slice(rest);
        args.into_iter().map(str::to_string).collect::<Vec<_>>()
    };
    let go = |args: Vec<String>| {
        let config = config.clone();
        async move {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            run(&args, &config).await
        }
    };
    let routes = || async {
        let shown = go(ask(&["settings", "show", "--json"])).await.unwrap();
        let shown: Value = serde_json::from_str(&shown).unwrap();
        shown.to_string()
    };
    let listed = go(ask(&["comms", "routes"])).await.unwrap();
    assert!(listed.contains("Communications"), "{listed}");

    let set = ["comms", "routes", "set", "--channel", "pager"];
    let set = |more: &[&str]| ask(&[&set[..], more].concat());
    go(set(&["--kind", "alert", "--test"])).await.unwrap();
    assert!(!routes().await.contains("pager"), "a test changes nothing");
    go(set(&["--kind", "alert", "--min-priority", "high"]))
        .await
        .unwrap();
    let saved = routes().await;
    assert!(saved.contains("mail") && saved.contains("pager"), "{saved}");
    assert!(go(set(&["--version", "0"])).await.is_err(), "stale");
    go(ask(&["comms", "routes", "remove", "2", "--yes"]))
        .await
        .unwrap();
    let saved = routes().await;
    assert!(
        saved.contains("mail") && !saved.contains("pager"),
        "{saved}"
    );

    // A part that does not exist is answered with the ones that do.
    let typo = go(ask(&["settings", "open", "coms"])).await;
    assert!(
        matches!(&typo, Err(CliError::Usage(why)) if why.contains("comms")),
        "{typo:?}"
    );
}

#[tokio::test]
async fn settings_history_names_the_changes_in_words() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve_settings().await;
    let config = scratch(&files, "history").join("config.toml");
    run(
        &[
            "--url",
            &url,
            "--token",
            OPERATOR,
            "settings",
            "interface",
            "--default-lang",
            "pt",
        ],
        &config,
    )
    .await
    .unwrap();
    let shown = run(
        &["--url", &url, "--token", OPERATOR, "settings", "history"],
        &config,
    )
    .await
    .unwrap();
    assert!(shown.contains("Language"), "{shown}");
    assert!(!shown.contains("server.default_lang"), "{shown}");
    let raw = run(
        &[
            "--url", &url, "--token", OPERATOR, "settings", "history", "--json",
        ],
        &config,
    )
    .await
    .unwrap();
    let raw: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(raw["versions"][0]["keys"][0], "server.default_lang");
}

#[tokio::test]
async fn code_opens_a_tab_with_a_filter() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve().await;
    let config = scratch(&files, "code-tab").join("config.toml");
    let raw = run(
        &[
            "--url",
            &url,
            "--token",
            OPERATOR,
            "code",
            "--tab",
            "repositories",
            "--filter",
            "notes",
            "--json",
        ],
        &config,
    )
    .await
    .unwrap();
    let screen: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(screen["title"], "Repositories");
    assert!(screen["blocks"].is_array(), "{screen}");
}

#[tokio::test]
async fn explicit_versions_refuse_stale_settings_and_people_changes() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve_settings().await;
    let config = scratch(&files, "versions").join("config.toml");
    run(
        &[
            "--url",
            &url,
            "--token",
            OPERATOR,
            "settings",
            "interface",
            "--default-lang",
            "pt",
            "--version",
            "0",
        ],
        &config,
    )
    .await
    .unwrap();
    let stale = run(
        &[
            "--url",
            &url,
            "--token",
            OPERATOR,
            "settings",
            "interface",
            "--default-lang",
            "en",
            "--version",
            "0",
        ],
        &config,
    )
    .await
    .unwrap_err();
    let message = stale.to_string();
    assert!(
        message.contains("version") || message.contains("conflict"),
        "{message}"
    );
    run(
        &[
            "--url",
            &url,
            "--token",
            OPERATOR,
            "settings",
            "interface",
            "--default-lang",
            "en",
            "--version",
            "1",
        ],
        &config,
    )
    .await
    .unwrap();
    run(
        &[
            "--url",
            &url,
            "--token",
            OPERATOR,
            "people",
            "add",
            "ana",
            "--role",
            "member",
            "--version",
            "2",
        ],
        &config,
    )
    .await
    .unwrap();
    let stale = run(
        &[
            "--url",
            &url,
            "--token",
            OPERATOR,
            "people",
            "rename",
            "ana",
            "Ana",
            "--version",
            "1",
        ],
        &config,
    )
    .await
    .unwrap_err();
    assert!(stale.to_string().contains("version"), "{stale}");
    // The convenience default still reads the current version before acting.
    run(
        &[
            "--url", &url, "--token", OPERATOR, "people", "rename", "ana", "Ana",
        ],
        &config,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn the_accounts_of_a_person_are_given_replaced_and_taken_away() {
    let url = serve_settings().await;
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let config = scratch(&files, "accounts").join("config.toml");
    let paapeos = |args: &'static [&'static str]| {
        let (url, config) = (url.clone(), config.clone());
        async move {
            let all = [&["--url", &url, "--token", OPERATOR, "--json"][..], args].concat();
            run(&all, &config).await
        }
    };
    let added = paapeos(&[
        "people",
        "add",
        "ana",
        "--role",
        "member",
        "--account",
        "Ana@Example.com",
        "--account",
        "ana@example.org",
    ])
    .await
    .unwrap();
    assert!(added.contains("ana@example.com"), "{added}");
    assert!(added.contains("ana@example.org"), "{added}");
    let one = paapeos(&["people", "accounts", "ana", "ana@example.net"])
        .await
        .unwrap();
    let new = |text: &str| {
        let value: serde_json::Value = serde_json::from_str(text).unwrap();
        value["result"]["changes"][0]["new"].to_string()
    };
    assert!(new(&one).contains("ana@example.net"), "{one}");
    assert!(!new(&one).contains("ana@example.org"), "{one}");
    let none = paapeos(&["people", "accounts", "ana"]).await.unwrap();
    assert!(new(&none).contains("member"), "{none}");
    assert!(!new(&none).contains('@'), "{none}");
    // An address is not both set and unlinked.
    let both = [
        "paapeos", "people", "accounts", "ana", "a@b", "--unlink", "a@b",
    ];
    assert!(Cli::read(both).is_err());
}

fn scratch(files: &tempfile::TempDir, name: &str) -> PathBuf {
    let dir = files
        .path()
        .join(format!("paapeos-cli-it-{}-{name}", std::process::id()));
    dir
}

/// Runs `paapeos <args>` with no configuration file, and returns what it
/// printed, or its error.
async fn run(args: &[&str], config: &Path) -> Result<String, CliError> {
    let mut out = Vec::new();
    run_into(args, config, &mut out).await?;
    Ok(String::from_utf8(out).unwrap())
}

/// Runs `paapeos <args>` and writes what it prints to `out` as it goes.
async fn run_into(args: &[&str], config: &Path, out: &mut dyn Write) -> Result<(), CliError> {
    let cli =
        Cli::read(std::iter::once("paapeos").chain(args.iter().copied())).expect("arguments parse");
    let file = UserConfig::load(config).unwrap();
    let settings = Settings::combine(
        &cli.global,
        file,
        config.to_path_buf(),
        &Environment::default(),
    );
    execute(&cli, &settings, out).await
}

/// What a command printed so far, readable from another task while it
/// runs.
#[derive(Clone, Default)]
struct Printed(Arc<Mutex<Vec<u8>>>);

impl Printed {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }

    /// The user code in the approval link the command printed, once it
    /// did.
    fn user_code(&self) -> Option<String> {
        let text = self.text();
        let (_, after) = text.split_once("?code=")?;
        let code: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        (code.len() == 9).then_some(code)
    }

    /// The verification code the command printed, once it did.
    fn verification(&self) -> Option<String> {
        let text = self.text();
        let (_, after) = text.split_once("Verification code: ")?;
        let (code, _) = after.split_once('\n')?;
        Some(code.trim().replace(' ', ""))
    }
}

impl Write for Printed {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// One HTTP/1.1 exchange on a connection of its own, as a browser would
/// make it: the status, the first `Set-Cookie` up to its attributes, and
/// the body.
async fn browser(
    url: &str,
    method: &str,
    path: &str,
    cookie: Option<&str>,
    form: &str,
) -> (u16, Option<String>, String) {
    let host = url.trim_start_matches("http://");
    let mut stream = tokio::net::TcpStream::connect(host).await.unwrap();
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nhost: {host}\r\nconnection: close\r\n\
         user-agent: Mozilla/5.0 (Android 14; Mobile) Firefox/133.0\r\n\
         content-type: application/x-www-form-urlencoded\r\ncontent-length: {}\r\n",
        form.len()
    );
    if let Some(cookie) = cookie {
        request.push_str(&format!("cookie: {cookie}\r\n"));
    }
    request.push_str("\r\n");
    request.push_str(form);
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.unwrap();
    let answer = String::from_utf8(answer).unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let cookie = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("set-cookie").then_some(value)
        })
        .and_then(|value| value.trim().split(';').next())
        .map(str::to_string);
    (status, cookie, body.to_string())
}

/// A person signs in with `token` in a browser and decides on the device
/// showing `user_code`, with the verification code it `shows`; the status of
/// the decision.
async fn decide_in_a_browser(
    url: &str,
    token: &str,
    user_code: &str,
    shows: &str,
    decision: &str,
) -> u16 {
    let (signed_in, cookie, _) = browser(
        url,
        "POST",
        "/login",
        None,
        &format!("token={token}&next=%2F"),
    )
    .await;
    assert_eq!(signed_in, 303);
    let cookie = cookie.expect("a session cookie");
    let (_, _, page) = browser(
        url,
        "GET",
        &format!("/device?code={user_code}"),
        Some(&cookie),
        "",
    )
    .await;
    let marker = "name=\"csrf\" value=\"";
    let start = page.find(marker).expect("the approval form") + marker.len();
    let csrf = &page[start..start + 64];
    let (status, _, _) = browser(
        url,
        "POST",
        "/device",
        Some(&cookie),
        &format!("code={user_code}&role=viewer&typed={shows}&decision={decision}&csrf={csrf}"),
    )
    .await;
    status
}

/// Runs `paapeos login --device` while a person decides on another
/// device, as soon as the code is printed.
async fn login_by_device(
    url: &str,
    config: &Path,
    decision: &'static str,
) -> (Result<(), CliError>, String, u16) {
    login_by_device_with(url, config, decision, None).await
}

/// [`login_by_device`], with `--ca-cert`.
async fn login_by_device_with(
    url: &str,
    config: &Path,
    decision: &'static str,
    authority: Option<&Path>,
) -> (Result<(), CliError>, String, u16) {
    let printed = Printed::default();
    let person = {
        let printed = printed.clone();
        let url = url.to_string();
        tokio::spawn(async move {
            let (code, shows) = loop {
                if let Some(both) = printed.user_code().zip(printed.verification()) {
                    break both;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            };
            decide_in_a_browser(&url, OPERATOR, &code, &shows, decision).await
        })
    };
    let mut out = printed.clone();
    let mut args = vec!["--url", url, "login", "--device"];
    if let Some(path) = authority {
        args.extend(["--ca-cert", path.to_str().unwrap()]);
    }
    let result = run_into(&args, config, &mut out).await;
    let decided = person.await.unwrap();
    (result, printed.text(), decided)
}

#[tokio::test]
async fn module_commands_draw_screens_and_json_is_the_api_answer() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve().await;
    let config = scratch(&files, "modules").join("config.toml");
    let base = ["--url", url.as_str(), "--token", VIEWER];

    let status = run(&[&base[..], &["status"]].concat(), &config)
        .await
        .unwrap();
    assert!(status.starts_with("Overview\n"), "{status}");
    assert!(!status.contains('\x1b'), "no colour in a pipe");

    let infra = run(&[&base[..], &["infra"]].concat(), &config)
        .await
        .unwrap();
    assert!(infra.contains("web"), "{infra}");

    // The schema is the server's, checked by feature first (ADR 21).
    let schema = run(&[&base[..], &["schema"]].concat(), &config)
        .await
        .unwrap();
    let schema: Value = serde_json::from_str(&schema).unwrap();
    assert!(schema["$defs"]["Block"].is_object(), "{schema}");

    let json = run(&[&base[..], &["infra", "--json"]].concat(), &config)
        .await
        .unwrap();
    let value: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["workloads"]["state"], "ready");

    let screen = run(&[&base[..], &["ui", "storage", "--json"]].concat(), &config)
        .await
        .unwrap();
    let value: Value = serde_json::from_str(&screen).unwrap();
    assert_eq!(value["module"], "storage");

    let pt = run(&[&base[..], &["status", "--lang", "pt"]].concat(), &config)
        .await
        .unwrap();
    assert!(pt.starts_with("Visão geral\n"), "{pt}");

    for command in [
        "apps",
        "storage",
        "monitoring",
        "media",
        "code",
        "ml",
        "vault",
        "agents",
        "dns",
        "services",
        "inventory",
        "adapters",
        "context",
        "alerts",
        "audit",
        "whoami",
        "routes",
        "version",
        "ping",
    ] {
        run(&[&base[..], &[command]].concat(), &config)
            .await
            .unwrap_or_else(|e| panic!("{command}: {e}"));
        let json = run(&[&base[..], &[command, "--json"]].concat(), &config)
            .await
            .unwrap_or_else(|e| panic!("{command} --json: {e}"));
        serde_json::from_str::<Value>(&json).unwrap_or_else(|e| panic!("{command}: {e}"));
    }
}

#[tokio::test]
async fn a_report_that_waits_is_sent_to_the_server_once_the_person_says_so() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    use paapeos_client::reports::{Shelf, Trail};
    use paapeos_client::{Client, ClientConfig};
    let url = serve().await;
    let home = scratch(&files, "report");
    let config = home.join("config.toml");
    let shelf = Shelf::new(home.join("state"));
    let trail = Trail::default();
    trail.visit("media");
    let app = paapeos_cli::failure::this_app();
    let mut report = app.report("media", "C-APP-000".into(), &trail);
    report.ended = Some("paapeos-cli/src/tui/app.rs:7".into());
    shelf.keep(&report).unwrap();

    let state = home.join("state").display().to_string();
    let args = [
        "--url",
        &url,
        "--token",
        VIEWER,
        "--state-dir",
        &state,
        "report",
    ];
    let note = [
        "--yes",
        "--note",
        "it closed, see https://media.example.org",
    ];
    let said = run(&[&args[..], &note].concat(), &config).await.unwrap();
    for line in [
        "Ended at: paapeos-cli/src/tui/app.rs:7",
        "Note: it closed, see [removed]",
        "● Sent to your server. C-APP-000@media",
    ] {
        assert!(said.contains(line), "{line} in {said}");
    }
    let said = run(&args, &config).await.unwrap();
    assert!(said.contains("No report is waiting"), "{said}");

    let operator = ClientConfig::new(&url).unwrap().with_token(OPERATOR);
    let client = Client::new(operator).unwrap();
    let groups = client.get_json("api/v1/reports").await.unwrap();
    assert_eq!(groups["groups"][0]["key"], "C-APP-000@media");
    assert_eq!(groups["groups"][0]["client"], "terminal");
    assert_eq!(
        groups["groups"][0]["ended"][0],
        "paapeos-cli/src/tui/app.rs:7"
    );
}

#[tokio::test]
async fn errors_carry_their_exit_codes() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve().await;
    let config = scratch(&files, "errors").join("config.toml");
    let anonymous = run(&["--url", &url, "infra"], &config).await.unwrap_err();
    assert_eq!(anonymous.exit_code(), 3);
    let missing = run(
        &["--url", &url, "--token", VIEWER, "history", "nope"],
        &config,
    )
    .await
    .unwrap_err();
    assert_eq!(missing.exit_code(), 4);
    let nowhere = run(&["status"], &config).await.unwrap_err();
    assert_eq!(nowhere.exit_code(), 2, "no server configured");
    let refused = run(
        &[
            "--url",
            &url,
            "--token",
            VIEWER,
            "restart",
            "web/deployment/site",
            "--yes",
        ],
        &config,
    )
    .await
    .unwrap_err();
    assert_eq!(refused.exit_code(), 6);
}

#[tokio::test]
async fn an_operator_restarts_and_the_audit_log_shows_it() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve().await;
    let config = scratch(&files, "restart").join("config.toml");
    let base = ["--url", url.as_str(), "--token", OPERATOR];
    let done = run(
        &[
            &base[..],
            &["restart", "web/deployment/site", "--yes", "--json"],
        ]
        .concat(),
        &config,
    )
    .await
    .unwrap();
    let value: Value = serde_json::from_str(&done).unwrap();
    assert_eq!(value["status"], 200);
    assert_eq!(value["event"]["outcome"]["result"], "succeeded");
    let audit = run(&[&base[..], &["audit"]].concat(), &config)
        .await
        .unwrap();
    assert!(audit.contains("service cluster/web/site"), "{audit}");
    assert!(audit.contains("● Done"), "{audit}");
}

#[tokio::test]
async fn call_lists_tools_and_bridges_to_them() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve().await;
    let config = scratch(&files, "call").join("config.toml");
    let base = ["--url", url.as_str(), "--token", OPERATOR];
    let list = run(&[&base[..], &["call"]].concat(), &config)
        .await
        .unwrap();
    assert!(list.contains("lab_context"), "{list}");
    assert!(list.contains("▲ restart_workload"), "{list}");
    let infra = run(&[&base[..], &["call", "infra", "--json"]].concat(), &config)
        .await
        .unwrap();
    let value: Value = serde_json::from_str(&infra).unwrap();
    assert_eq!(value["is_error"], false);
    assert!(value["structured"]["workloads"].is_object());
    let bad = run(&[&base[..], &["call", "infra", "[1]"]].concat(), &config)
        .await
        .unwrap_err();
    assert_eq!(bad.exit_code(), 2);
}

#[tokio::test]
async fn login_checks_the_token_and_saves_it_privately() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve().await;
    let dir = scratch(&files, "login");
    let config = dir.join("paapeos").join("config.toml");
    let wrong = run(
        &[
            "--url",
            &url,
            "--token",
            "paapeos_wrong-0000000000000000",
            "login",
        ],
        &config,
    )
    .await
    .unwrap_err();
    assert_eq!(wrong.exit_code(), 3);
    assert!(!config.exists(), "nothing written for a wrong token");

    let saved = run(&["--url", &url, "--token", VIEWER, "login"], &config)
        .await
        .unwrap();
    assert!(saved.contains("tv (viewer)"), "{saved}");
    let file = UserConfig::load(&config).unwrap();
    assert_eq!(file.url.as_deref(), Some(url.as_str()));
    assert_eq!(file.token.as_deref(), Some(VIEWER));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&config).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // With the file alone, commands find the server and the token.
    let me = run(&["whoami", "--json"], &config).await.unwrap();
    let value: Value = serde_json::from_str(&me).unwrap();
    assert_eq!(value["name"], "tv");

    run(&["logout"], &config).await.unwrap();
    let file = UserConfig::load(&config).unwrap();
    assert!(file.token.is_none());
    assert_eq!(file.url.as_deref(), Some(url.as_str()));

    // The authority of a house of one's own is kept beside the address, both
    // by a token and by an approval from another device.
    let authority = authority_file(&dir);
    let with_it = ["--url", &url, "--ca-cert", authority.to_str().unwrap()];
    run(
        &[&with_it[..], &["--token", VIEWER, "login"]].concat(),
        &config,
    )
    .await
    .unwrap();
    assert_eq!(
        UserConfig::load(&config).unwrap().ca_cert,
        Some(authority.clone())
    );
}

/// A certificate authority of one's own, in a PEM file of `dir`.
fn authority_file(dir: &Path) -> PathBuf {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(Vec::new()).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let path = dir.join("authority.pem");
    std::fs::write(&path, params.self_signed(&key).unwrap().pem()).unwrap();
    path
}

#[tokio::test]
async fn login_with_a_token_command_saves_the_command() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve().await;
    let dir = scratch(&files, "login-cmd");
    let config = dir.join("config.toml");
    let command = format!("echo {VIEWER}");
    run(&["--url", &url, "--token-cmd", &command, "login"], &config)
        .await
        .unwrap();
    let file = UserConfig::load(&config).unwrap();
    assert_eq!(file.token_cmd.as_deref(), Some(command.as_str()));
    assert!(file.token.is_none());
}

#[tokio::test]
async fn completions_are_generated_for_every_shell() {
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let cli = Cli::try_parse_from(["paapeos", "completions", shell]).unwrap();
        let mut out = Vec::new();
        paapeos_cli::commands::run(&cli, &mut out).await.unwrap();
        let script = String::from_utf8(out).unwrap();
        assert!(script.contains("restart"), "{shell}");
    }
}

#[tokio::test]
async fn every_command_has_a_manual_page() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let dir = scratch(&files, "man").join("pages");
    let path = dir.to_str().unwrap();
    let cli = Cli::try_parse_from(["paapeos", "man", path]).unwrap();
    paapeos_cli::commands::run(&cli, &mut Vec::new())
        .await
        .unwrap();
    for page in ["paapeos.1", "paapeos-status.1", "paapeos-pool-enroll.1"] {
        let text = std::fs::read_to_string(dir.join(page)).unwrap();
        assert!(text.contains(".SH SYNOPSIS"), "{page}");
    }
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn login_by_device_saves_the_credential_another_device_approved() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve().await;
    let dir = scratch(&files, "login-device");
    let config = dir.join("config.toml");
    std::fs::create_dir_all(&dir).unwrap();
    // The authority given by the flag, as for a house with one of its own.
    let authority = authority_file(&dir);
    let (result, printed, decided) =
        login_by_device_with(&url, &config, "approve", Some(&authority)).await;
    result.unwrap();
    assert_eq!(decided, 200);
    assert_eq!(UserConfig::load(&config).unwrap().ca_cert, Some(authority));
    assert!(printed.contains(&format!("{url}/device")), "{printed}");
    // The program acts as an actor of its own, under its approver (ADR 22).
    assert!(printed.contains("as laptop/program-"), "{printed}");
    assert!(printed.contains(" (viewer)"), "{printed}");
    let file = UserConfig::load(&config).unwrap();
    assert_eq!(file.url.as_deref(), Some(url.as_str()));
    let credential = file.token.expect("the credential is saved");
    assert!(credential.starts_with("paapeos_device_"));
    assert!(
        !printed.contains(&credential),
        "the credential is never printed"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&config).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // With the file alone, commands act as a program of the approver's,
    // an actor of its own (ADR 22), with the role granted.
    let me: Value =
        serde_json::from_str(&run(&["whoami", "--json"], &config).await.unwrap()).unwrap();
    assert!(
        me["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("laptop/program-")),
        "{me}"
    );
    assert_eq!(me["role"].as_str(), Some("viewer"));
    let list = run(&["sessions", "list"], &config).await.unwrap();
    assert!(list.contains("laptop/program-"), "{list}");
    assert!(list.contains(" · viewer"), "{list}");
    assert!(list.contains("in memory"), "{list}");
    let value: Value =
        serde_json::from_str(&run(&["sessions", "list", "--json"], &config).await.unwrap())
            .unwrap();
    assert_eq!(value["persistent"], false);
    let sessions = value["sessions"]["data"].as_array().unwrap();
    let mine = sessions
        .iter()
        .find(|session| session["current"] == true)
        .expect("this device");
    assert_eq!(mine["kind"], "device");
    let id = mine["id"].as_str().unwrap().to_string();
    assert!(!value.to_string().contains(&credential));

    // A viewer may not revoke another token's device; an operator may.
    let elsewhere = dir.join("elsewhere.toml");
    let hidden = run(
        &["--url", &url, "--token", VIEWER, "sessions", "revoke", &id],
        &elsewhere,
    )
    .await
    .unwrap_err();
    assert_eq!(hidden.exit_code(), 4);
    let revoked = run(
        &[
            "--url", &url, "--token", OPERATOR, "sessions", "revoke", &id,
        ],
        &elsewhere,
    )
    .await
    .unwrap();
    assert!(revoked.contains(&id), "{revoked}");
    let gone = run(&["whoami"], &config).await.unwrap_err();
    assert_eq!(gone.exit_code(), 3, "the credential no longer works");
    let again = run(
        &[
            "--url", &url, "--token", OPERATOR, "sessions", "revoke", &id,
        ],
        &elsewhere,
    )
    .await
    .unwrap_err();
    assert_eq!(again.exit_code(), 4);
}

#[tokio::test]
async fn logout_revokes_the_device_credential_on_the_server() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve().await;
    let dir = scratch(&files, "logout-device");
    let config = dir.join("config.toml");
    let (result, _, _) = login_by_device(&url, &config, "approve").await;
    result.unwrap();
    let credential = UserConfig::load(&config).unwrap().token.unwrap();
    // A copy of the file, as a backup would keep it.
    let copy = dir.join("backup.toml");
    std::fs::copy(&config, &copy).unwrap();
    run(&["logout"], &config).await.unwrap();
    assert!(UserConfig::load(&config).unwrap().token.is_none());
    let stale = run(&["whoami"], &copy).await.unwrap_err();
    assert_eq!(stale.exit_code(), 3, "the copy no longer works");
    let direct = run(
        &["--url", &url, "--token", &credential, "whoami"],
        &dir.join("x.toml"),
    )
    .await
    .unwrap_err();
    assert_eq!(direct.exit_code(), 3);

    // A new sign-in on this device ends the credential it replaces.
    let (result, _, _) = login_by_device(&url, &config, "approve").await;
    result.unwrap();
    std::fs::copy(&config, &copy).unwrap();
    let (result, _, _) = login_by_device(&url, &config, "approve").await;
    result.unwrap();
    assert_eq!(run(&["whoami"], &copy).await.unwrap_err().exit_code(), 3);
    run(&["whoami"], &config).await.unwrap();

    // With the server out of reach, the file is cleaned all the same, and
    // the warning says what is left to do.
    let offline = dir.join("offline.toml");
    std::fs::write(
        &offline,
        format!(
            "url = \"http://127.0.0.1:9\"\ntoken = \"paapeos_device_{}_{}\"\n",
            "0".repeat(32),
            "a".repeat(64)
        ),
    )
    .unwrap();
    let said = run(&["logout"], &offline).await.unwrap();
    assert!(said.contains("open Devices and revoke"), "{said}");
    assert!(UserConfig::load(&offline).unwrap().token.is_none());
}

#[tokio::test]
async fn login_by_device_stops_when_the_other_device_denies_it() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve().await;
    let dir = scratch(&files, "login-denied");
    let config = dir.join("config.toml");
    let (result, printed, decided) = login_by_device(&url, &config, "deny").await;
    assert_eq!(decided, 200);
    let error = result.unwrap_err();
    assert_eq!(error.exit_code(), 6, "{error}");
    assert!(error.to_string().contains("denied"), "{error}");
    assert!(printed.contains("Waiting for approval"), "{printed}");
    assert!(!config.exists(), "nothing is written");
}

#[tokio::test]
async fn a_screens_command_runs_as_any_front_end_runs_it() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve().await;
    let config = scratch(&files, "screen-command").join("config.toml");
    let base = ["--url", url.as_str(), "--token", OPERATOR];
    let restart = r#"{"action": "restart_workload", "kind": "Deployment", "namespace": "web", "name": "site"}"#;
    let drawn = run(&[&base[..], &["command", restart]].concat(), &config)
        .await
        .unwrap();
    assert!(drawn.contains("web/site"), "{drawn}");
    let json = run(
        &[&base[..], &["command", restart, "--json"]].concat(),
        &config,
    )
    .await
    .unwrap();
    let value: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["outcome"], "screen");

    // A viewer is refused by the use case: the screen says why, and the
    // command exits as not done.
    let viewer = ["--url", url.as_str(), "--token", VIEWER];
    let refused = run(&[&viewer[..], &["command", restart]].concat(), &config).await;
    assert!(matches!(refused, Err(CliError::NotDone(_))), "{refused:?}");
    // The pool is off on this server: a pool command is not done either.
    let off = run(
        &[
            &base[..],
            &[
                "command",
                r#"{"action": "create_enrolment"}"#,
                "--field",
                "ttl=900",
            ],
        ]
        .concat(),
        &config,
    )
    .await;
    assert!(matches!(off, Err(CliError::NotDone(_))), "{off:?}");
    let typo = run(&[&base[..], &["command", "{}"]].concat(), &config).await;
    assert!(matches!(typo, Err(CliError::Usage(_))), "{typo:?}");
    let field = run(
        &[
            &base[..],
            &[
                "command",
                r#"{"action": "create_enrolment"}"#,
                "--field",
                "ttl",
            ],
        ]
        .concat(),
        &config,
    )
    .await;
    assert!(matches!(field, Err(CliError::Usage(_))), "{field:?}");
}

#[tokio::test]
async fn a_place_opens_as_any_front_end_opens_it() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve().await;
    let config = scratch(&files, "open-place").join("config.toml");
    let base = ["--url", url.as_str(), "--token", VIEWER];
    let infra = run(
        &[
            &base[..],
            &["open", r#"{"kind": "module", "module": "infra"}"#],
        ]
        .concat(),
        &config,
    )
    .await
    .unwrap();
    assert!(infra.contains("site"), "{infra}");
    let json = run(
        &[
            &base[..],
            &["open", r#"{"kind": "module", "module": "infra"}"#, "--json"],
        ]
        .concat(),
        &config,
    )
    .await
    .unwrap();
    let value: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["module"], "infra");
    // The pool is off here: a task is not there, and that is said.
    let task = run(
        &[&base[..], &["open", r#"{"kind": "task", "task": 1}"#]].concat(),
        &config,
    )
    .await;
    assert!(matches!(task, Err(CliError::NotDone(_))), "{task:?}");
    let typo = run(&[&base[..], &["open", "{}"]].concat(), &config).await;
    assert!(matches!(typo, Err(CliError::Usage(_))), "{typo:?}");
}

#[tokio::test]
async fn a_workload_is_diagnosed_and_its_words_cannot_drive_the_terminal() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve().await;
    let config = scratch(&files, "workload").join("config.toml");
    let viewer = ["--url", url.as_str(), "--token", VIEWER];
    let text = run(
        &[&viewer[..], &["workload", "cluster/web/site"]].concat(),
        &config,
    )
    .await
    .unwrap();
    assert!(text.contains("site-1"), "{text}");
    assert!(text.contains("Image"), "{text}");
    assert!(
        !text.contains('\u{1b}'),
        "no escape reaches the terminal: {text:?}"
    );
    let refused = run(
        &[&viewer[..], &["workload", "cluster/web/site", "--logs"]].concat(),
        &config,
    )
    .await;
    assert!(refused.is_err(), "logs are for operators");
    let operator = ["--url", url.as_str(), "--token", OPERATOR];
    let json = run(
        &[
            &operator[..],
            &[
                "workload",
                "cluster/web/site",
                "--logs",
                "--tail",
                "5",
                "--json",
            ],
        ]
        .concat(),
        &config,
    )
    .await
    .unwrap();
    let value: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["diagnosis"]["instances"][0]["reason"], "image");
    assert_eq!(
        value["logs"]["instances"][0]["lines"][0],
        "password=[redacted]"
    );
    assert_eq!(value["logs"]["limits"]["lines"], 5);
}

#[tokio::test]
async fn agents_new_issues_a_credential_that_works_until_it_is_revoked() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve().await;
    let dir = scratch(&files, "agents");
    let config = dir.join("x.toml");
    let as_operator = |args: &[&str]| -> Vec<String> {
        ["--url", &url, "--token", OPERATOR]
            .iter()
            .chain(args)
            .map(ToString::to_string)
            .collect()
    };
    let args = as_operator(&[
        "agents",
        "new",
        "hermes",
        "--kind",
        "agent",
        "--reason",
        "nightly report",
    ]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let printed = run(&args, &config).await.unwrap();
    let token = printed.lines().last().unwrap().trim().to_string();
    assert!(token.starts_with("paapeos_cred_"), "{printed}");
    assert!(printed.contains("hermes"), "{printed}");

    let me: Value = serde_json::from_str(
        &run(
            &["--url", &url, "--token", &token, "whoami", "--json"],
            &config,
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(me["name"], "hermes");
    assert_eq!(me["kind"], "agent");
    assert_eq!(me["role"], "viewer");

    let args = as_operator(&["agents", "list", "--json"]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let list: Value = serde_json::from_str(&run(&args, &config).await.unwrap()).unwrap();
    let id = list["credentials"][0]["id"].as_str().unwrap().to_string();
    assert!(!list.to_string().contains(&token));

    // The audit log says it came from the command line, with the reason.
    let args = as_operator(&[
        "audit",
        "--actor",
        "laptop",
        "--action",
        "credential.create",
        "--json",
    ]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let log: Value = serde_json::from_str(&run(&args, &config).await.unwrap()).unwrap();
    let events = log["data"].as_array().unwrap();
    assert!(!events.is_empty(), "{log}");
    assert!(events.iter().all(|event| event["actor"] == "laptop"));
    assert_eq!(events[0]["via"], "cli");
    assert_eq!(events[0]["reason"], "nightly report");

    let args = as_operator(&["agents", "revoke", &id]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run(&args, &config).await.unwrap();
    let refused = run(&["--url", &url, "--token", &token, "whoami"], &config)
        .await
        .unwrap_err();
    assert_eq!(refused.exit_code(), 3, "refused at once, no restart");
    // A viewer issues nothing above their own role.
    let refused = run(
        &[
            "--url", &url, "--token", VIEWER, "agents", "new", "x", "--role", "operator",
        ],
        &config,
    )
    .await
    .unwrap_err();
    assert_ne!(refused.exit_code(), 0);
}

#[tokio::test]
async fn docs_reads_the_reference_compiled_in_without_a_server() {
    let run_docs = |args: &[&str]| {
        let cli = Cli::read(std::iter::once("paapeos").chain(args.iter().copied()))
            .expect("arguments parse");
        async move {
            let mut out = Vec::new();
            paapeos_cli::commands::run(&cli, &mut out)
                .await
                .map(|()| String::from_utf8(out).unwrap())
        }
    };
    let list = run_docs(&["docs"]).await.unwrap();
    assert!(
        list.lines().any(|line| line.starts_with("compatibility ")),
        "{list}"
    );
    let page = run_docs(&["docs", "compatibility"]).await.unwrap();
    assert_eq!(page, paapeos_docs::page("compatibility").unwrap().text);
    let missing = run_docs(&["docs", "nothing-here"]).await.unwrap_err();
    assert_eq!(missing.exit_code(), 2);
}

#[tokio::test]
async fn access_is_listed_tried_given_and_taken_away() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-it-").unwrap();
    let url = serve_settings().await;
    let config = scratch(&files, "access").join("config.toml");
    let paapeos = |args: &'static [&'static str]| {
        let mut all = vec!["--url", url.as_str(), "--token", OPERATOR];
        all.extend(args);
        let config = &config;
        async move { run(&all, config).await }
    };
    paapeos(&[
        "call",
        "settings_service_set",
        r#"{"id":"wiki","adapter":"web","url":"https://wiki.example.org","version":0}"#,
    ])
    .await
    .unwrap();
    // Private to who added it.
    let mine = paapeos(&["people", "access", "laptop"]).await.unwrap();
    assert!(mine.contains("read and act"), "{mine}");
    let theirs = || paapeos(&["people", "access", "tv"]);
    let before = theirs().await.unwrap();
    assert!(before.contains("wiki") && before.contains("nothing"));
    assert!(!before.contains("read it"), "{before}");
    let tried = paapeos(&[
        "people",
        "access",
        "tv",
        "--service",
        "wiki",
        "--may",
        "read",
        "--test",
    ]);
    assert!(tried.await.unwrap().contains("access.services.wiki"));
    assert_eq!(theirs().await.unwrap(), before);
    paapeos(&[
        "people",
        "access",
        "tv",
        "--service",
        "wiki",
        "--may",
        "read",
        "--only",
        "sites",
    ])
    .await
    .unwrap_err();
    paapeos(&[
        "people",
        "access",
        "tv",
        "--service",
        "wiki",
        "--may",
        "read",
        "--agents",
        "on",
    ])
    .await
    .unwrap();
    assert!(theirs().await.unwrap().contains("read it"));
    paapeos(&[
        "people",
        "access",
        "tv",
        "--service",
        "wiki",
        "--may",
        "none",
    ])
    .await
    .unwrap();
    assert!(!theirs().await.unwrap().contains("read it"));
    paapeos(&[
        "people",
        "access",
        "--household",
        "--service",
        "wiki",
        "--may",
        "open",
    ])
    .await
    .unwrap();
    for wrong in [
        &["people", "access"][..],
        &["people", "access", "tv", "--may", "read"],
        &["people", "access", "tv", "--service", "wiki"],
        &[
            "people",
            "access",
            "tv",
            "--service",
            "wiki",
            "--may",
            "admin",
        ],
        &[
            "people", "access", "tv", "--link", "nothing", "--may", "open",
        ],
    ] {
        let mut all = vec!["--url", url.as_str(), "--token", OPERATOR];
        all.extend(wrong);
        let parsed = Cli::try_parse_from(std::iter::once("paapeos").chain(all.iter().copied()));
        assert!(
            parsed.is_err() || run(&all, &config).await.is_err(),
            "{wrong:?}"
        );
    }
}
