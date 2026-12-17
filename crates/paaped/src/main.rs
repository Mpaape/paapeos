#![doc = include_str!("../README.md")]

mod service;
mod settings;

use anyhow::Context;
use clap::{CommandFactory, Parser, Subcommand};
use paapeos_app::apps::{Apps, AppsSettings};
use paapeos_app::events::{publishing_pool, Bus, Notifier};
use paapeos_app::pool::{Pool, RunnerOptions};
use paapeos_app::ActionLimit;
use paapeos_app::Service;
use paapeos_core::config::{AppEntry, Config};
use paapeos_core::model::{time, Role};
use paapeos_core::ports::SystemClock;
use paapeos_core::presentation::i18n::I18n;
use paapeos_core::sections::SectionCatalog;
use paapeos_providers::app_protocol::HttpAppClient;
use paapeos_providers::kubernetes_jobs::KubernetesJobs;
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
    /// Install paapeOS as a service of this system (systemd or `OpenRC` on
    /// Linux, launchd on macOS, a Windows service) and start it. A new
    /// configuration listens only on this machine; an existing one is
    /// kept. Running it again upgrades it. As root or administrator.
    Install {
        /// Where the service reads its configuration [default: the
        /// system's, such as /etc/paapeos/config.toml].
        #[arg(long, value_name = "PATH")]
        config: Option<PathBuf>,
        /// Print the plan and change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove the service and its binary; the configuration, the state and
    /// the account stay unless `--purge` is given. As root or
    /// administrator.
    Uninstall {
        /// Also delete the configuration, the state (the audit log, the
        /// history) and the account.
        #[arg(long)]
        purge: bool,
        /// Print the plan and change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Run as a Windows service (the service control manager starts this).
    #[command(hide = true)]
    Service,
    /// Write the manual pages, one per command, into a directory.
    Man {
        /// The directory; made when it does not exist.
        #[arg(value_name = "DIR")]
        dir: PathBuf,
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

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Install { config, dry_run }) => {
            std::process::exit(service::install(config.as_deref(), dry_run))
        }
        Some(Command::Uninstall { purge, dry_run }) => {
            std::process::exit(service::uninstall(purge, dry_run))
        }
        Some(Command::Service) => std::process::exit(service::run(cli)),
        _ => {}
    }
    tracing_subscriber::fmt::init();
    tokio::runtime::Runtime::new()?.block_on(serve(cli, shutdown()))
}

/// Serves until `stop` completes (or runs a command that needs no server).
async fn serve(
    cli: Cli,
    stop: impl std::future::Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    match cli.command {
        Some(Command::Token { action }) => return token_command(action),
        Some(Command::Man { dir }) => {
            std::fs::create_dir_all(&dir)?;
            return Ok(clap_mangen::generate_to(Cli::command(), &dir)?);
        }
        _ => {}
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
    server.public_base().map_err(anyhow::Error::msg)?;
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
            "[state] has no path: the audit log, the health history, the browser sessions, the event log, notifications and their subscriptions are kept in memory and lost on restart, and no device can be remembered"
        );
    }
    let auth = auth.with_sessions(
        stores.sessions.clone(),
        stores.audit.clone(),
        stores.persistent,
    );
    match auth.mode() {
        AuthMode::Open => tracing::warn!(
            tokens = auth.token_count(),
            "[auth] mode is open: anyone who reaches this server reads every page, the inventory and the context for agents; actions still need an operator token"
        ),
        AuthMode::Token => tracing::info!(tokens = auth.token_count(), "[auth] mode is token"),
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
    // The event bus and the notification centre are always there; nobody is
    // subscribed to anything until they choose to be, so a server from
    // before 0.10 notifies nobody (ADR 15).
    let sections = SectionCatalog::new(config.sections.clone())
        .map_err(|error| anyhow::anyhow!("[[sections]]: {error}"))?;
    let bus = Arc::new(
        Bus::new(
            stores.events.clone(),
            Arc::new(SystemClock),
            config.events.retention,
            BUS_PLACES,
        )
        .await
        .map_err(|error| anyhow::anyhow!("[events]: {error}"))?,
    );
    let notifier = Arc::new(Notifier::new(
        bus.clone(),
        stores.notifications.clone(),
        Some(stores.apps.clone()),
    ));
    tokio::spawn(notifier.clone().run(Duration::from_secs(5)));
    service = service.with_notifier(notifier);
    let app_client = HttpAppClient::new(&http, env!("CARGO_PKG_VERSION"))
        .map_err(|error| anyhow::anyhow!("[http]: {error}"))?;
    let apps = Arc::new(
        Apps::new(
            stores.apps.clone(),
            stores.audit.clone(),
            Arc::new(SystemClock),
            AppsSettings {
                platform: config.app_platform.clone(),
                sections: sections.clone(),
                adapters: registry::adapters(),
                services: config.services.iter().map(|s| s.id.clone()).collect(),
                core: env!("CARGO_PKG_VERSION")
                    .parse()
                    .map_err(|error| anyhow::anyhow!("the build's version: {error}"))?,
                limit,
                action_limit: ActionLimit::default(),
            },
        )
        .with_client(Arc::new(app_client))
        .with_events(bus.clone()),
    );
    if config.app_platform.enabled {
        if !stores.persistent {
            tracing::warn!(
                "[app_platform] is on but [state] has no path: installed apps, their secrets, grants and manifest revisions are lost on restart, and every app must be installed again"
            );
        }
        tracing::info!(
            hosts = ?config.app_platform.allowed_hosts,
            "operators may install apps"
        );
        tokio::spawn(apps_tick(apps.clone()));
    }
    service = service.with_apps(apps);
    if config.pool.enabled {
        if !stores.persistent {
            tracing::warn!(
                "[pool] is on but [state] has no path: machines, credentials and tasks are lost on restart, and every machine must join again"
            );
        }
        let (pool_store, pool_audit) =
            publishing_pool(stores.pool.clone(), stores.audit.clone(), bus.clone());
        let mut pool = Pool::new(
            pool_store,
            pool_audit,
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
    // Health is sampled for the history and to publish what changed, only
    // when one of them is on: with neither, the server asks the services
    // nothing between pages, as in 0.9.
    if samples_health(state_settings.retention().is_some(), &config) {
        tokio::spawn(sample_health(
            service.clone(),
            state_settings.sample_every(),
        ));
    }
    let state = AppState {
        service,
        adapters: registry::adapters(),
        i18n: I18n::load()?,
        sections: sections.clone(),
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
        .with_graceful_shutdown(stop)
        .await?;
    Ok(())
}

/// Whether health is sampled in the background: for the history
/// (`[state] history_days` above 0) or for the health events of installed
/// apps (`[app_platform] enabled`).
fn samples_health(keeps_history: bool, config: &Config) -> bool {
    keeps_history || config.app_platform.enabled
}

/// Samples the health of every service once per cycle, for the history and
/// the events.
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

/// How many publishes the event bus lets wait on the log at once.
const BUS_PLACES: usize = 64;

/// The apps' loop: health checks and their events, as each app declares.
async fn apps_tick(apps: Arc<Apps>) {
    let mut ticker = tokio::time::interval(Duration::from_secs(15));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticker.tick().await;
        if let Err(error) = apps.tick().await {
            tracing::warn!(%error, "the apps' pass failed");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_is_sampled_only_for_the_history_or_the_apps() {
        let mut config = Config::default();
        assert!(
            !samples_health(false, &config),
            "with no history and no apps the server asks nothing in the background, as in 0.9"
        );
        assert!(samples_health(true, &config));
        config.app_platform.enabled = true;
        assert!(samples_health(false, &config));
    }
}
