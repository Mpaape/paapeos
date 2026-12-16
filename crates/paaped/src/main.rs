#![doc = include_str!("../README.md")]

mod settings;

use anyhow::Context;
use clap::{Parser, Subcommand};
use paapeos_app::pool::{Pool, RunnerOptions};
use paapeos_app::sso::Sso;
use paapeos_app::Service;
use paapeos_core::config::{AppEntry, Config};
use paapeos_core::model::{time, Role};
use paapeos_core::ports::SystemClock;
use paapeos_core::presentation::i18n::I18n;
use paapeos_providers::kubernetes_jobs::KubernetesJobs;
use paapeos_providers::oidc::OidcHttp;
use paapeos_providers::{legacy, registry};
use paapeos_web::auth::{self, Auth, AuthMode};
use paapeos_web::AppState;
use settings::Settings;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "paaped", version, about = "paapeOS server")]
struct Cli {
    /// Path of the configuration file.
    #[arg(
        long,
        short,
        env = "PAAPEOS_CONFIG",
        default_value = "/etc/paapeos/config.toml"
    )]
    config: PathBuf,
    /// Validate the configuration file and exit.
    #[arg(long)]
    check: bool,
    /// List the kinds of service this build can talk to and exit.
    #[arg(long)]
    adapters: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Manage API tokens.
    Token {
        #[command(subcommand)]
        action: TokenAction,
    },
}

#[derive(Subcommand)]
enum TokenAction {
    /// Create a token: prints it once, with the entry for the configuration file.
    New {
        /// Who will hold it; the audit log records this name.
        #[arg(long)]
        name: String,
        /// viewer (reads) or operator (reads and acts).
        #[arg(long, value_parser = parse_role, default_value = "viewer")]
        role: Role,
    },
    /// Print the hash of a token read from standard input.
    Hash,
}

fn parse_role(text: &str) -> Result<Role, String> {
    match text {
        "viewer" => Ok(Role::Viewer),
        "operator" => Ok(Role::Operator),
        _ => Err("expected viewer or operator".to_string()),
    }
}

