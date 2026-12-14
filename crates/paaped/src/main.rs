//! Composition root: reads the configuration, builds the configured
//! providers and serves the web interface.

use anyhow::Context;
use clap::Parser;
use paapeos_app::{Providers, Service};
use paapeos_core::config::Config;
use paapeos_core::i18n::I18n;
use paapeos_core::ports::{
    AlertProvider, AppProber, CheckProvider, ClusterProvider, CodeProvider, DnsClient,
    MachineProvider, MediaProvider, ModelProvider, VaultProvider, VolumeProvider,
};
use paapeos_providers::alertmanager::Alertmanager;
use paapeos_providers::dns::UdpDns;
use paapeos_providers::forgejo::Forgejo;
use paapeos_providers::gatus::Gatus;
use paapeos_providers::http;
use paapeos_providers::kubernetes::Kubernetes;
use paapeos_providers::models::{HuggingFace, OpenAiCompatible};
use paapeos_providers::plex::Plex;
use paapeos_providers::probe::HttpProber;
use paapeos_providers::prometheus::Prometheus;
use paapeos_providers::vaultwarden::Vaultwarden;
use paapeos_web::AppState;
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
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();
    let raw = std::fs::read_to_string(&cli.config)
        .with_context(|| format!("cannot read {}", cli.config.display()))?;
    let config = Config::from_toml(&raw)?;
    let providers = build_providers(&config)?;
    if cli.check {
        println!("{}: configuration is valid", cli.config.display());
        return Ok(());
    }

    let listen = config.server.listen.clone();
    let limit = Duration::from_secs(config.http.timeout_seconds.max(1) + 1);
    let state = AppState {
        service: Service::new(providers, config.apps.clone(), limit)
            .with_agents(config.agents.clone())
            .with_network(config.network.clone()),
        i18n: I18n::load().map_err(anyhow::Error::msg)?,
        config,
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

fn build_providers(config: &Config) -> anyhow::Result<Providers> {
    let client = http::client(&config.http, None)?;
    let p = &config.providers;
    let mut providers = Providers {
        prober: Some(Arc::new(HttpProber::new(client.clone())) as Arc<dyn AppProber>),
        dns: Some(Arc::new(UdpDns::new(Duration::from_secs(
            config.http.timeout_seconds.clamp(1, 3),
        ))) as Arc<dyn DnsClient>),
        ..Providers::default()
    };
    if let Some(prometheus) = &p.prometheus {
        providers.machines =
            Some(Arc::new(Prometheus::new(client.clone(), &prometheus.url))
                as Arc<dyn MachineProvider>);
    }
    if let Some(am) = &p.alertmanager {
        providers.alerts = Some(Arc::new(Alertmanager::new(
            client.clone(),
            &am.url,
            &am.filter,
            &am.ignore,
        )) as Arc<dyn AlertProvider>);
    }
    if let Some(gatus) = &p.gatus {
        providers.checks =
            Some(Arc::new(Gatus::new(client.clone(), &gatus.url)) as Arc<dyn CheckProvider>);
    }
    if let Some(cluster) = &p.kubernetes {
        let kubernetes = Arc::new(Kubernetes::from_config(cluster, &config.http)?);
        providers.cluster = Some(kubernetes.clone() as Arc<dyn ClusterProvider>);
        if cluster.longhorn {
            providers.volumes = Some(kubernetes as Arc<dyn VolumeProvider>);
        }
    }
    if let Some(vault) = &p.vaultwarden {
        providers.vault =
            Some(Arc::new(Vaultwarden::new(client.clone(), &vault.url)) as Arc<dyn VaultProvider>);
    }
    if let Some(server) = &p.openai {
        providers.models.push(Arc::new(OpenAiCompatible::new(
            client.clone(),
            &server.url,
            server.name.as_deref(),
            server.api_key_file.clone(),
        )) as Arc<dyn ModelProvider>);
    }
    if let Some(hub) = &p.huggingface {
        providers
            .models
            .push(Arc::new(HuggingFace::new(client.clone(), &hub.user)) as Arc<dyn ModelProvider>);
    }
    if let Some(host) = &p.forgejo {
        providers.code.push(Arc::new(Forgejo::new(
            client.clone(),
            &host.url,
            host.name.as_deref(),
            host.token_file.clone(),
        )) as Arc<dyn CodeProvider>);
    }
    if let Some(plex) = &p.plex {
        providers.media.push(Arc::new(Plex::new(
            client.clone(),
            &plex.url,
            plex.name.as_deref(),
            plex.token_file.clone(),
        )) as Arc<dyn MediaProvider>);
    }
    Ok(providers)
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
