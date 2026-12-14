//! Composition root: reads the configuration, builds the configured
//! providers and serves the web interface.

// TODO(docs): document every public item, then remove this allowance.
#![allow(missing_docs, clippy::missing_errors_doc, clippy::missing_panics_doc)]

mod settings;

use anyhow::Context;
use clap::Parser;
use paapeos_app::Service;
use paapeos_core::config::{AppEntry, Config};
use paapeos_core::presentation::i18n::I18n;
use paapeos_providers::{legacy, registry};
use paapeos_web::AppState;
use settings::Settings;
use std::path::PathBuf;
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
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();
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
        uses_legacy_providers,
    } = Settings::from_toml(&raw)?;
    if uses_legacy_providers {
        tracing::warn!("{}: {}", cli.config.display(), legacy::DEPRECATION);
    }
    let (providers, services) =
        registry::build(&config.services, &http).map_err(anyhow::Error::msg)?;
    if cli.check {
        println!("{}: configuration is valid", cli.config.display());
        return Ok(());
    }

    let listen = server.listen.clone();
    let limit = Duration::from_secs(http.timeout_seconds.max(1) + 1);
    let state = AppState {
        service: Service::new(providers, declared_apps(&config), limit)
            .with_agents(config.agents.clone())
            .with_network(config.network.clone())
            .with_services(services),
        adapters: registry::adapters(),
        i18n: I18n::load()?,
        config,
        server,
        version: env!("CARGO_PKG_VERSION"),
    };
    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .with_context(|| format!("cannot listen on {listen}"))?;
    tracing::info!(%listen, version = env!("CARGO_PKG_VERSION"), "paapeOS is serving");
    axum::serve(listener, paapeos_web::router(state))
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(())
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
