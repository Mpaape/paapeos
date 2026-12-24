//! `paapeos app`, `sections`, `events` and `notifications` against a real
//! paapeOS router with the apps' use cases over an in-memory store.

use clap::Parser;
use paapeos_app::apps::{Apps, AppsSettings};
use paapeos_app::events::{Bus, Notifier};
use paapeos_app::{ActionLimit, Providers, Service};
use paapeos_cli::args::Cli;
use paapeos_cli::commands::execute;
use paapeos_cli::config::{Environment, Settings, UserConfig};
use paapeos_cli::CliError;
use paapeos_core::config::{AppPlatform, Config};
use paapeos_core::ports::SystemClock;
use paapeos_core::presentation::i18n::I18n;
use paapeos_core::sections::SectionCatalog;
use paapeos_store::MemoryStore;
use paapeos_web::auth::{hash_token, Auth, AuthSettings};
use paapeos_web::{router, AppState, ServerSettings};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";
const LINK: &str = "manifest_version = 1\n[app]\nid = \"wiki\"\nversion = \"1.0.0\"\nname = \"Wiki\"\nsection = \"apps\"\nicon = \"apps\"\nlevels = [\"shortcut\"]\n[entry]\nkind = \"link\"\nurl = \"https://wiki.example.com\"\n";

async fn serve() -> String {
    let raw = format!(
        "mode = \"token\"\n\
         [[tokens]]\nname = \"laptop\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n",
        hash_token(OPERATOR),
        hash_token(VIEWER)
    );
    let settings: AuthSettings = toml::from_str(&raw).unwrap();
    let store = Arc::new(MemoryStore::default());
    let bus = Arc::new(
        Bus::new(store.clone(), Arc::new(SystemClock), 1000, 8)
            .await
            .unwrap(),
    );
    let notifier = Arc::new(Notifier::new(
        bus.clone(),
        store.clone(),
        Some(store.clone()),
    ));
    tokio::spawn(notifier.clone().run(Duration::from_millis(50)));
    let apps = Apps::new(
        store.clone(),
        store.clone(),
        Arc::new(SystemClock),
        AppsSettings {
            platform: AppPlatform {
                enabled: true,
                allowed_hosts: Vec::new(),
            },
            sections: SectionCatalog::default(),
            adapters: Vec::new(),
            services: Vec::new(),
            core: "0.10.0".parse().unwrap(),
            limit: Duration::from_secs(1),
            action_limit: ActionLimit::default(),
        },
    )
    .with_events(bus);
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(500))
        .with_audit(store.clone())
        .with_apps(Arc::new(apps))
        .with_notifier(notifier);
    let app = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&settings).unwrap(),
        i18n: I18n::load().unwrap(),
        sections: SectionCatalog::default(),
        version: "test",
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}")
}

fn scratch(files: &tempfile::TempDir, name: &str) -> PathBuf {
    let dir = files
        .path()
        .join(format!("paapeos-cli-apps-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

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
async fn an_operator_installs_and_a_viewer_is_notified() {
    let files = tempfile::TempDir::with_prefix("paapeos-cli-apps-").unwrap();
    let url = serve().await;
    let dir = scratch(&files, "install");
    let config = dir.join("config.toml");
    let manifest = dir.join("paapeos-app.toml");
    std::fs::write(&manifest, LINK).unwrap();
    let operator = ["--url", url.as_str(), "--token", OPERATOR];
    let viewer = ["--url", url.as_str(), "--token", VIEWER];

    let subscribed = run(
        &[&viewer[..], &["notifications", "subscribe", "apps"]].concat(),
        &config,
    )
    .await
    .unwrap();
    assert!(subscribed.contains("● apps"), "{subscribed}");

    let refused = run(
        &[
            &viewer[..],
            &["app", "install", "--manifest", manifest.to_str().unwrap()],
        ]
        .concat(),
        &config,
    )
    .await
    .unwrap_err();
    assert!(
        refused.to_string().contains("refused (forbidden)"),
        "{refused}"
    );

    let installed = run(
        &[
            &operator[..],
            &[
                "app",
                "install",
                "--manifest",
                manifest.to_str().unwrap(),
                "--json",
            ],
        ]
        .concat(),
        &config,
    )
    .await
    .unwrap();
    let value: Value = serde_json::from_str(&installed).unwrap();
    assert!(value["secret"]
        .as_str()
        .unwrap()
        .starts_with("paapeos_app_"));

    let list = run(&[&viewer[..], &["app", "list"]].concat(), &config)
        .await
        .unwrap();
    assert!(list.contains("wiki") && list.contains("1.0.0"), "{list}");

    let bad = dir.join("bad.toml");
    std::fs::write(
        &bad,
        LINK.replace("version = \"1.0.0\"", "version = \"0.9.0\""),
    )
    .unwrap();
    let older = run(
        &[
            &operator[..],
            &["app", "update", "wiki", "--manifest", bad.to_str().unwrap()],
        ]
        .concat(),
        &config,
    )
    .await
    .unwrap_err();
    assert!(older.to_string().contains("refused (conflict)"), "{older}");

    let sections = run(&[&viewer[..], &["sections"]].concat(), &config)
        .await
        .unwrap();
    assert!(
        sections.contains("overview") && sections.contains("built-in"),
        "{sections}"
    );

    let events = run(&[&viewer[..], &["events"]].concat(), &config)
        .await
        .unwrap();
    assert!(events.contains("app_installed"), "{events}");

    let mut unread = String::new();
    for _ in 0..100 {
        unread = run(&[&viewer[..], &["notifications"]].concat(), &config)
            .await
            .unwrap();
        if unread.contains("Unread: 1") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        unread.contains("Unread: 1") && unread.contains("app_installed"),
        "{unread}"
    );
    let marked = run(&[&viewer[..], &["notifications", "read"]].concat(), &config)
        .await
        .unwrap();
    assert!(marked.contains("1 marked read"), "{marked}");

    run(
        &[&operator[..], &["app", "disable", "wiki"]].concat(),
        &config,
    )
    .await
    .unwrap();
    let removed = run(
        &[&operator[..], &["app", "remove", "wiki", "--yes"]].concat(),
        &config,
    )
    .await
    .unwrap();
    assert!(removed.contains("wiki was removed"), "{removed}");
}