/// `paaped token ...`: needs no configuration file.
fn token_command(action: TokenAction) -> anyhow::Result<()> {
    match action {
        TokenAction::New { name, role } => {
            let valid = !name.is_empty()
                && name.len() <= 64
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
            anyhow::ensure!(
                valid,
                "--name takes letters, digits, - _ and . (at most 64)"
            );
            let token = auth::new_token().map_err(|error| anyhow::anyhow!("{error}"))?;
            println!("Token for {name} (shown once; keep it secret):\n\n  {token}\n");
            println!("Add this to the configuration file:\n");
            println!("[[auth.tokens]]");
            println!("name = \"{name}\"");
            println!("role = \"{}\"", role.slug());
            println!("sha256 = \"{}\"", auth::hash_token(&token));
        }
        TokenAction::Hash => {
            let mut token = String::new();
            std::io::stdin().read_line(&mut token)?;
            anyhow::ensure!(!token.trim().is_empty(), "no token on standard input");
            println!("{}", auth::hash_token(&token));
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();
    if let Some(Command::Token { action }) = cli.command {
        return token_command(action);
    }
    if cli.adapters {
        for adapter in registry::adapters() {
            println!("{:<14} {}", adapter.name, adapter.summary);
        }
        return Ok(());
    }
    let raw = std::fs::read_to_string(&cli.config)
        .with_context(|| format!("cannot read {}", cli.config.display()))?;
    let Settings {
        config,
        server,
        http,
        auth: auth_settings,
        state: state_settings,
        pool_kubernetes,
        uses_legacy_providers,
    } = Settings::from_toml(&raw)?;
    if uses_legacy_providers {
        tracing::warn!("{}: {}", cli.config.display(), legacy::DEPRECATION);
    }
    let (providers, services) =
        registry::build(&config.services, &http).map_err(anyhow::Error::msg)?;
    let auth = Auth::from_settings(&auth_settings).map_err(anyhow::Error::msg)?;
    let public_base = server.public_base().map_err(anyhow::Error::msg)?;
    // Single sign-on: checked here, secret file included, so `--check`
    // catches a mistake; the provider itself is only reached when someone
    // signs in.
    let sso = match &auth_settings.oidc {
        Some(oidc) => Some((
            oidc.config(public_base.as_deref())
                .map_err(anyhow::Error::msg)?,
            OidcHttp::new(&http).map_err(|error| anyhow::anyhow!("[auth.oidc]: {error}"))?,
        )),
        None => None,
    };
    let cluster_runner = if pool_kubernetes.enabled {
        let runner = KubernetesJobs::new(&pool_kubernetes, &http, config.pool.timing.lease_seconds)
            .map_err(|error| anyhow::anyhow!("[pool.kubernetes]: {error}"))?;
        Some(Arc::new(runner))
    } else {
        None
    };
    if cli.check {
        println!("{}: configuration is valid", cli.config.display());
        return Ok(());
    }

    let listen = server.listen.clone();
    let limit = Duration::from_secs(http.timeout_seconds.max(1) + 1);
    let stores = paapeos_store::open(&state_settings)
        .map_err(|error| anyhow::anyhow!("[state]: {error}"))?;
    if !stores.persistent {
        tracing::warn!(
            "[state] has no path: the audit log, the health history and the browser sessions are kept in memory and lost on restart, and no device can be remembered"
        );
    }
    let mut auth = auth.with_sessions(
        stores.sessions.clone(),
        stores.audit.clone(),
        stores.persistent,
    );
    if let Some((config, provider)) = sso {
        tracing::info!(issuer = %config.issuer, "[auth.oidc] single sign-on is on");
        auth = auth.with_sso(Sso::new(config, Arc::new(provider), stores.audit.clone()));
    }
    match auth.mode() {
        AuthMode::Open => tracing::warn!(
            tokens = auth.token_count(),
            "[auth] mode is open: anyone who reaches this server reads every page, the inventory and the context for agents; actions still need an operator token"
        ),
        AuthMode::Token => tracing::info!(tokens = auth.token_count(), "[auth] mode is token"),
        AuthMode::Oidc => tracing::info!(tokens = auth.token_count(), "[auth] mode is oidc"),
    }
    if !config.actions.restart_namespaces.is_empty() {
        tracing::info!(namespaces = ?config.actions.restart_namespaces, "operators may restart workloads");
    }
    let mut service = Service::new(providers, declared_apps(&config), limit)
        .with_agents(config.agents.clone())
        .with_network(config.network.clone())
        .with_services(services)
        .with_actions(config.actions.clone())
        .with_audit(stores.audit.clone())
        .with_history(stores.history.clone(), state_settings.retention());
    if config.pool.enabled {
        if !stores.persistent {
            tracing::warn!(
                "[pool] is on but [state] has no path: machines, credentials and tasks are lost on restart, and every machine must join again"
            );
        }
        let mut pool = Pool::new(
            stores.pool.clone(),
            stores.audit.clone(),
            Arc::new(SystemClock),
            config.pool.clone(),
        );
        if let Some(runner) = cluster_runner {
            let options = RunnerOptions {
                pending_seconds: runner.settings().pending_seconds,
            };
            tracing::info!(
                namespace = %runner.settings().namespace,
                "the pool runs attempts as Kubernetes Jobs, and the cluster's nodes are machines of it"
            );
            pool = pool.with_runner(runner, options);
        }
        let pool = Arc::new(pool);
        let moved = pool
            .recover()
            .await
            .map_err(|error| anyhow::anyhow!("[pool]: {error}"))?;
        tracing::info!(
            profiles = config.pool.profiles.len(),
            recovered = moved,
            "the machine pool is on"
        );
        if pool.has_runner() {
            // What the cluster runs is reconciled before the scheduler's
            // first pass places anything.
            if let Err(error) = pool.sync_runner().await {
                tracing::warn!(%error, "the cluster runner's first pass failed");
            }
            tokio::spawn(run_on_the_cluster(pool.clone()));
        }
        tokio::spawn(schedule(pool.clone()));
        service = service.with_pool(pool);
    }
    let service = Arc::new(service);
    if state_settings.retention().is_some() {
        tokio::spawn(sample_health(
            service.clone(),
            state_settings.sample_every(),
        ));
    }
    let state = AppState {
        service,
        adapters: registry::adapters(),
        i18n: I18n::load()?,
        config,
        server,
        auth,
        version: env!("CARGO_PKG_VERSION"),
    };
    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .with_context(|| format!("cannot listen on {listen}"))?;
    tracing::info!(%listen, version = env!("CARGO_PKG_VERSION"), "paapeOS is serving");
    // The peer's address tells a person approving a new device where the
    // request came from.
    let app =
        paapeos_web::router(state).into_make_service_with_connect_info::<std::net::SocketAddr>();
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(())
}

/// Samples the health of every service once per cycle, for the history.
async fn sample_health(service: Arc<Service>, every: Duration) {
    let mut ticker = tokio::time::interval(every);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        if let Err(error) = service.sample_health(time::now_unix()).await {
            tracing::warn!(%error, "could not store the health history");
        }
    }
}

/// The scheduler's loop: a pass at every heartbeat period, or sooner when
/// something happened that may place a task (a submit, a report, a machine
/// that came back).
async fn schedule(pool: Arc<Pool>) {
    let period = Duration::from_secs(pool.settings().timing.heartbeat_seconds.max(1));
    loop {
        if let Err(error) = pool.tick().await {
            tracing::warn!(%error, "the scheduler's pass failed");
        }
        pool.idle(period).await;
    }
}

/// The cluster runner's loop: a pass at every heartbeat period, or sooner
/// when the scheduler placed work.
async fn run_on_the_cluster(pool: Arc<Pool>) {
    let period = Duration::from_secs(pool.settings().timing.heartbeat_seconds.max(1));
    loop {
        pool.runner_idle(period).await;
        match pool.sync_runner().await {
            Ok(report) if report != paapeos_app::pool::RunnerReport::default() => {
                tracing::debug!(?report, "the cluster runner's pass");
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "the cluster runner's pass failed"),
        }
    }
}

/// The `[[apps]]` list, plus every service that asked to be listed as an app.
fn declared_apps(config: &Config) -> Vec<AppEntry> {
    let mut apps = config.apps.clone();
    for service in &config.services {
        if let (Some(category), Some(url)) = (&service.category, &service.url) {
            apps.push(AppEntry {
                name: service.display_name().to_string(),
                url: url.clone(),
                category: category.clone(),
            });
        }
    }
    apps
}

/// Stops accepting connections on Ctrl-C or SIGTERM, so rolling updates are clean.
async fn shutdown() {
    let interrupt = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = interrupt => {},
        _ = terminate => {},
    }
}
