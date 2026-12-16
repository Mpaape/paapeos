//! Every command against a real paapeOS router with fake providers.

use clap::Parser;
use paapeos_app::{Providers, Service};
use paapeos_cli::args::Cli;
use paapeos_cli::commands::execute;
use paapeos_cli::config::{Environment, Settings, UserConfig};
use paapeos_cli::CliError;
use paapeos_core::async_trait;
use paapeos_core::config::{Actions, Config};
use paapeos_core::model::{App, ClusterNode, Workload, WorkloadKind, WorkloadRef};
use paapeos_core::ports::{ClusterProvider, ProviderResult, WorkloadControl};
use paapeos_core::presentation::i18n::I18n;
use paapeos_store::MemoryStore;
use paapeos_web::auth::{hash_token, Auth, AuthSettings};
use paapeos_web::{router, AppState, ServerSettings};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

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
            namespace: "web".into(),
            name: "site".into(),
            kind: "Deployment".into(),
            ready: 1,
            desired: 1,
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

async fn serve() -> String {
    let raw = format!(
        "mode = \"token\"\n\
         [[tokens]]\nname = \"laptop\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n",
        hash_token(OPERATOR),
        hash_token(VIEWER)
    );
    let settings: AuthSettings = toml::from_str(&raw).unwrap();
    let providers = Providers {
        cluster: Some(Arc::new(Cluster)),
        control: Some(Arc::new(Control)),
        ..Providers::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_millis(500))
        .with_actions(Actions {
            restart_namespaces: vec!["web".into()],
        })
        .with_audit(Arc::new(MemoryStore::default()));
    let app = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&settings).unwrap(),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}")
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("paapeos-cli-it-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Runs `paapeos <args>` with no configuration file, and returns what it
/// printed, or its error.
async fn run(args: &[&str], config: &Path) -> Result<String, CliError> {
    let cli = Cli::try_parse_from(std::iter::once("paapeos").chain(args.iter().copied()))
        .expect("arguments parse");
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

#[tokio::test]
async fn module_commands_draw_screens_and_json_is_the_api_answer() {
    let url = serve().await;
    let config = scratch("modules").join("config.toml");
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
async fn errors_carry_their_exit_codes() {
    let url = serve().await;
    let config = scratch("errors").join("config.toml");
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
    let url = serve().await;
    let config = scratch("restart").join("config.toml");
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
    assert!(audit.contains("Deployment web/site"), "{audit}");
    assert!(audit.contains("● Restarted"), "{audit}");
}

#[tokio::test]
async fn call_lists_tools_and_bridges_to_them() {
    let url = serve().await;
    let config = scratch("call").join("config.toml");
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
    let url = serve().await;
    let dir = scratch("login");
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
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn login_with_a_token_command_saves_the_command() {
    let url = serve().await;
    let dir = scratch("login-cmd");
    let config = dir.join("config.toml");
    let command = format!("echo {VIEWER}");
    run(&["--url", &url, "--token-cmd", &command, "login"], &config)
        .await
        .unwrap();
    let file = UserConfig::load(&config).unwrap();
    assert_eq!(file.token_cmd.as_deref(), Some(command.as_str()));
    assert!(file.token.is_none());
    std::fs::remove_dir_all(&dir).unwrap();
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
